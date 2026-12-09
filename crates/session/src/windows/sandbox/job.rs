// SPDX-License-Identifier: MPL-2.0
use super::{current_user, wide, win, Handle};
use crate::ResourceLimit;
#[cfg(test)]
use std::path::Path;
use std::{
    io,
    mem::{size_of, size_of_val},
    ptr::null_mut,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;
use windows_sys::{
    core::BOOL,
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA,
            HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0,
        },
        Security::{
            AddAccessAllowedAce, GetLengthSid, InitializeAcl, InitializeSecurityDescriptor,
            SetSecurityDescriptorDacl, ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, SECURITY_ATTRIBUTES,
            SECURITY_DESCRIPTOR, TOKEN_USER,
        },
        System::{
            JobObjects::*,
            SystemServices::JOB_OBJECT_QUERY,
            Threading::{
                OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE,
            },
            IO::{CreateIoCompletionPort, GetQueuedCompletionStatus},
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW,
            WM_CLOSE,
        },
    },
};

pub(super) const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// `JOB_OBJECT_MSG_ACTIVE_PROCESS_LIMIT` from winnt.h. `windows-sys` exposes the
/// job structures but not the notification identifiers.
const JOB_OBJECT_MSG_ACTIVE_PROCESS_LIMIT: u32 = 3;

/// A durable OS identity for one protected run's process tree. The launcher is
/// the only process that names the job; a lost owner's job is destroyed by
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so the name's absence proves drain.
fn job_name(run: Uuid) -> Vec<u16> {
    wide(format!("Local\\CarbonDesktop.Sample.Job.{}", run.simple()))
}

pub(super) fn create(process_limit: u32, run: Uuid) -> io::Result<Arc<Handle>> {
    let name = job_name(run);
    // The name is the recovery witness, so only this user may query it. The
    // creating handle keeps full control; other same-user processes cannot
    // reconfigure or terminate the job through a fresh open.
    let user = current_user()?;
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let sid_length = unsafe { GetLengthSid(sid) } as usize;
    let mut acl = vec![
        0u8;
        size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>()
            + sid_length
    ];
    let acl_pointer = acl.as_mut_ptr().cast::<ACL>();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let descriptor_pointer = std::ptr::from_mut(&mut descriptor);
    unsafe {
        win(InitializeAcl(acl_pointer, acl.len() as u32, ACL_REVISION))?;
        win(AddAccessAllowedAce(
            acl_pointer,
            ACL_REVISION,
            JOB_OBJECT_QUERY,
            sid,
        ))?;
        win(InitializeSecurityDescriptor(descriptor_pointer.cast(), 1))?;
        win(SetSecurityDescriptorDacl(
            descriptor_pointer.cast(),
            1,
            acl_pointer,
            0,
        ))?;
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor_pointer.cast(),
        bInheritHandle: 0,
    };
    let handle = unsafe { CreateJobObjectW(&attributes, name.as_ptr()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // An existing name means another process owns this run's boundary. Refuse
    // rather than adopt, query or reconfigure a job this launcher did not create.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(handle) };
        return Err(io::Error::other(
            "The protected run's OS job object already exists",
        ));
    }
    // The completion port is the only way to observe a boundary refusing a
    // further process, so it is created with the job and owned by it.
    let events = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1) };
    if events.is_null() {
        let error = io::Error::last_os_error();
        unsafe { CloseHandle(handle) };
        return Err(error);
    }
    let mut association = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
        CompletionKey: null_mut(),
        CompletionPort: events,
    };
    if let Err(error) = unsafe {
        win(SetInformationJobObject(
            handle,
            JobObjectAssociateCompletionPortInformation,
            std::ptr::from_mut(&mut association).cast(),
            size_of_val(&association) as u32,
        ))
    } {
        unsafe {
            CloseHandle(events);
            CloseHandle(handle);
        }
        return Err(error);
    }
    let job = Arc::new(Handle(handle, Some(events)));
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = process_limit;
    unsafe {
        win(SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
    }
    Ok(job)
}

/// Reads the boundary's queued OS notifications without blocking and reports a
/// refusal caused by the run's qualified active-process limit. Other lifecycle
/// messages are drained so the queue cannot grow, but this slice records only
/// the limit refusal a payload can already observe.
pub(super) fn refusal(job: &Handle) -> Option<ResourceLimit> {
    let events = job.1?;
    let mut refusal = None;
    loop {
        let mut message = 0u32;
        let mut key = 0usize;
        let mut overlapped = null_mut();
        let received = unsafe {
            GetQueuedCompletionStatus(events, &mut message, &mut key, &mut overlapped, 0)
        };
        if received == 0 || message == 0 {
            return refusal;
        }
        if message == JOB_OBJECT_MSG_ACTIVE_PROCESS_LIMIT {
            refusal = Some(ResourceLimit::ActiveProcess);
        }
    }
}

/// Creates a named job at its one-process limit with one live member, and makes
/// the OS refuse a second member so a test can observe the reported reason.
#[cfg(test)]
pub(super) fn refusing_boundary(run: Uuid, root: &Path) -> io::Result<Arc<Handle>> {
    use std::os::windows::io::AsRawHandle;
    let job = create(1, run)?;
    let mut member = fixture(root, "child").spawn()?;
    if let Err(error) = unsafe { win(AssignProcessToJobObject(job.0, member.as_raw_handle())) } {
        member.kill().ok();
        member.wait().ok();
        return Err(error);
    }
    wait_for(&root.join("ready"));
    let mut extra = fixture(root, "child").spawn()?;
    let refused = unsafe { win(AssignProcessToJobObject(job.0, extra.as_raw_handle())) };
    extra.kill().ok();
    extra.wait().ok();
    // A boundary that admitted the extra member cannot stand in for a refusal.
    if refused.is_ok() {
        return Err(io::Error::other(
            "The boundary admitted a second member at its limit",
        ));
    }
    Ok(job)
}

fn active_processes(job: &Handle) -> io::Result<u32> {
    let mut counts = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    unsafe {
        win(QueryInformationJobObject(
            job.0,
            JobObjectBasicAccountingInformation,
            std::ptr::from_mut(&mut counts).cast(),
            size_of_val(&counts) as u32,
            null_mut(),
        ))?;
    }
    Ok(counts.ActiveProcesses)
}

/// The live process IDs the OS reports for this run's job. A closed handle is
/// never used to name a process; membership comes from the job itself.
fn member_pids(job: &Handle) -> io::Result<Vec<u32>> {
    let mut capacity = 16usize;
    loop {
        let header = size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() - size_of::<usize>();
        let bytes = header + capacity * size_of::<usize>();
        let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let mut needed = 0u32;
        let queried = unsafe {
            QueryInformationJobObject(
                job.0,
                JobObjectBasicProcessIdList,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * size_of::<usize>()) as u32,
                &mut needed,
            )
        };
        if queried == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_MORE_DATA as i32) {
                // `needed` is a byte count, not a number of entries.
                let required = (needed as usize)
                    .saturating_sub(header)
                    .div_ceil(size_of::<usize>());
                capacity = required.max(capacity * 2);
                continue;
            }
            return Err(error);
        }
        // The layout starts with two counts followed by the variable process list.
        let assigned = unsafe { *buffer.as_ptr().cast::<u32>() } as usize;
        let listed = unsafe { *buffer.as_ptr().cast::<u32>().add(1) } as usize;
        if assigned > capacity {
            capacity = assigned;
            continue;
        }
        let ids = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<u8>().add(header).cast::<usize>(),
                listed.min(capacity),
            )
        };
        return Ok(ids.iter().map(|id| *id as u32).collect());
    }
}

/// What the OS could establish about a window owner's membership in this run's
/// exact job. Only `Member` authorizes a close request; `Unknown` fails closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Membership {
    Member,
    NotMember,
    Unknown,
}

impl Membership {
    /// The answer a successful direct query gives. It is definitive, so it is
    /// never overridden by the job's PID list.
    fn direct(member: bool) -> Self {
        if member {
            Self::Member
        } else {
            Self::NotMember
        }
    }
}

/// One member PID authorized for an enumeration pass. An open process handle
/// pins the PID, so the kernel cannot recycle it before the last post.
struct Authorized {
    pid: u32,
    pin: Option<Handle>,
}

/// Opens the target process with the first access combination the sandbox
/// permits. `PROCESS_SYNCHRONIZE` alone still pins the process object and
/// permits the signaled check; the query right is only needed for the direct
/// membership answer.
fn pin_process(pid: u32) -> Option<Handle> {
    for access in [
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
        PROCESS_SYNCHRONIZE,
        PROCESS_QUERY_LIMITED_INFORMATION,
    ] {
        let process = unsafe { OpenProcess(access, 0, pid) };
        if !process.is_null() {
            return Some(Handle(process, None));
        }
    }
    None
}

/// The direct process-handle answer. `None` means the query itself failed, not
/// that the process is a non-member.
fn direct_membership(job: &Handle, process: &Handle, pid: u32) -> Option<bool> {
    #[cfg(test)]
    if let Some(injected) = injection(pid) {
        return injected.answer();
    }
    #[cfg(not(test))]
    let _ = pid;
    let mut member = 0;
    (unsafe { IsProcessInJob(process.0, job.0, &mut member) } != 0).then_some(member != 0)
}

/// Classifies a window owner against this run's exact job. A definitive
/// `member == 0` is never overridden; only an unavailable answer falls back to
/// the job's own list, which is the documented AppContainer access path.
fn classify(job: &Handle, process: &Handle, pid: u32) -> Membership {
    if let Some(member) = direct_membership(job, process, pid) {
        return Membership::direct(member);
    }
    // An exiting process needs no close request; asking a recycled PID instead
    // would be worse than skipping this one.
    if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_OBJECT_0 {
        return Membership::NotMember;
    }
    // A transient query failure gets one retry before the list is trusted.
    if let Some(member) = direct_membership(job, process, pid) {
        return Membership::direct(member);
    }
    classify_by_list(job, pid)
}

/// The job's own PID list, read fresh. Absence is not proof of non-membership,
/// so a missing entry stays `Unknown` and never authorizes a post.
fn classify_by_list(job: &Handle, pid: u32) -> Membership {
    match member_pids(job) {
        Ok(pids) if pids.contains(&pid) => Membership::Member,
        _ => Membership::Unknown,
    }
}

struct CloseTargets<'a> {
    authorized: &'a [Authorized],
    posted: usize,
}

impl CloseTargets<'_> {
    /// The pin state recorded for an authorized PID. A PID outside the map is
    /// never posted to, even if its window is visible.
    fn authorization(&self, pid: u32) -> Option<bool> {
        self.authorized
            .iter()
            .find(|target| target.pid == pid)
            .map(|target| target.pin.is_some())
    }
}

/// The final owner recheck and the post it authorizes. The window must still be
/// owned by the authorized PID, and the post happens immediately when it is.
fn post_close(window: HWND, pid: u32, _pinned: bool) -> bool {
    let mut owner = 0u32;
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    if owner != pid {
        return false;
    }
    #[cfg(test)]
    record_post(pid, window as usize, _pinned);
    (unsafe { PostMessageW(window, WM_CLOSE, 0, 0) }) != 0
}

unsafe extern "system" fn close_owned_window(window: HWND, parameter: LPARAM) -> BOOL {
    let targets = &mut *(parameter as *mut CloseTargets<'_>);
    let mut pid = 0u32;
    GetWindowThreadProcessId(window, &mut pid);
    if pid == 0 {
        return 1;
    }
    let Some(pinned) = targets.authorization(pid) else {
        return 1;
    };
    if IsWindowVisible(window) == 0 || IsWindow(window) == 0 {
        return 1;
    }
    #[cfg(test)]
    if let Some((root, round)) = take_churn(pid) {
        churn_before_post(&root, round);
    }
    if post_close(window, pid, pinned) {
        targets.posted += 1;
    }
    1
}

/// Asks every visible top-level window owned by a member of this run to close.
/// This is the OS-level graceful request a game can turn into its own save and
/// exit. Windowless members simply receive no request, so the caller still
/// bounds how long it waits before forcing the tree down.
pub(super) fn request_close(job: &Handle) -> io::Result<usize> {
    let pids = member_pids(job)?;
    if pids.is_empty() {
        return Ok(0);
    }
    // Authorize and pin every member before enumeration. The open handles keep
    // each PID from being recycled until the last post, and this map is the
    // only set the callback may post to.
    let authorized: Vec<Authorized> = pids
        .into_iter()
        .filter_map(|pid| {
            let pin = pin_process(pid);
            let membership = match &pin {
                Some(process) => classify(job, process, pid),
                None => classify_by_list(job, pid),
            };
            (membership == Membership::Member).then_some(Authorized { pid, pin })
        })
        .collect();
    if authorized.is_empty() {
        return Ok(0);
    }
    let mut targets = CloseTargets {
        authorized: &authorized,
        posted: 0,
    };
    let parameter = (&mut targets as *mut CloseTargets<'_>) as LPARAM;
    if unsafe { EnumWindows(Some(close_owned_window), parameter) } == 0 {
        let error = io::Error::last_os_error();
        return Err(match error.raw_os_error() {
            Some(0) | None => io::Error::other("Window enumeration failed"),
            Some(_) => error,
        });
    }
    Ok(targets.posted)
}

/// Whether this run's own job currently reports no active members. Called only
/// while the owning guard still holds the boundary handle.
pub(super) fn is_empty(job: &Handle) -> io::Result<bool> {
    Ok(active_processes(job)? == 0)
}

pub(super) fn boundary_empty(run: Uuid) -> io::Result<bool> {
    let name = job_name(run);
    let handle = unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, name.as_ptr()) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(code) if code == ERROR_FILE_NOT_FOUND as i32 => Ok(true),
            _ => Err(error),
        };
    }
    let job = Handle(handle, None);
    Ok(active_processes(&job)? == 0)
}

pub(super) fn wait_empty(job: &Handle, timeout: Duration) -> io::Result<()> {
    let start = Instant::now();
    while active_processes(job)? != 0 {
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The protected process tree has not drained",
            ));
        }
        thread::sleep(remaining.min(Duration::from_millis(25)));
    }
    Ok(())
}

/// Terminates every member of one run's job. Repeating the call on an already
/// empty job succeeds, so a repeated stop request has no additional effect.
pub(super) fn terminate(job: &Handle) -> io::Result<()> {
    unsafe { win(TerminateJobObject(job.0, 1)) }
}

pub(super) fn stop_and_drain(job: &Handle) -> io::Result<()> {
    terminate(job)?;
    wait_empty(job, DRAIN_TIMEOUT)
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum Injected {
    /// The direct query fails, as it does when the sandbox refuses access.
    Fail,
    /// The direct query succeeds with this definitive answer.
    Answer(bool),
}

#[cfg(test)]
impl Injected {
    fn answer(self) -> Option<bool> {
        match self {
            Self::Fail => None,
            Self::Answer(member) => Some(member),
        }
    }
}

#[cfg(test)]
static INJECTIONS: std::sync::Mutex<Vec<(u32, Injected)>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn injection(pid: u32) -> Option<Injected> {
    INJECTIONS
        .lock()
        .unwrap()
        .iter()
        .find(|(id, _)| *id == pid)
        .map(|(_, injected)| *injected)
}

/// Removes an injected direct-query answer when the test ends.
#[cfg(test)]
struct Injection(u32);

#[cfg(test)]
impl Drop for Injection {
    fn drop(&mut self) {
        INJECTIONS.lock().unwrap().retain(|(id, _)| *id != self.0);
    }
}

#[cfg(test)]
fn inject(pid: u32, injected: Injected) -> Injection {
    INJECTIONS.lock().unwrap().push((pid, injected));
    Injection(pid)
}

/// The test-only destroy hook: the fixture owning the PID is asked to destroy
/// its current window before the post path continues.
#[cfg(test)]
static CHURN: std::sync::Mutex<Option<(u32, std::path::PathBuf, u32)>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
struct Churn;

#[cfg(test)]
impl Drop for Churn {
    fn drop(&mut self) {
        *CHURN.lock().unwrap() = None;
    }
}

#[cfg(test)]
fn arm_churn(pid: u32, root: &Path, round: u32) -> Churn {
    *CHURN.lock().unwrap() = Some((pid, root.to_path_buf(), round));
    Churn
}

#[cfg(test)]
fn take_churn(pid: u32) -> Option<(std::path::PathBuf, u32)> {
    let mut churn = CHURN.lock().unwrap();
    if !churn.as_ref().is_some_and(|(target, _, _)| *target == pid) {
        return None;
    }
    churn.take().map(|(_, root, round)| (root, round))
}

#[cfg(test)]
fn churn_before_post(root: &Path, round: u32) {
    std::fs::write(root.join(format!("churn-{round}")), []).unwrap();
    wait_for(&root.join(format!("destroyed-{round}")));
}

/// Records each authorized post so a test can assert the pin and the owner.
#[cfg(test)]
static POSTS: std::sync::Mutex<Vec<(u32, usize, bool)>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn record_post(pid: u32, window: usize, pinned: bool) {
    POSTS.lock().unwrap().push((pid, window, pinned));
}

#[cfg(test)]
fn observed_posts(pid: u32) -> Vec<(usize, bool)> {
    POSTS
        .lock()
        .unwrap()
        .iter()
        .filter(|(posted, _, _)| *posted == pid)
        .map(|(_, window, pinned)| (*window, *pinned))
        .collect()
}

#[cfg(test)]
const FIXTURE: &str = "windows::sandbox::job::tests::process_tree_fixture";
#[cfg(test)]
const ROOT: &str = "CARBON_JOB_TEST_TEMP";
#[cfg(test)]
const ROLE: &str = "CARBON_JOB_TEST_ROLE";
#[cfg(test)]
const NO_WINDOW: i32 = 73;
#[cfg(test)]
static IGNORE_CLOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
fn fixture(root: &Path, role: &str) -> std::process::Command {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", FIXTURE])
        .env(ROOT, root)
        .env(ROLE, role);
    child
}

#[cfg(test)]
fn wait_for(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !path.is_file() {
        assert!(Instant::now() < deadline, "Timed out waiting for fixture");
        thread::sleep(Duration::from_millis(10));
    }
}

/// A real top-level window owned by the fixture process. The message loop ends
/// when the window is closed, so an OS close request is observable as exit.
#[cfg(test)]
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, DestroyWindow, PostQuitMessage, WM_DESTROY,
    };
    match message {
        WM_CLOSE => {
            if IGNORE_CLOSE.load(Ordering::Relaxed) {
                0
            } else {
                DestroyWindow(window);
                0
            }
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

/// The class and title shared by the fixture windows in this process.
#[cfg(test)]
struct WindowClass {
    class: Vec<u16>,
    title: Vec<u16>,
    instance: windows_sys::Win32::Foundation::HINSTANCE,
}

#[cfg(test)]
fn window_class() -> io::Result<WindowClass> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{RegisterClassW, WNDCLASSW},
    };
    let class: Vec<u16> = std::ffi::OsStr::new("CarbonJobClosableFixture")
        .encode_wide()
        .chain([0])
        .collect();
    let title: Vec<u16> = std::ffi::OsStr::new("Carbon job close fixture")
        .encode_wide()
        .chain([0])
        .collect();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let registration = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&registration) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(WindowClass {
        class,
        title,
        instance,
    })
}

#[cfg(test)]
fn create_window(class: &WindowClass) -> io::Result<HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    let window = unsafe {
        CreateWindowExW(
            0,
            class.class.as_ptr(),
            class.title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            0,
            320,
            200,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            class.instance,
            std::ptr::null(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(window)
}

#[cfg(test)]
fn window_fixture(root: &Path, stubborn: bool) -> io::Result<()> {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, TranslateMessage, MSG,
    };
    IGNORE_CLOSE.store(stubborn, Ordering::Relaxed);
    let class = window_class()?;
    create_window(&class)?;
    std::fs::write(root.join("ready"), [])?;
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// A window fixture that can be asked to destroy its current window between the
/// authorization and the post, then create a fresh one for the next pass.
#[cfg(test)]
fn churn_fixture(root: &Path) -> io::Result<()> {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, DispatchMessageW, IsWindow, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        WM_QUIT,
    };
    IGNORE_CLOSE.store(false, Ordering::Relaxed);
    let class = window_class()?;
    let mut round = 0u32;
    'rounds: loop {
        let window = create_window(&class)?;
        std::fs::write(root.join(format!("ready-{round}")), [])?;
        loop {
            if root.join(format!("churn-{round}")).is_file() {
                unsafe { DestroyWindow(window) };
                std::fs::write(root.join(format!("destroyed-{round}")), [])?;
                wait_for(&root.join(format!("resume-{round}")));
                round += 1;
                continue 'rounds;
            }
            let mut message = MSG::default();
            while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
            {
                if message.message != WM_QUIT {
                    unsafe {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
            if unsafe { IsWindow(window) } == 0 {
                // The close request destroyed the window, so the run is over.
                return Ok(());
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Creates a named job that owns one live benign child for reservation tests.
#[cfg(test)]
pub(super) fn test_boundary(run: Uuid, root: &Path) -> io::Result<Arc<Handle>> {
    use std::os::windows::io::AsRawHandle;
    let job = create(2, run)?;
    let mut child = fixture(root, "child").spawn()?;
    if let Err(error) = unsafe { win(AssignProcessToJobObject(job.0, child.as_raw_handle())) } {
        child.kill().ok();
        child.wait().ok();
        return Err(error);
    }
    wait_for(&root.join("ready"));
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs, os::windows::io::AsRawHandle};

    #[test]
    fn process_tree_fixture() {
        let Some(root) = env::var_os(ROOT) else {
            return;
        };
        let root = Path::new(&root);
        match env::var(ROLE).unwrap().as_str() {
            "parent" => {
                wait_for(&root.join("admitted"));
                // The parent exits while its child is still a member of the OS job.
                drop(fixture(root, "child").spawn().unwrap());
            }
            "child" => {
                fs::write(root.join("ready"), []).unwrap();
                wait_for(&root.join("finish"));
            }
            role @ ("windowed" | "windowed-stubborn") => {
                if let Err(error) = window_fixture(root, role == "windowed-stubborn") {
                    fs::write(root.join("no-window"), format!("{:?}", error.kind())).unwrap();
                    std::process::exit(NO_WINDOW);
                }
            }
            "windowed-churn" => {
                if let Err(error) = churn_fixture(root) {
                    fs::write(root.join("no-window"), format!("{:?}", error.kind())).unwrap();
                    std::process::exit(NO_WINDOW);
                }
            }
            _ => panic!("Unknown fixture role"),
        }
    }

    fn surviving_child() -> (tempfile::TempDir, Arc<Handle>) {
        let root = tempfile::tempdir().unwrap();
        let job = create(2, Uuid::new_v4()).unwrap();
        let mut parent = fixture(root.path(), "parent").spawn().unwrap();
        if let Err(error) = unsafe { win(AssignProcessToJobObject(job.0, parent.as_raw_handle())) }
        {
            // The fixture is still waiting for admission outside the job's cleanup boundary.
            parent.kill().unwrap();
            parent.wait().unwrap();
            panic!("Could not admit the fixture parent to the job: {error}");
        }
        fs::write(root.path().join("admitted"), []).unwrap();
        assert_eq!(
            unsafe { WaitForSingleObject(parent.as_raw_handle(), 15_000) },
            WAIT_OBJECT_0
        );
        assert!(parent.wait().unwrap().success());
        wait_for(&root.path().join("ready"));
        assert_eq!(active_processes(&job).unwrap(), 1);
        (root, job)
    }

    /// Admits one fixture process with a real window to a fresh job. Returns
    /// `None` when this host cannot create an addressable window, which is a
    /// host limitation rather than a supervision failure.
    fn window_boundary(
        run: Uuid,
        root: &Path,
        stubborn: bool,
    ) -> Option<(Arc<Handle>, std::process::Child)> {
        let role = if stubborn {
            "windowed-stubborn"
        } else {
            "windowed"
        };
        window_boundary_role(run, root, role, "ready")
    }

    /// Admits one fixture process that reports readiness through `ready` to a
    /// fresh job.
    fn window_boundary_role(
        run: Uuid,
        root: &Path,
        role: &str,
        ready: &str,
    ) -> Option<(Arc<Handle>, std::process::Child)> {
        let job = create(2, run).unwrap();
        let mut child = fixture(root, role).spawn().unwrap();
        if let Err(error) = unsafe { win(AssignProcessToJobObject(job.0, child.as_raw_handle())) } {
            child.kill().ok();
            child.wait().ok();
            panic!("Could not admit the fixture window to the job: {error}");
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if root.join(ready).is_file() {
                return Some((job, child));
            }
            if root.join("no-window").is_file() {
                child.wait().ok();
                eprintln!("This host cannot create an addressable fixture window");
                return None;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for the fixture window"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn root_exit_is_distinct_from_job_drain() {
        let (_first_root, first) = surviving_child();
        let (second_root, second) = surviving_child();
        assert_eq!(
            wait_empty(&first, Duration::ZERO).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        stop_and_drain(&first).unwrap();
        stop_and_drain(&first).unwrap();
        assert_eq!(active_processes(&first).unwrap(), 0);
        assert_eq!(active_processes(&second).unwrap(), 1);
        fs::write(second_root.path().join("finish"), []).unwrap();
        wait_empty(&second, DRAIN_TIMEOUT).unwrap();
    }

    #[test]
    fn a_suspended_root_is_terminated_before_it_runs() {
        use std::os::windows::process::CommandExt;
        let root = tempfile::tempdir().unwrap();
        let job = create(2, Uuid::new_v4()).unwrap();
        let mut command = fixture(root.path(), "child");
        command.creation_flags(0x0000_0004); // CREATE_SUSPENDED
        let mut child = command.spawn().unwrap();
        if let Err(error) = unsafe { win(AssignProcessToJobObject(job.0, child.as_raw_handle())) } {
            child.kill().ok();
            child.wait().ok();
            panic!("Could not admit the suspended fixture: {error}");
        }
        super::super::stop_suspended(child.as_raw_handle(), &job).unwrap();
        assert_eq!(active_processes(&job).unwrap(), 0);
        assert_eq!(child.wait().unwrap().code(), Some(1));
        // The fixture's first action would have been to write this marker.
        assert!(!root.path().join("ready").exists());
    }

    #[test]
    fn named_boundary_distinguishes_unknown_live_and_drained() {
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        // A run that never created a boundary is already empty.
        assert!(boundary_empty(run).unwrap());
        let job = test_boundary(run, root.path()).unwrap();
        assert!(!boundary_empty(run).unwrap());
        assert!(boundary_empty(Uuid::new_v4()).unwrap());
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !boundary_empty(run).unwrap() {
            assert!(Instant::now() < deadline, "The named job did not retire");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_close_request_reaches_the_run_window() {
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let Some((job, mut child)) = window_boundary(run, root.path(), false) else {
            return;
        };
        assert_eq!(request_close(&job).unwrap(), 1);
        wait_empty(&job, DRAIN_TIMEOUT).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(0));
    }

    #[test]
    fn a_window_that_ignores_the_close_survives_until_the_bound() {
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let Some((job, mut child)) = window_boundary(run, root.path(), true) else {
            return;
        };
        assert_eq!(request_close(&job).unwrap(), 1);
        assert_eq!(
            wait_empty(&job, Duration::from_millis(300))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(active_processes(&job).unwrap(), 1);
        terminate(&job).unwrap();
        wait_empty(&job, DRAIN_TIMEOUT).unwrap();
        child.wait().ok();
    }

    #[test]
    fn a_close_request_skips_windows_outside_the_run() {
        let outsider_root = tempfile::tempdir().unwrap();
        let mut outsider = fixture(outsider_root.path(), "windowed").spawn().unwrap();
        wait_for(&outsider_root.path().join("ready"));
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let Some((job, mut member)) = window_boundary(run, root.path(), false) else {
            outsider.kill().ok();
            outsider.wait().ok();
            return;
        };
        // Only the run's own window is a member, so only it is asked to close.
        assert_eq!(request_close(&job).unwrap(), 1);
        wait_empty(&job, DRAIN_TIMEOUT).unwrap();
        assert_eq!(member.wait().unwrap().code(), Some(0));
        assert!(
            outsider.try_wait().unwrap().is_none(),
            "a window outside the run must not receive the request"
        );
        outsider.kill().ok();
        outsider.wait().ok();
    }

    #[test]
    fn an_empty_run_receives_no_close_request() {
        let run = Uuid::new_v4();
        let job = create(1, run).unwrap();
        assert_eq!(request_close(&job).unwrap(), 0);
    }

    /// Q2: the finding itself. A live member whose direct membership query is
    /// unavailable must still be closed through the job's own PID list.
    #[test]
    fn an_unavailable_membership_query_falls_back_to_the_job_list() {
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let Some((job, mut child)) = window_boundary(run, root.path(), false) else {
            return;
        };
        let pid = child.id();
        let _injection = inject(pid, Injected::Fail);
        let process = pin_process(pid).expect("a same-user fixture must be pinnable");
        assert_eq!(classify(&job, &process, pid), Membership::Member);
        drop(process);
        // The direct query is unavailable, so the fresh job list authorizes the
        // one post that the finding used to skip.
        assert_eq!(request_close(&job).unwrap(), 1);
        wait_empty(&job, DRAIN_TIMEOUT).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(0));
        let posts = observed_posts(pid);
        assert_eq!(posts.len(), 1);
        assert!(
            posts.iter().all(|(_, pinned)| *pinned),
            "the post must happen while the PID is pinned"
        );
    }

    /// Q3: a definitive `member == 0` must win over the job list, otherwise a
    /// recycled PID could be re-authorized.
    #[test]
    fn a_definitive_non_member_is_not_reauthorized_by_the_job_list() {
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let Some((job, mut child)) = window_boundary(run, root.path(), false) else {
            return;
        };
        let pid = child.id();
        // The fixture is a job member, so a list fallback would say `Member`.
        let _injection = inject(pid, Injected::Answer(false));
        let process = pin_process(pid).expect("a same-user fixture must be pinnable");
        assert_eq!(classify(&job, &process, pid), Membership::NotMember);
        drop(process);
        assert_eq!(request_close(&job).unwrap(), 0);
        assert!(observed_posts(pid).is_empty());
        assert!(
            child.try_wait().unwrap().is_none(),
            "an unrelated window must stay open"
        );
        terminate(&job).unwrap();
        wait_empty(&job, DRAIN_TIMEOUT).unwrap();
        child.wait().ok();
    }

    /// Q5: the open pin keeps the kernel from recycling the PID until the post.
    #[test]
    fn a_pinned_pid_cannot_be_recycled_before_the_post() {
        let root = tempfile::tempdir().unwrap();
        let job = create(2, Uuid::new_v4()).unwrap();
        let mut member = fixture(root.path(), "child").spawn().unwrap();
        if let Err(error) = unsafe { win(AssignProcessToJobObject(job.0, member.as_raw_handle())) }
        {
            member.kill().ok();
            member.wait().ok();
            panic!("Could not admit the fixture: {error}");
        }
        wait_for(&root.path().join("ready"));
        let pid = member.id();
        let pin = pin_process(pid).expect("a same-user fixture must be pinnable");
        member.kill().unwrap();
        member.wait().unwrap();
        for _ in 0..24 {
            let mut other = fixture(root.path(), "child").spawn().unwrap();
            let other_pid = other.id();
            other.kill().ok();
            other.wait().ok();
            assert_ne!(other_pid, pid, "a pinned PID was recycled");
        }
        drop(pin);
        wait_empty(&job, DRAIN_TIMEOUT).unwrap();
        // The released PID is not authorized by the now-empty job, so a
        // recycled process cannot receive a close request.
        assert_eq!(request_close(&job).unwrap(), 0);
    }

    /// Q6: a window destroyed between the checks produces a clean skip, and an
    /// unrelated window never receives the close request across the churn.
    #[test]
    fn a_window_destroyed_before_the_post_is_not_misdirected() {
        let sentinel_root = tempfile::tempdir().unwrap();
        let mut sentinel = fixture(sentinel_root.path(), "windowed").spawn().unwrap();
        wait_for(&sentinel_root.path().join("ready"));
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let Some((job, mut child)) =
            window_boundary_role(run, root.path(), "windowed-churn", "ready-0")
        else {
            sentinel.kill().ok();
            sentinel.wait().ok();
            return;
        };
        let pid = child.id();
        // Round 0: the authorized window disappears before the post.
        {
            let _hook = arm_churn(pid, root.path(), 0);
            assert_eq!(request_close(&job).unwrap(), 0);
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "the fixture should wait for the next window"
        );
        assert!(observed_posts(pid).is_empty());
        fs::write(root.path().join("resume-0"), []).unwrap();
        wait_for(&root.path().join("ready-1"));
        // Round 1: a fresh window, possibly with the reused HWND value, is the
        // only one that receives the request.
        assert_eq!(request_close(&job).unwrap(), 1);
        wait_empty(&job, DRAIN_TIMEOUT).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(0));
        assert_eq!(observed_posts(pid).len(), 1);
        assert!(observed_posts(sentinel.id()).is_empty());
        assert!(
            sentinel.try_wait().unwrap().is_none(),
            "an unrelated window must stay open"
        );
        sentinel.kill().ok();
        sentinel.wait().ok();
    }

    #[test]
    fn an_existing_job_name_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let first = test_boundary(run, root.path()).unwrap();
        assert!(create(1, run).is_err());
        drop(first);
    }

    #[test]
    fn the_named_job_denies_control_opens() {
        let root = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let job = test_boundary(run, root.path()).unwrap();
        let name = job_name(run);
        let denied = unsafe {
            OpenJobObjectW(
                windows_sys::Win32::System::SystemServices::JOB_OBJECT_SET_ATTRIBUTES,
                0,
                name.as_ptr(),
            )
        };
        assert!(denied.is_null());
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED as i32)
        );
        drop(job);
    }

    #[test]
    fn a_qualified_limit_refuses_an_extra_member_and_reports_the_reason() {
        let root = tempfile::tempdir().unwrap();
        let job = create(1, Uuid::new_v4()).unwrap();
        let mut first = fixture(root.path(), "child").spawn().unwrap();
        if let Err(error) = unsafe { win(AssignProcessToJobObject(job.0, first.as_raw_handle())) } {
            first.kill().ok();
            first.wait().ok();
            panic!("Could not admit the first fixture: {error}");
        }
        wait_for(&root.path().join("ready"));
        // Admitting the only allowed member is not a refusal.
        assert_eq!(refusal(&job), None);
        // The boundary is now at its qualified limit, so a second member is refused.
        let mut second = fixture(root.path(), "child").spawn().unwrap();
        let refused = unsafe { win(AssignProcessToJobObject(job.0, second.as_raw_handle())) };
        second.kill().ok();
        second.wait().ok();
        assert!(refused.is_err(), "the boundary admitted a second member");
        // The OS reports the refusal on the boundary's own completion port, so the
        // record can name the reason instead of inferring it from a missing process.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut reason = refusal(&job);
        while reason.is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
            reason = refusal(&job);
        }
        assert_eq!(reason, Some(ResourceLimit::ActiveProcess));
        fs::write(root.path().join("finish"), []).unwrap();
        assert!(first.wait().unwrap().success());
    }
}
