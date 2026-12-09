// SPDX-License-Identifier: MPL-2.0
#[cfg(any(windows, target_os = "linux"))]
use super::Picker;
use super::{Launcher, Preference, popup};
use gpui::{App, Bounds, Context, Window, WindowBounds, actions, point, px, size};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

#[cfg(not(windows))]
mod fixed_platform;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
mod work_area;

/// Capture-only window resizing is gated in `main.rs` and must never be set
/// by an installed build.
pub fn configure_main_window(window: &mut Window, allow_resize: bool) {
    #[cfg(windows)]
    windows::configure_fixed_window(window, allow_resize);
    #[cfg(not(windows))]
    {
        let _ = allow_resize;
        fixed_platform::configure(window);
    }
}

/// Keeps the native minimize subclass alive for the launcher window.
#[cfg(windows)]
pub(super) struct MinimizeWatch {
    _subclass: windows::MinimizeWatch,
}

/// GPUI skips its resize callback and frame requests when Windows minimizes a
/// window, so observe `WM_SIZE` in the native shell and suspend Home before
/// another movie frame is decoded. Restore publishes the opposite transition.
#[cfg(windows)]
pub(super) fn watch_minimize(window: &Window, cx: &mut Context<Launcher>) -> Option<MinimizeWatch> {
    let (send, receive) = async_channel::unbounded();
    let subclass = windows::watch_minimize(window, send)?;
    cx.spawn(async move |this, cx| {
        while let Ok(minimized) = receive.recv().await {
            let _ = this.update(cx, |launcher, cx| {
                launcher.set_home_minimized(minimized, cx);
            });
        }
    })
    .detach();
    Some(MinimizeWatch {
        _subclass: subclass,
    })
}

/// Compositors choose whether to honor native size hints. GPUI exposes the
/// configured size and state, so request the fixed content size or leave an
/// imposed maximize/fullscreen state once per distinct configuration.
#[cfg(target_os = "linux")]
pub fn keep_main_windowed(
    window: &mut Window,
    target: gpui::Size<gpui::Pixels>,
    cx: &Context<Launcher>,
) {
    #[derive(Clone, Copy, PartialEq)]
    enum Correction {
        LeaveFullscreen,
        Restore,
        Resize(gpui::Size<gpui::Pixels>),
    }

    let mut last_request = None;
    cx.observe_window_bounds(window, move |_, window, cx| {
        // GPUI 0.2.2 reports X11 fullscreen only through `is_fullscreen()`;
        // `window_bounds()` stays Windowed or Maximized while the flag is set.
        let request = if window.is_fullscreen() {
            Some(Correction::LeaveFullscreen)
        } else {
            match window.window_bounds() {
                WindowBounds::Fullscreen(_) => Some(Correction::LeaveFullscreen),
                WindowBounds::Maximized(_) => Some(Correction::Restore),
                WindowBounds::Windowed(bounds) if bounds.size != target => {
                    Some(Correction::Resize(bounds.size))
                }
                _ => None,
            }
        };
        if request == last_request {
            return;
        }
        last_request = request;
        if let Some(action) = request {
            window.defer(cx, move |window, _| match action {
                Correction::LeaveFullscreen => {
                    if window.is_fullscreen() {
                        window.toggle_fullscreen();
                    }
                }
                Correction::Restore => {
                    if matches!(window.window_bounds(), WindowBounds::Maximized(_)) {
                        window.zoom_window();
                    }
                }
                Correction::Resize(_) => match window.window_bounds() {
                    WindowBounds::Windowed(bounds) if bounds.size != target => {
                        window.resize(target);
                    }
                    _ => {}
                },
            });
        }
    })
    .detach();
}
#[cfg(windows)]
pub use windows::{NativeMenu, apply_frame, configure_renderer};
#[cfg(not(windows))]
pub fn apply_frame(_: &Window, _: bool) {}

actions!(shell, [CloseLauncher, OpenFile, OpenView]);

#[derive(Clone, Copy)]
pub enum Page {
    File,
    View,
}
#[cfg(any(windows, target_os = "linux"))]
#[derive(Clone, Copy)]
pub enum Command {
    New,
    Import,
    Close,
    Find,
    Activity,
    Appearance(Preference),
}

pub fn bind_menu_keys(cx: &mut App) {
    #[cfg(target_os = "linux")]
    linux::bind_keys(cx);
    #[cfg(not(target_os = "linux"))]
    let _ = cx;
}

#[derive(Serialize, Deserialize)]
struct Placement {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display_uuid: Option<String>,
}

/// Read a small JSON preference file. The default cap keeps other callers from
/// reading unbounded user files; `read_at_most` exists for callers whose
/// documents can legitimately exceed it.
pub(super) fn read<T: serde::de::DeserializeOwned>(root: &Path, file: &str) -> Option<T> {
    read_at_most(root, file, 4096)
}

pub(super) fn read_at_most<T: serde::de::DeserializeOwned>(
    root: &Path,
    file: &str,
    limit: u64,
) -> Option<T> {
    let path = root.join(file);
    let info = fs::symlink_metadata(&path).ok()?;
    if !info.is_file() || info.len() > limit {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(super) fn write(root: &Path, file: &str, value: &impl Serialize) -> std::io::Result<()> {
    fs::create_dir_all(root)?;
    let mut staged = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut staged, value)?;
    staged.flush()?;
    staged.as_file().sync_all()?;
    staged.persist(root.join(file))?;
    Ok(())
}

pub fn preference(root: &Path) -> Preference {
    read(root, "shell-appearance.json").unwrap_or_default()
}

impl Placement {
    fn usable(&self, screens: &[Bounds<gpui::Pixels>]) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && (1.0..=32768.0).contains(&self.width)
            && (1.0..=32768.0).contains(&self.height)
            && screens.iter().any(|s| {
                // Leave a usable section of the caption and the upper content on one live display.
                let left = self.x.max(f32::from(s.origin.x));
                let right = (self.x + self.width).min(f32::from(s.right()));
                let fit = default_window(*s).size;
                self.width >= f32::from(fit.width).min(380.)
                    && self.height >= f32::from(fit.height).min(420.)
                    && right - left >= self.width.min(96.)
                    && self.y >= f32::from(s.origin.y) - 4.
                    && self.y + self.height.min(48.) <= f32::from(s.bottom())
            })
    }
}

/// Owner-selected width measured in the reference launcher's client at 96 DPI.
const DEFAULT_CLIENT_WIDTH: f32 = 1368.0;
/// GPUI's Win32 layout includes the native menu; 808 yields a 788px client at 96 DPI.
const DEFAULT_LAYOUT_HEIGHT: f32 = 808.0;
/// Total logical space, across both sides, that ordinary native captions and
/// resize borders add around the client area. Reserve it before fitting a
/// window into a small work area.
const NATIVE_FRAME_WIDTH: f32 = 16.0;
const NATIVE_FRAME_HEIGHT: f32 = 40.0;

/// Convert a physical work-area rectangle into GPUI logical pixels.
///
/// GPUI exposes logical display and window bounds, while Win32 monitor
/// rectangles are physical. Dividing each edge by one monitor scale factor
/// keeps taskbar offsets and negative origins aligned with GPUI coordinates.
#[cfg(any(windows, test))]
fn logical_work_area(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    scale_factor: f32,
) -> Option<Bounds<gpui::Pixels>> {
    if !scale_factor.is_finite() || scale_factor <= 0.0 || right <= left || bottom <= top {
        return None;
    }
    Some(Bounds::new(
        point(
            px(left as f32 / scale_factor),
            px(top as f32 / scale_factor),
        ),
        size(
            px((i64::from(right) - i64::from(left)) as f32 / scale_factor),
            px((i64::from(bottom) - i64::from(top)) as f32 / scale_factor),
        ),
    ))
}

/// GPUI passes the rectangle to Win32 WINDOWPLACEMENT. Its origin is in
/// workspace coordinates; Windows applies a top or left taskbar offset itself.
#[cfg(any(windows, test))]
fn windows_placement_area(
    monitor_origin: (i32, i32),
    work: [i32; 4],
    scale: f32,
) -> Option<Bounds<gpui::Pixels>> {
    let [left, top, right, bottom] = work;
    let mut bounds = logical_work_area(left, top, right, bottom, scale)?;
    bounds.origin = point(
        px(monitor_origin.0 as f32 / scale),
        px(monitor_origin.1 as f32 / scale),
    );
    Some(bounds)
}

/// Center the preferred client size in the usable area, reserving normal native
/// decorations and shrinking only when the area cannot hold the preference.
fn default_window(work_area: Bounds<gpui::Pixels>) -> Bounds<gpui::Pixels> {
    let available_width = (f32::from(work_area.size.width) - NATIVE_FRAME_WIDTH).max(1.0);
    let available_height = (f32::from(work_area.size.height) - NATIVE_FRAME_HEIGHT).max(1.0);
    let width = DEFAULT_CLIENT_WIDTH.min(available_width);
    let height = DEFAULT_LAYOUT_HEIGHT.min(available_height);
    Bounds::new(
        point(
            px(f32::from(work_area.origin.x) + (f32::from(work_area.size.width) - width) / 2.0),
            px(f32::from(work_area.origin.y) + (f32::from(work_area.size.height) - height) / 2.0),
        ),
        size(px(width), px(height)),
    )
}

fn usable_placement(pos: &Placement, cx: &App) -> bool {
    let screens: Vec<_> = cx.displays().into_iter().map(|s| s.bounds()).collect();
    pos.usable(&screens) || work_area::primary(cx).is_some_and(|work| pos.usable(&[work]))
}

fn fixed_bounds(area: Bounds<gpui::Pixels>, saved: Option<&Placement>) -> Bounds<gpui::Pixels> {
    let mut result = default_window(area);
    if let Some(saved) = saved {
        let origin = point(px(saved.x), px(saved.y));
        if saved.x.is_finite() && saved.y.is_finite() && area.contains(&origin) {
            let margin_x =
                ((area.size.width - result.size.width) / 2.).min(px(NATIVE_FRAME_WIDTH / 2.));
            let margin_y =
                ((area.size.height - result.size.height) / 2.).min(px(NATIVE_FRAME_HEIGHT / 2.));
            // `max` then `min` matches `clamp` for ordered bounds and cannot
            // panic if independent f32 rounding reverses them.
            result.origin = point(
                origin
                    .x
                    .max(area.left() + margin_x)
                    .min(area.right() - result.size.width - margin_x),
                origin
                    .y
                    .max(area.top() + margin_y)
                    .min(area.bottom() - result.size.height - margin_y),
            );
        }
    }
    result
}

pub fn initial_bounds(root: &Path, cx: &App) -> (WindowBounds, Option<gpui::DisplayId>) {
    let saved = read::<Placement>(root, "shell-placement.json");
    let primary = cx.primary_display();
    let saved_origin = saved.as_ref().map(|pos| point(px(pos.x), px(pos.y)));
    let displays = cx.displays();
    let by_identity = saved.as_ref().and_then(|placement| {
        let id = uuid::Uuid::parse_str(placement.display_uuid.as_deref()?).ok()?;
        displays.iter().find(|d| d.uuid().ok() == Some(id)).cloned()
    });
    let chosen = by_identity
        .or_else(|| {
            primary
                .as_ref()
                .filter(|d| saved_origin.is_some_and(|pos| d.bounds().contains(&pos)))
                .cloned()
        })
        .or_else(|| {
            displays
                .into_iter()
                .find(|d| saved_origin.is_some_and(|pos| d.bounds().contains(&pos)))
        })
        .or(primary);
    let area = chosen
        .as_ref()
        .map(|d| work_area::for_display(cx, d.id(), saved_origin).unwrap_or_else(|| d.bounds()));
    let bounds = area
        .map(|area| fixed_bounds(area, saved.as_ref()))
        .unwrap_or_else(|| {
            Bounds::new(
                point(px(0.), px(0.)),
                size(px(DEFAULT_CLIENT_WIDTH), px(DEFAULT_LAYOUT_HEIGHT)),
            )
        });
    (WindowBounds::Windowed(bounds), chosen.map(|d| d.id()))
}

impl Launcher {
    pub(super) fn allow_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picker_open {
            return false;
        }
        if let Some(popup) = self.popup {
            let _ = popup.update(cx, |_, child, _| child.activate_window());
            return false;
        }
        if self.task.as_ref().is_some_and(|t| t.protects_session) {
            self.main_window = Some(window.window_handle());
            let launcher = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = launcher.update(cx, |launcher, cx| {
                    if launcher.popup.is_none()
                        && launcher
                            .task
                            .as_ref()
                            .is_some_and(|task| task.protects_session)
                    {
                        popup::open(launcher, popup::Kind::CloseGuard, window, cx);
                    }
                });
            });
            return false;
        }
        let status = window.window_bounds();
        let WindowBounds::Windowed(b) = status else {
            return true;
        };
        let pos = Placement {
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            width: b.size.width.into(),
            height: b.size.height.into(),
            maximized: false,
            display_uuid: window
                .display(cx)
                .and_then(|d| d.uuid().ok())
                .map(|id| id.to_string()),
        };
        if usable_placement(&pos, cx)
            && let Err(error) = write(&self.root.path, "shell-placement.json", &pos)
        {
            eprintln!("Could not save window placement: {error}");
        }
        true
    }

    pub(super) fn close_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_none() && !self.picker_open && self.allow_close(window, cx) {
            window.remove_window();
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(super) fn shell_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popup.is_some() || self.picker_open {
            return;
        }
        match command {
            Command::New => self.editor(popup::Mode::Create, window, cx),
            Command::Import => self.pick(Picker::Pack, window, cx),
            Command::Close => self.close_from_menu(window, cx),
            Command::Find => self.find(window, cx),
            Command::Activity => self.activity_focus.focus(window),
            Command::Appearance(preference) => {
                self.preference = preference;
                self.applied_dark = None;
                if let Err(error) = write(&self.root.path, "shell-appearance.json", &preference) {
                    self.message = format!("Could not save appearance: {error}");
                }
                #[cfg(windows)]
                if let Some(menu) = &self.native_menu {
                    menu.select(preference);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn open_shell_menu(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_os = "linux")]
        linux::open(self, page, window, cx);
        #[cfg(not(target_os = "linux"))]
        let _ = (page, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<gpui::Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn legacy_maximize_and_size_are_ignored_while_position_survives() {
        let saved = Placement {
            x: 110.,
            y: 85.,
            width: 600.,
            height: 500.,
            maximized: true,
            display_uuid: None,
        };
        let b = fixed_bounds(area(0., 0., 2560., 1440.), Some(&saved));
        assert_eq!(b.origin, point(px(110.), px(85.)));
        assert_eq!(b.size, size(px(1368.), px(808.)));
        assert_eq!(
            fixed_bounds(area(-800., 0., 800., 600.), Some(&saved)),
            default_window(area(-800., 0., 800., 600.))
        );
    }

    #[test]
    fn windows_does_not_apply_a_left_or_top_taskbar_twice() {
        assert_eq!(
            windows_placement_area((0, 0), [50, 75, 1600, 900], 1.25),
            Some(area(0., 0., 1240., 660.))
        );
        assert_eq!(
            windows_placement_area((-1600, 0), [-1550, 75, 0, 900], 1.25),
            Some(area(-1280., 0., 1240., 660.))
        );
    }

    #[test]
    fn small_monitor_can_restore_its_fitted_size() {
        let screen = area(0., 0., 320., 400.);
        let b = default_window(screen);
        let placement = Placement {
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            width: b.size.width.into(),
            height: b.size.height.into(),
            maximized: true,
            display_uuid: None,
        };
        assert!(placement.usable(&[screen]));
        assert!(!placement.usable(&[area(0., 0., 1920., 1080.)]));
    }

    #[test]
    fn first_run_uses_measured_width_centered_on_the_work_area() {
        let bounds = default_window(area(0., 0., 1920., 1040.));
        assert_eq!(bounds.size, size(px(1368.), px(808.)));
        assert_eq!(bounds.origin, point(px(276.), px(116.)));

        // The preferred height survives a work area that can still hold it.
        let nearly_short = default_window(area(0., 0., 1920., 848.));
        assert_eq!(nearly_short.size.height, px(808.));
        let short = default_window(area(0., 0., 1920., 780.));
        assert_eq!(short.size.height, px(740.));
    }

    #[test]
    fn first_run_centers_on_a_negative_origin_work_area() {
        let bounds = default_window(area(-1920., 0., 1920., 1040.));
        assert_eq!(bounds.size, size(px(1368.), px(808.)));
        assert_eq!(bounds.origin, point(px(-1644.), px(116.)));
    }

    #[test]
    fn physical_work_area_converts_125_percent_without_mixing_units() {
        // A 2400x1080 physical 125% monitor left of the primary display, with a
        // 40px taskbar: 1920x832 logical work area starting at -1920.
        let work_area = logical_work_area(-2400, 0, 0, 1040, 1.25).unwrap();
        assert_eq!(work_area, area(-1920., 0., 1920., 832.));

        let bounds = default_window(work_area);
        assert_eq!(bounds.size, size(px(1368.), px(792.)));
        assert_eq!(bounds.origin, point(px(-1644.), px(20.)));

        assert_eq!(logical_work_area(0, 0, 0, 1080, 1.25), None);
        assert_eq!(logical_work_area(0, 0, 1920, 1080, 0.), None);
    }

    #[test]
    fn tiny_work_area_reserves_normal_native_decorations() {
        let work_area = area(100., 50., 800., 560.);
        let bounds = default_window(work_area);
        assert_eq!(bounds.size, size(px(784.), px(520.)));
        assert_eq!(bounds.origin, point(px(108.), px(70.)));

        // Client bounds plus the reserved caption/border fit the work area.
        assert_eq!(f32::from(bounds.origin.x) - NATIVE_FRAME_WIDTH / 2.0, 100.);
        assert_eq!(f32::from(bounds.origin.y) - NATIVE_FRAME_HEIGHT / 2.0, 50.);
        assert_eq!(
            f32::from(bounds.origin.x) + f32::from(bounds.size.width) + NATIVE_FRAME_WIDTH / 2.0,
            900.
        );
        assert_eq!(
            f32::from(bounds.origin.y) + f32::from(bounds.size.height) + NATIVE_FRAME_HEIGHT / 2.0,
            610.
        );
    }

    #[test]
    fn rejects_unrecoverable_placement_and_keeps_negative_coordinate_display() {
        let screen = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1080.)));
        let mut p = Placement {
            x: -1500.,
            y: 25.,
            width: 1040.,
            height: 760.,
            maximized: false,
            display_uuid: None,
        };
        assert!(p.usable(&[screen]));
        p.y = -1000.;
        assert!(!p.usable(&[screen]));
        p.y = 0.;
        p.width = f32::NAN;
        assert!(!p.usable(&[screen]));
    }
    #[test]
    fn appearance_roundtrips_and_invalid_json_falls_back_to_system() {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "shell-appearance.json", &Preference::Dark).unwrap();
        assert_eq!(preference(root.path()), Preference::Dark);
        fs::write(root.path().join("shell-appearance.json"), b"unknown").unwrap();
        assert_eq!(preference(root.path()), Preference::System);
    }

    fn placement(x: f32, y: f32) -> Placement {
        Placement {
            x,
            y,
            width: DEFAULT_CLIENT_WIDTH,
            height: DEFAULT_LAYOUT_HEIGHT,
            maximized: false,
            display_uuid: None,
        }
    }

    #[test]
    fn saved_placement_clamps_to_each_work_area_edge() {
        let work = area(0., 0., 1920., 1040.);

        // A saved origin at the top-left is pushed in by the reserved
        // half-frame so the caption cannot hang outside the work area.
        let b = fixed_bounds(work, Some(&placement(0., 0.)));
        assert_eq!(b.origin, point(px(8.), px(20.)));
        assert_eq!(b.size, size(px(1368.), px(808.)));

        // A saved origin near the bottom-right is pulled back so the client
        // plus its frame still fits inside the work area.
        let b = fixed_bounds(work, Some(&placement(1900., 1030.)));
        assert_eq!(b.origin, point(px(544.), px(212.)));
        assert_eq!(b.size, size(px(1368.), px(808.)));
        assert!(f32::from(b.origin.x) + f32::from(b.size.width) <= 1920.);
        assert!(f32::from(b.origin.y) + f32::from(b.size.height) <= 1040.);

        // An origin outside every display is not clamped into the nearest
        // corner; the centered default placement is used instead.
        assert_eq!(
            fixed_bounds(work, Some(&placement(2000., 2000.))),
            default_window(work)
        );
    }

    #[test]
    fn saved_placement_clamps_inside_a_negative_origin_work_area() {
        let work = area(-1920., 0., 1920., 1040.);
        // -100 is inside the work area but leaves too little room for the
        // client on the right, so it is pulled back to the negative bound.
        let b = fixed_bounds(work, Some(&placement(-100., 100.)));

        // The right edge of a monitor left of the primary is at x = 0, so the
        // clamp lands at 0 - width - half-frame rather than a positive value.
        assert_eq!(b.origin, point(px(-1376.), px(100.)));
        assert_eq!(b.size, size(px(1368.), px(808.)));
        assert!(f32::from(b.origin.x) >= -1920.);
        assert!(f32::from(b.origin.x) + f32::from(b.size.width) <= 0.);
    }

    #[test]
    fn a_work_area_shorter_than_the_frame_keeps_a_positive_client() {
        let bounds = default_window(area(0., 0., 100., 30.));
        assert_eq!(bounds.size, size(px(84.), px(1.)));
        assert_eq!(bounds.origin, point(px(8.), px(14.5)));

        // Even at absurd extents the client never becomes zero or negative.
        let tiny = default_window(area(0., 0., 10., 10.));
        assert_eq!(tiny.size, size(px(1.), px(1.)));
        assert_eq!(tiny.origin, point(px(4.5), px(4.5)));
        assert!(f32::from(tiny.size.width) > 0.);
        assert!(f32::from(tiny.size.height) > 0.);
    }

    #[test]
    fn reserved_frame_keeps_the_client_inside_the_work_area() {
        for [x, y, width, height] in [
            [0., 0., 1920., 1040.],
            [100., 50., 800., 560.],
            [0., 0., 320., 400.],
            [-1920., 0., 1920., 1040.],
        ] {
            let work = area(x, y, width, height);
            let bounds = default_window(work);
            let left = f32::from(bounds.origin.x);
            let top = f32::from(bounds.origin.y);
            let client_width = f32::from(bounds.size.width);
            let client_height = f32::from(bounds.size.height);

            // The client plus the reserved native frame never exceeds the
            // measured work area, and the client stays centered in it.
            assert!(client_width + NATIVE_FRAME_WIDTH <= width);
            assert!(client_height + NATIVE_FRAME_HEIGHT <= height);
            assert_eq!(left, x + (width - client_width) / 2.0);
            assert_eq!(top, y + (height - client_height) / 2.0);
            assert!(left >= x && left + client_width <= x + width);
            assert!(top >= y && top + client_height <= y + height);
        }
    }

    #[test]
    fn every_supported_dpi_scale_recovers_the_same_logical_work_area() {
        for (scale, physical_width, physical_height) in [
            (1.0, 1920, 1040),
            (1.25, 2400, 1300),
            (1.5, 2880, 1560),
            (1.75, 3360, 1820),
            (2.0, 3840, 2080),
        ] {
            assert_eq!(
                logical_work_area(0, 0, physical_width, physical_height, scale),
                Some(area(0., 0., 1920., 1040.)),
                "scale {scale}"
            );
        }
    }

    #[test]
    fn a_negative_physical_origin_scales_as_one_rectangle() {
        let work = logical_work_area(-3500, -175, 0, 1645, 1.75).unwrap();
        assert_eq!(work, area(-2000., -100., 2000., 1040.));
    }

    #[test]
    fn work_area_conversion_rejects_bad_scales_and_rectangles() {
        assert_eq!(logical_work_area(0, 0, 1920, 1080, f32::NAN), None);
        assert_eq!(logical_work_area(0, 0, 1920, 1080, f32::INFINITY), None);
        assert_eq!(logical_work_area(0, 0, 1920, 1080, 0.), None);
        assert_eq!(logical_work_area(0, 0, 1920, 1080, -1.), None);
        assert_eq!(logical_work_area(0, 0, 0, 1080, 1.), None);
        assert_eq!(logical_work_area(0, 100, 1920, 100, 1.), None);
    }

    #[test]
    fn extreme_monitor_edges_do_not_overflow_the_logical_size() {
        // `right - left` is widened to i64 before f32 conversion, so the full
        // i32 span still yields a finite, positive logical rectangle.
        let work = logical_work_area(i32::MIN, i32::MIN, i32::MAX, i32::MAX, 1.).unwrap();
        let width = f32::from(work.size.width);
        let height = f32::from(work.size.height);
        assert!(width.is_finite() && width > 0.);
        assert!(height.is_finite() && height > 0.);
        assert!(f32::from(work.origin.x).is_finite());
        assert!(f32::from(work.origin.y).is_finite());
    }

    #[test]
    fn windows_keeps_the_monitor_origin_for_top_and_left_taskbars() {
        // Windows applies a top or left taskbar offset to WINDOWPLACEMENT
        // itself, so the stored origin must stay at the monitor origin.
        assert_eq!(
            windows_placement_area((0, 0), [0, 40, 1920, 1080], 1.),
            Some(area(0., 0., 1920., 1040.))
        );
        assert_eq!(
            windows_placement_area((0, 0), [50, 0, 1920, 1080], 1.),
            Some(area(0., 0., 1870., 1080.))
        );
        assert_eq!(
            windows_placement_area((1920, 0), [1920, 0, 3840, 1440], 1.5),
            Some(area(1280., 0., 1280., 960.))
        );
        assert_eq!(windows_placement_area((0, 0), [0, 0, 1920, 1080], 0.), None);
    }
}
