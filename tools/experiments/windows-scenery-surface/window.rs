// SPDX-License-Identifier: MPL-2.0
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::{Mutex, OnceLock};

static WAKE: OnceLock<Mutex<mpsc::Sender<()>>> = OnceLock::new();
extern "C" fn wake_view() {
    if let Some(sender) = WAKE.get() {
        if let Ok(mut sender) = sender.lock() {
            let _ = sender.try_send(());
        }
    }
}
use std::{
    os::windows::ffi::OsStrExt,
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn carbon_research_init(
        clip: *const u16,
        readback: bool,
        freeze_at: i64,
        loop_trial: bool,
        hold_landmarks: bool,
        asynchronous: bool,
        wake: extern "C" fn(),
    );
    fn carbon_research_show_frames() -> bool;
    fn carbon_research_watch_window(hwnd: isize) -> bool;
    fn carbon_research_finish();
}

struct Study {
    started: Instant,
    duration: Duration,
}

impl Render for Study {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.started.elapsed() >= self.duration {
            cx.quit();
        } else if unsafe { carbon_research_show_frames() } {
            window.request_animation_frame();
        }
        div()
            .size_full()
            .bg(rgb(0x182128))
            .child(
                div()
                    .absolute()
                    .left(px(24.))
                    .top(px(12.))
                    .text_color(rgb(0xffffff))
                    .child("Carbon Desktop    /    Scenery presentation study"),
            )
            .child(
                div()
                    .absolute()
                    .left(px(24.))
                    .top(px(48.))
                    .w(px(930.))
                    .h(px(510.))
                    .overflow_hidden()
                    .child(
                        canvas(
                            |_, _, _| (),
                            |bounds, _, window, _| window.paint_research_video(bounds),
                        )
                        .w(px(960.))
                        .h(px(540.)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(64.))
                    .top(px(82.))
                    .w(px(218.))
                    .h(px(52.))
                    .bg(rgb(0x23463d))
                    .text_color(rgb(0xffffff))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .child("GPUI foreground"),
            )
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let clip = std::path::PathBuf::from(args.next().expect("required local MP4"));
    assert!(
        clip.is_file() && clip.is_absolute(),
        "expected an absolute local file"
    );
    let mode = args.next().expect("surface or readback");
    assert!(mode == "surface" || mode == "readback" || mode == "async");
    let asynchronous = mode == "async";
    let duration = args
        .next()
        .and_then(|v| v.to_str()?.parse::<u64>().ok())
        .unwrap_or(12)
        .clamp(2, 60);
    let (freeze_at, loop_trial, hold_landmarks) =
        match args.next().as_deref().and_then(|v| v.to_str()) {
            None => (-1, false, false),
            Some("freeze") => (29_999_000, false, false), // 3 s (allow for 100 ns PTS rounding)
            Some("freeze-first") => (0, false, false),
            Some("loop") => (-1, true, false),
            Some("loop-witness") => (-1, true, true),
            _ => panic!("expected freeze, freeze-first, loop, loop-witness or no capture argument"),
        };
    let mut path: Vec<_> = clip.as_os_str().encode_wide().collect();
    path.push(0);
    unsafe {
        carbon_research_init(
            path.as_ptr(),
            mode == "readback",
            freeze_at,
            loop_trial,
            hold_landmarks,
            asynchronous,
            wake_view,
        );
    }
    let (sender, mut receiver) = mpsc::channel(1);
    WAKE.set(Mutex::new(sender)).expect("install window wake");
    Application::new().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(1024.), px(608.)), cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Carbon scenery surface study".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                window.activate_window();
                if asynchronous {
                    let handle =
                        HasWindowHandle::window_handle(window).expect("native GPUI window");
                    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                        panic!("Windows required")
                    };
                    assert!(
                        unsafe { carbon_research_watch_window(handle.hwnd.get()) },
                        "watch native window"
                    );
                }
                cx.new(move |cx: &mut Context<Study>| {
                    if asynchronous {
                        cx.spawn(async move |this, cx| {
                            while receiver.next().await.is_some() {
                                if this.update(cx, |_, cx| cx.notify()).is_err() {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    Study {
                        started: Instant::now(),
                        duration: Duration::from_secs(duration),
                    }
                })
            },
        )
        .expect("open GPUI study window");
        cx.activate(true);
    });
    unsafe {
        carbon_research_finish();
    }
}
