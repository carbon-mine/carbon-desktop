//! Test-only one-shot injected I/O failures for recovery tests.
//!
//! This module is compiled only under `cfg(test)`, so a production build has no fault symbols,
//! thread-local state or branches on the copy and publish paths.
//!
//! The seam returns a bounded [`std::io::Error`] at a named write or publish boundary without
//! touching the filesystem. Scoped transfer workers do not inherit thread-local state.
//! [`capture`] and [`inherit`] copy an armed fault into each worker before it reaches the
//! staged-object write boundaries.

use std::io;

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
thread_local! {
    static FAULT: std::cell::Cell<Option<Armed>> = const { std::cell::Cell::new(None) };
}

/// An armed fault copied into a scoped worker thread.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[derive(Clone, Copy)]
pub(crate) struct Armed(&'static str, io::ErrorKind);

/// Scoped test seam. Dropping the guard clears an armed point that the operation never reached,
/// so a stopped or panicking preparation cannot leak the injected failure into a later test.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[must_use = "hold the fault guard across the operation"]
pub(crate) struct Fault(&'static str);

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
impl Drop for Fault {
    fn drop(&mut self) {
        FAULT.with(|armed| {
            if armed.get().is_some_and(|fault| fault.0 == self.0) {
                armed.set(None);
            }
        });
    }
}

/// Arm a one-shot failure for the next check at `point` on this thread.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub(crate) fn fail_at(point: &'static str, kind: io::ErrorKind) -> Fault {
    FAULT.with(|armed| armed.set(Some(Armed(point, kind))));
    Fault(point)
}

/// Fail once when the current thread reaches `point`.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub(crate) fn check(point: &'static str) -> Result<(), io::Error> {
    FAULT.with(|armed| match armed.get() {
        Some(Armed(armed_point, kind)) if armed_point == point => {
            armed.set(None);
            Err(io::Error::from(kind))
        }
        _ => Ok(()),
    })
}

/// Read the arm owned by this thread so a scoped worker can inherit a copy.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub(crate) fn capture() -> Option<Armed> {
    FAULT.with(|armed| armed.get())
}

/// Install an inherited arm on a scoped worker thread.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub(crate) fn inherit(armed: Option<Armed>) {
    FAULT.with(|current| current.set(armed));
}

/// A test build on an unsupported target has no injection state.
#[cfg(not(all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
#[inline(always)]
pub(crate) fn check(_: &'static str) -> Result<(), io::Error> {
    Ok(())
}
