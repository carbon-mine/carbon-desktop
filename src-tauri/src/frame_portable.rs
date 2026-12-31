// SPDX-License-Identifier: MPL-2.0
//! Portable Unix (Linux and macOS) window placement persistence matching the
//! frozen GPUI placement contract using Tauri's non-Windows window APIs.
//!
//! Callers wire this module under `#[cfg(unix)]` and invoke [`remember`] once
//! for the main window with `root.join("window-placement.json")`.

use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "linux", test))]
use std::ffi::OsStr;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{Monitor, PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};

/// Frozen GPUI default client/layout extents and reserved native frame space
/// (`crates/gpui-launcher/src/shell.rs`) paired with `tauri.conf.json` min bounds.
const DEFAULT_CLIENT_WIDTH: f64 = 1368.0;
const DEFAULT_LAYOUT_HEIGHT: f64 = 808.0;
const NATIVE_FRAME_WIDTH: f64 = 16.0;
const NATIVE_FRAME_HEIGHT: f64 = 40.0;
const MIN_WINDOW_WIDTH: f64 = 380.0;
const MIN_WINDOW_HEIGHT: f64 = 420.0;
const MAX_WINDOW_EXTENT: f64 = 32_768.0;
const MIN_VISIBLE_X: f64 = 96.0;
const TOP_SLACK: f64 = 4.0;
const MIN_VISIBLE_TOP_BAND: f64 = 48.0;
const MAX_FRAME_INSET: f64 = 200.0;
const MIN_SCALE_FACTOR: f64 = 0.25;
const MAX_SCALE_FACTOR: f64 = 16.0;
const MAX_PLACEMENT_BYTES: u64 = 1024;
const PRIVATE_FILE_MODE: u32 = 0o600;

/// Stored window placement in physical pixels.
///
/// `x` and `y` are optional outer-window desktop coordinates so Wayland
/// sessions (where global positions are compositor-owned) can persist size and
/// maximize state without inventing or corrupting screen positions.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Placement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    y: Option<i32>,
    width: u32,
    height: u32,
    maximized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scale: Option<f64>,
}

impl Placement {
    fn valid(&self) -> bool {
        if self.x.is_some() != self.y.is_some() {
            return false;
        }
        if let Some(scale) = self.scale {
            if !is_valid_scale(scale) {
                return false;
            }
        }
        if self.width == 0
            || self.height == 0
            || f64::from(self.width) > MAX_WINDOW_EXTENT
            || f64::from(self.height) > MAX_WINDOW_EXTENT
        {
            return false;
        }
        let scale = normalize_scale(self.scale.unwrap_or(1.0));
        let logical_width = f64::from(self.width) / scale;
        let logical_height = f64::from(self.height) / scale;
        (1.0..=MAX_WINDOW_EXTENT).contains(&logical_width)
            && (1.0..=MAX_WINDOW_EXTENT).contains(&logical_height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Rect {
    fn from_origin_size(x: i32, y: i32, width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let left = i64::from(x);
        let top = i64::from(y);
        Some(Self {
            left,
            top,
            right: left + i64::from(width),
            bottom: top + i64::from(height),
        })
    }

    fn width(self) -> i64 {
        self.right - self.left
    }

    fn height(self) -> i64 {
        self.bottom - self.top
    }

    fn contains_point(self, x: i64, y: i64) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    fn intersect(self, other: Self) -> Option<Self> {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right.min(other.right);
        let bottom = self.bottom.min(other.bottom);
        (right > left && bottom > top).then_some(Self {
            left,
            top,
            right,
            bottom,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MonitorArea {
    bounds: Rect,
    work_area: Rect,
    scale_factor: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RestorePlan {
    position: Option<(i32, i32)>,
    size: Option<(u32, u32)>,
    maximize: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PlacementTracker {
    last_normal: Option<Placement>,
    awaiting_maximize: Option<std::time::Instant>,
    maximized: bool,
}

impl PlacementTracker {
    fn seed(saved: Option<Placement>) -> Self {
        match saved.filter(Placement::valid) {
            Some(placement) => Self {
                last_normal: Some(placement),
                awaiting_maximize: None,
                maximized: placement.maximized,
            },
            None => Self::default(),
        }
    }

    fn record_normal(
        &mut self,
        position: Option<(i32, i32)>,
        size: (u32, u32),
        scale: f64,
        frame_inset: (u32, u32),
        monitors: &[MonitorArea],
        wayland: bool,
    ) {
        // A compositor may dispatch the initial move and resize before it
        // acknowledges maximize. Bound the wait if it ignores the request.
        if self
            .awaiting_maximize
            .is_some_and(|until| std::time::Instant::now() < until)
        {
            return;
        }
        self.awaiting_maximize = None;
        let normalized_scale = normalize_scale(scale);
        let (x, y) = if wayland {
            // Keep any previously recorded X11/macOS origin untouched instead of
            // overwriting it with compositor-fabricated coordinates on Wayland.
            (
                self.last_normal.and_then(|p| p.x),
                self.last_normal.and_then(|p| p.y),
            )
        } else {
            let Some((px, py)) = position else {
                return;
            };
            if !monitors.is_empty() {
                let outer_w = size.0.saturating_add(frame_inset.0);
                let outer_h = size.1.saturating_add(frame_inset.1);
                let Some(outer) = Rect::from_origin_size(px, py, outer_w, outer_h) else {
                    return;
                };
                if !monitors
                    .iter()
                    .any(|monitor| visibility_rank(outer, size, monitor).is_some())
                {
                    return;
                }
            }
            (Some(px), Some(py))
        };
        let candidate = Placement {
            x,
            y,
            width: size.0,
            height: size.1,
            maximized: false,
            scale: Some(normalized_scale),
        };
        if !candidate.valid() {
            return;
        }
        if wayland && !meets_standalone_min_size(size, normalized_scale) {
            return;
        }
        self.last_normal = Some(candidate);
        self.maximized = false;
    }

    fn record_maximized(&mut self, maximized: bool) {
        self.awaiting_maximize = None;
        self.maximized = maximized;
    }

    fn snapshot_for_close(&self) -> Option<Placement> {
        let mut normal = self.last_normal?;
        normal.maximized = self.maximized;
        normal.valid().then_some(normal)
    }
}

fn is_valid_scale(scale: f64) -> bool {
    scale.is_finite() && (MIN_SCALE_FACTOR..=MAX_SCALE_FACTOR).contains(&scale)
}

fn normalize_scale(scale: f64) -> f64 {
    if is_valid_scale(scale) {
        scale
    } else {
        1.0
    }
}

fn scaled_i64(logical: f64, scale: f64, min: i64) -> i64 {
    (logical * scale).round().max(min as f64) as i64
}

fn default_frame_inset(scale: f64) -> (i64, i64) {
    (
        scaled_i64(NATIVE_FRAME_WIDTH, scale, 0),
        scaled_i64(NATIVE_FRAME_HEIGHT, scale, 0),
    )
}

fn sanitized_frame_inset(raw: Option<(u32, u32)>, scale: f64) -> (i64, i64) {
    match raw {
        Some((w, h)) => {
            let max_inset = scaled_i64(MAX_FRAME_INSET, scale, 0);
            (i64::from(w).min(max_inset), i64::from(h).min(max_inset))
        }
        None => default_frame_inset(scale),
    }
}

fn meets_standalone_min_size(size: (u32, u32), scale: f64) -> bool {
    let min_w = scaled_i64(MIN_WINDOW_WIDTH, scale, 1);
    let min_h = scaled_i64(MIN_WINDOW_HEIGHT, scale, 1);
    i64::from(size.0) >= min_w && i64::from(size.1) >= min_h
}

fn fitted_min_client_size(monitor: &MonitorArea, frame_inset: (i64, i64)) -> (i64, i64) {
    let s = normalize_scale(monitor.scale_factor);
    let default_w = scaled_i64(DEFAULT_CLIENT_WIDTH, s, 1);
    let default_h = scaled_i64(DEFAULT_LAYOUT_HEIGHT, s, 1);
    let avail_w = (monitor.bounds.width() - frame_inset.0).max(1);
    let avail_h = (monitor.bounds.height() - frame_inset.1).max(1);
    let fit_w = default_w.min(avail_w);
    let fit_h = default_h.min(avail_h);
    (
        fit_w.min(scaled_i64(MIN_WINDOW_WIDTH, s, 1)),
        fit_h.min(scaled_i64(MIN_WINDOW_HEIGHT, s, 1)),
    )
}

fn is_visible_on_rect(outer: Rect, client: (u32, u32), area: Rect, monitor: &MonitorArea) -> bool {
    let s = normalize_scale(monitor.scale_factor);
    let frame_w = (outer.width() - i64::from(client.0)).max(0);
    let frame_h = (outer.height() - i64::from(client.1)).max(0);
    let (min_w, min_h) = fitted_min_client_size(monitor, (frame_w, frame_h));
    if i64::from(client.0) < min_w || i64::from(client.1) < min_h {
        return false;
    }
    let overlap_left = outer.left.max(area.left);
    let overlap_right = outer.right.min(area.right);
    let min_visible_x = outer.width().min(scaled_i64(MIN_VISIBLE_X, s, 1));
    let top_slack = scaled_i64(TOP_SLACK, s, 0);
    let min_visible_top = outer.height().min(scaled_i64(MIN_VISIBLE_TOP_BAND, s, 1));
    overlap_right - overlap_left >= min_visible_x
        && outer.top >= area.top - top_slack
        && outer.top + min_visible_top <= area.bottom
}

fn visibility_rank(outer: Rect, client: (u32, u32), monitor: &MonitorArea) -> Option<(bool, i64)> {
    if !is_visible_on_rect(outer, client, monitor.bounds, monitor)
        && !is_visible_on_rect(outer, client, monitor.work_area, monitor)
    {
        return None;
    }
    let contains_origin = monitor.bounds.contains_point(outer.left, outer.top);
    let overlap = outer
        .intersect(monitor.work_area)
        .or_else(|| outer.intersect(monitor.bounds))
        .map_or(0_i64, |r| r.width().saturating_mul(r.height()));
    Some((contains_origin, overlap))
}

fn rescale_dimension(value: u32, saved_scale: f64, target_scale: f64) -> i64 {
    if (saved_scale - target_scale).abs() <= 0.01 {
        return i64::from(value);
    }
    let logical = f64::from(value) / saved_scale;
    (logical * target_scale).round().max(1.0) as i64
}

fn clamp_size_standalone(
    width: u32,
    height: u32,
    saved_scale: f64,
    target_scale: f64,
) -> Option<(u32, u32)> {
    let min_w = scaled_i64(MIN_WINDOW_WIDTH, target_scale, 1);
    let min_h = scaled_i64(MIN_WINDOW_HEIGHT, target_scale, 1);
    let max_w = scaled_i64(MAX_WINDOW_EXTENT, target_scale, min_w).min(MAX_WINDOW_EXTENT as i64);
    let max_h = scaled_i64(MAX_WINDOW_EXTENT, target_scale, min_h).min(MAX_WINDOW_EXTENT as i64);
    let w = rescale_dimension(width, saved_scale, target_scale).clamp(min_w, max_w);
    let h = rescale_dimension(height, saved_scale, target_scale).clamp(min_h, max_h);
    Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
}

fn plan_restore(
    saved: &Placement,
    monitors: &[MonitorArea],
    wayland: bool,
    current_scale: f64,
    raw_frame_inset: Option<(u32, u32)>,
) -> RestorePlan {
    if !saved.valid() {
        return RestorePlan {
            position: None,
            size: None,
            maximize: false,
        };
    }

    let target_scale = normalize_scale(current_scale);
    let saved_scale = normalize_scale(saved.scale.unwrap_or(target_scale));

    if wayland || monitors.is_empty() {
        return RestorePlan {
            position: None,
            size: clamp_size_standalone(saved.width, saved.height, saved_scale, target_scale),
            maximize: saved.maximized,
        };
    }

    let matched = if let (Some(px), Some(py)) = (saved.x, saved.y) {
        // Compare each monitor's minimum against client pixels at its current scale.
        monitors
            .iter()
            .enumerate()
            .filter_map(|(index, monitor)| {
                let scale = normalize_scale(monitor.scale_factor);
                let from = normalize_scale(saved.scale.unwrap_or(scale));
                let width = u32::try_from(rescale_dimension(saved.width, from, scale)).ok()?;
                let height = u32::try_from(rescale_dimension(saved.height, from, scale)).ok()?;
                let (fw, fh) = sanitized_frame_inset(raw_frame_inset, scale);
                let outer = Rect::from_origin_size(
                    px,
                    py,
                    width.checked_add(u32::try_from(fw).ok()?)?,
                    height.checked_add(u32::try_from(fh).ok()?)?,
                )?;
                visibility_rank(outer, (width, height), monitor).map(|rank| (index, rank))
            })
            .max_by_key(|(_, rank)| *rank)
            .map(|(index, _)| index)
    } else {
        None
    };

    let Some(monitor_index) = matched else {
        let fallback_scale = monitors
            .first()
            .map_or(target_scale, |m| normalize_scale(m.scale_factor));
        let fallback_size = monitors
            .first()
            .and_then(|monitor| {
                let inset = sanitized_frame_inset(raw_frame_inset, fallback_scale);
                let max_w = (monitor.work_area.width() - inset.0).max(1);
                let max_h = (monitor.work_area.height() - inset.1).max(1);
                let (min_w, min_h) = fitted_min_client_size(monitor, inset);
                let max_w = max_w.max(min_w).min(MAX_WINDOW_EXTENT as i64);
                let max_h = max_h.max(min_h).min(MAX_WINDOW_EXTENT as i64);
                let w =
                    rescale_dimension(saved.width, saved_scale, fallback_scale).clamp(min_w, max_w);
                let h = rescale_dimension(saved.height, saved_scale, fallback_scale)
                    .clamp(min_h, max_h);
                Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
            })
            .or_else(|| {
                clamp_size_standalone(saved.width, saved.height, saved_scale, target_scale)
            });
        return RestorePlan {
            position: None,
            size: fallback_size,
            maximize: saved.maximized,
        };
    };

    let monitor = &monitors[monitor_index];
    let mon_scale = normalize_scale(monitor.scale_factor);
    let effective_saved_scale = normalize_scale(saved.scale.unwrap_or(mon_scale));
    let frame_inset = sanitized_frame_inset(raw_frame_inset, mon_scale);
    let (min_w, min_h) = fitted_min_client_size(monitor, frame_inset);
    let max_w = (monitor.work_area.width() - frame_inset.0)
        .max(min_w)
        .min(MAX_WINDOW_EXTENT as i64);
    let max_h = (monitor.work_area.height() - frame_inset.1)
        .max(min_h)
        .min(MAX_WINDOW_EXTENT as i64);
    let client_w =
        rescale_dimension(saved.width, effective_saved_scale, mon_scale).clamp(min_w, max_w);
    let client_h =
        rescale_dimension(saved.height, effective_saved_scale, mon_scale).clamp(min_h, max_h);
    let outer_w = client_w + frame_inset.0;
    let outer_h = client_h + frame_inset.1;

    let min_x = monitor.work_area.left;
    let max_x = (monitor.work_area.right - outer_w).max(min_x);
    let min_y = monitor.work_area.top;
    let max_y = (monitor.work_area.bottom - outer_h).max(min_y);

    let x = i64::from(saved.x.unwrap_or(0)).clamp(min_x, max_x);
    let y = i64::from(saved.y.unwrap_or(0)).clamp(min_y, max_y);

    RestorePlan {
        position: match (i32::try_from(x), i32::try_from(y)) {
            (Ok(x), Ok(y)) => Some((x, y)),
            _ => None,
        },
        size: match (u32::try_from(client_w), u32::try_from(client_h)) {
            (Ok(w), Ok(h)) => Some((w, h)),
            _ => None,
        },
        maximize: saved.maximized,
    }
}

#[cfg(any(target_os = "linux", test))]
fn is_wayland_env(wayland_display: Option<&OsStr>, session_type: Option<&OsStr>) -> bool {
    wayland_display.is_some_and(|value| !value.is_empty())
        || session_type
            .and_then(OsStr::to_str)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("wayland"))
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    let wayland_display = std::env::var_os("WAYLAND_DISPLAY");
    let session_type = std::env::var_os("XDG_SESSION_TYPE");
    is_wayland_env(wayland_display.as_deref(), session_type.as_deref())
}

#[cfg(not(target_os = "linux"))]
fn is_wayland_session() -> bool {
    false
}

fn check_parent(path: &Path) -> io::Result<&Path> {
    if path.as_os_str().as_bytes().ends_with(b"/") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let file_name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let name_bytes = file_name.as_bytes();
    if name_bytes.is_empty()
        || name_bytes == b"."
        || name_bytes == b".."
        || name_bytes.contains(&b'/')
        || name_bytes.contains(&0)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if crate::first_run::safe_directory(parent) != Ok(true) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(parent)
}

fn open_verified_dir(parent: &Path) -> io::Result<fs::File> {
    let dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(parent)?;
    let meta = dir.metadata()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(dir)
}

fn check_optional_regular_file(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() || meta.nlink() != 1 {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn load(path: &Path) -> Option<Placement> {
    let parent = check_parent(path).ok()?;
    let _dir = open_verified_dir(parent).ok()?;
    let link_meta = fs::symlink_metadata(path).ok()?;
    if link_meta.file_type().is_symlink() || !link_meta.is_file() || link_meta.nlink() != 1 {
        return None;
    }
    let source = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let open_meta = source.metadata().ok()?;
    if open_meta.file_type().is_symlink()
        || !open_meta.is_file()
        || open_meta.dev() != link_meta.dev()
        || open_meta.ino() != link_meta.ino()
        || open_meta.nlink() != 1
        || open_meta.len() > MAX_PLACEMENT_BYTES
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(open_meta.len() as usize);
    source
        .take(MAX_PLACEMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_PLACEMENT_BYTES {
        return None;
    }
    let placement: Placement = serde_json::from_slice(&bytes).ok()?;
    placement.valid().then_some(placement)
}

fn save(path: &Path, placement: &Placement) -> io::Result<()> {
    if !placement.valid() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let parent = check_parent(path)?;
    let dir = open_verified_dir(parent)?;
    let dir_meta = dir.metadata()?;
    check_optional_regular_file(path)?;

    let bytes = serde_json::to_vec(placement).map_err(|_| io::ErrorKind::InvalidData)?;
    if bytes.len() as u64 > MAX_PLACEMENT_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }

    let mut staged = tempfile::Builder::new()
        .prefix(".window-placement.")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    staged
        .as_file()
        .set_permissions(fs::Permissions::from_mode(PRIVATE_FILE_MODE))?;
    staged.write_all(&bytes)?;
    staged.flush()?;
    staged.as_file().sync_all()?;

    // Re-verify parent identity and destination entry immediately before the
    // atomic replace to narrow the swap window without recreating missing roots.
    check_parent(path)?;
    let parent_meta_after = fs::symlink_metadata(parent)?;
    if parent_meta_after.file_type().is_symlink()
        || !parent_meta_after.is_dir()
        || parent_meta_after.dev() != dir_meta.dev()
        || parent_meta_after.ino() != dir_meta.ino()
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    check_optional_regular_file(path)?;
    staged.persist(path).map_err(|err| err.error)?;
    dir.sync_all()?;
    Ok(())
}

fn monitor_area(monitor: &Monitor) -> Option<MonitorArea> {
    let pos = monitor.position();
    let size = monitor.size();
    let bounds = Rect::from_origin_size(pos.x, pos.y, size.width, size.height)?;
    let work = monitor.work_area();
    let work_area = Rect::from_origin_size(
        work.position.x,
        work.position.y,
        work.size.width,
        work.size.height,
    )
    .and_then(|area| area.intersect(bounds))
    .unwrap_or(bounds);
    Some(MonitorArea {
        bounds,
        work_area,
        scale_factor: normalize_scale(monitor.scale_factor()),
    })
}

fn read_monitors(window: &WebviewWindow, wayland: bool) -> Vec<MonitorArea> {
    if wayland {
        return Vec::new();
    }
    window
        .available_monitors()
        .map(|list| list.iter().filter_map(monitor_area).collect())
        .unwrap_or_default()
}

fn read_frame_inset(window: &WebviewWindow) -> Option<(u32, u32)> {
    let outer = window.outer_size().ok()?;
    let inner = window.inner_size().ok()?;
    if outer.width >= inner.width && outer.height >= inner.height {
        Some((outer.width - inner.width, outer.height - inner.height))
    } else {
        None
    }
}

fn capture_normal(window: &WebviewWindow, tracker: &mut PlacementTracker, wayland: bool) {
    let is_maximized = window.is_maximized().unwrap_or(false);
    let is_minimized = window.is_minimized().unwrap_or(false);
    let is_fullscreen = window.is_fullscreen().unwrap_or(false);
    if is_minimized || is_fullscreen {
        return;
    }
    if is_maximized {
        tracker.record_maximized(true);
        return;
    }
    let Ok(inner) = window.inner_size() else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let position = if wayland {
        None
    } else {
        window.outer_position().ok().map(|p| (p.x, p.y))
    };
    let inset = read_frame_inset(window).unwrap_or_else(|| {
        let (fw, fh) = default_frame_inset(normalize_scale(scale));
        (
            u32::try_from(fw).unwrap_or(0),
            u32::try_from(fh).unwrap_or(0),
        )
    });
    let monitors = read_monitors(window, wayland);
    tracker.record_normal(
        position,
        (inner.width, inner.height),
        scale,
        inset,
        &monitors,
        wayland,
    );
}

pub fn remember(window: &WebviewWindow, path: PathBuf) {
    if window.label() != "main" {
        return;
    }
    let wayland = is_wayland_session();
    let saved = load(&path);
    let mut initial_tracker = PlacementTracker::seed(saved);
    if let Some(saved) = saved {
        let monitors = read_monitors(window, wayland);
        let current_scale = window.scale_factor().unwrap_or(1.0);
        let raw_inset = read_frame_inset(window);
        let plan = plan_restore(&saved, &monitors, wayland, current_scale, raw_inset);
        if let Some((x, y)) = plan.position {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
        if let Some((w, h)) = plan.size {
            let _ = window.set_size(PhysicalSize::new(w, h));
        }
        if plan.maximize && window.maximize().is_ok() {
            initial_tracker.awaiting_maximize =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
        }
    }

    if saved.is_none() {
        capture_normal(window, &mut initial_tracker, wayland);
    }
    let tracker = Mutex::new(initial_tracker);
    let frame = window.clone();

    window.on_window_event(move |event| match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            let mut state = tracker.lock().unwrap_or_else(|e| e.into_inner());
            capture_normal(&frame, &mut state, wayland);
        }
        WindowEvent::CloseRequested { .. } => {
            let mut state = tracker.lock().unwrap_or_else(|e| e.into_inner());
            capture_normal(&frame, &mut state, wayland);
            if let Some(value) = state.snapshot_for_close() {
                // A damaged or unwritable optional preference never prevents closing.
                let _ = save(&path, &value);
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        work_inset_top: u32,
        scale: f64,
    ) -> MonitorArea {
        let bounds = Rect::from_origin_size(x, y, width, height).unwrap();
        let work_area =
            Rect::from_origin_size(x, y + work_inset_top as i32, width, height - work_inset_top)
                .unwrap();
        MonitorArea {
            bounds,
            work_area,
            scale_factor: scale,
        }
    }

    fn temp_root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn canonical_dir(root: &tempfile::TempDir) -> PathBuf {
        root.path().canonicalize().unwrap()
    }

    #[test]
    fn placement_validates_bounds_scale_and_paired_origin() {
        let valid = Placement {
            x: Some(-1200),
            y: Some(30),
            width: 1040,
            height: 760,
            maximized: true,
            scale: Some(1.5),
        };
        assert!(valid.valid());
        assert!(Placement {
            x: None,
            y: None,
            ..valid
        }
        .valid());
        assert!(!Placement {
            x: Some(10),
            ..Placement { y: None, ..valid }
        }
        .valid());
        assert!(!Placement { width: 0, ..valid }.valid());
        assert!(!Placement {
            height: 40_000,
            ..valid
        }
        .valid());
        assert!(!Placement {
            scale: Some(0.0),
            ..valid
        }
        .valid());
        assert!(!Placement {
            scale: Some(f64::NAN),
            ..valid
        }
        .valid());
        assert!(!Placement {
            scale: Some(100.0),
            ..valid
        }
        .valid());
    }

    #[test]
    fn placement_json_roundtrips_and_omits_missing_wayland_origin() {
        let wayland = Placement {
            x: None,
            y: None,
            width: 1040,
            height: 760,
            maximized: true,
            scale: Some(1.25),
        };
        let encoded = serde_json::to_vec(&wayland).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert!(json.get("x").is_none());
        assert!(json.get("y").is_none());
        assert_eq!(
            serde_json::from_slice::<Placement>(&encoded).unwrap(),
            wayland
        );
    }

    #[test]
    fn wayland_detection_handles_env_variants() {
        assert!(is_wayland_env(Some(OsStr::new("wayland-0")), None));
        assert!(!is_wayland_env(Some(OsStr::new("")), None));
        assert!(is_wayland_env(None, Some(OsStr::new("wayland"))));
        assert!(is_wayland_env(None, Some(OsStr::new("Wayland"))));
        assert!(!is_wayland_env(None, Some(OsStr::new("x11"))));
        assert!(!is_wayland_env(None, None));
    }

    #[test]
    fn restore_on_wayland_never_sets_position_and_preserves_maximize_and_min_size() {
        let monitors = [monitor(0, 0, 1920, 1080, 28, 1.0)];
        let saved = Placement {
            x: Some(120),
            y: Some(80),
            width: 200,
            height: 200,
            maximized: true,
            scale: Some(1.0),
        };
        let plan = plan_restore(&saved, &monitors, true, 1.0, Some((16, 40)));
        assert_eq!(plan.position, None);
        assert_eq!(plan.size, Some((380, 420)));
        assert!(plan.maximize);
    }

    #[test]
    fn restore_keeps_secondary_monitor_after_scale_increase() {
        let monitors = [
            monitor(0, 0, 3840, 2160, 28, 1.0),
            monitor(3840, 0, 3840, 2160, 28, 2.0),
        ];
        let saved = Placement {
            x: Some(4000),
            y: Some(100),
            width: 1040,
            height: 760,
            maximized: false,
            scale: Some(1.0),
        };
        let plan = plan_restore(&saved, &monitors, false, 1.0, Some((16, 40)));
        assert_eq!(plan.position, Some((4000, 100)));
        assert_eq!(plan.size, Some((2080, 1520)));
    }

    #[test]
    fn restore_keeps_negative_monitor_clamps_to_work_area_and_drops_disconnected_origin() {
        let monitors = [
            monitor(-1920, 0, 1920, 1080, 28, 1.0),
            monitor(0, 0, 1920, 1080, 28, 1.0),
        ];
        let on_left = Placement {
            x: Some(-100),
            y: Some(0),
            width: 1040,
            height: 760,
            maximized: false,
            scale: Some(1.0),
        };
        let plan = plan_restore(&on_left, &monitors, false, 1.0, Some((16, 40)));
        assert_eq!(plan.size, Some((1040, 760)));
        assert_eq!(plan.position, Some((-1056, 28)));
        assert!(!plan.maximize);

        let disconnected = Placement {
            x: Some(3200),
            y: Some(100),
            width: 1040,
            height: 760,
            maximized: true,
            scale: Some(1.0),
        };
        let fallback = plan_restore(&disconnected, &monitors, false, 1.0, Some((16, 40)));
        assert_eq!(fallback.position, None);
        assert_eq!(fallback.size, Some((1040, 760)));
        assert!(fallback.maximize);
    }

    #[test]
    fn restore_supports_small_monitor_and_rescales_across_dpi() {
        let small = [monitor(0, 0, 320, 400, 0, 1.0)];
        let fitted = Placement {
            x: Some(8),
            y: Some(20),
            width: 304,
            height: 360,
            maximized: false,
            scale: Some(1.0),
        };
        let small_plan = plan_restore(&fitted, &small, false, 1.0, Some((16, 40)));
        // Client plus the 16 x 40 native frame fills this entire monitor.
        assert_eq!(small_plan.position, Some((0, 0)));
        assert_eq!(small_plan.size, Some((304, 360)));

        let desktop = [monitor(0, 0, 1920, 1080, 28, 1.0)];
        let retina = Placement {
            x: Some(100),
            y: Some(100),
            width: 2080,
            height: 1520,
            maximized: true,
            scale: Some(2.0),
        };
        let rescaled = plan_restore(&retina, &desktop, false, 1.0, Some((16, 40)));
        assert_eq!(rescaled.size, Some((1040, 760)));
        assert!(rescaled.maximize);
    }

    #[test]
    fn pre_maximize_geometry_cannot_replace_the_saved_normal_frame() {
        let saved = Placement {
            x: Some(50),
            y: Some(60),
            width: 1040,
            height: 760,
            maximized: true,
            scale: Some(1.0),
        };
        let mut tracker = PlacementTracker::seed(Some(saved));
        tracker.awaiting_maximize =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
        tracker.record_normal(None, (900, 600), 1.0, (0, 0), &[], true);
        assert_eq!(tracker.snapshot_for_close(), Some(saved));
        tracker.record_maximized(true);
        tracker.record_normal(None, (900, 600), 1.0, (0, 0), &[], true);
        let restored = tracker.snapshot_for_close().unwrap();
        assert!(!restored.maximized);
        assert_eq!(restored.width, 900);
    }

    #[test]
    fn tracker_preserves_normal_geometry_across_maximize_and_wayland() {
        let monitors = [monitor(0, 0, 1920, 1080, 28, 1.0)];
        let mut tracker = PlacementTracker::default();
        tracker.record_normal(
            Some((140, 90)),
            (1040, 760),
            1.0,
            (16, 40),
            &monitors,
            false,
        );
        tracker.record_maximized(true);
        assert_eq!(
            tracker.snapshot_for_close(),
            Some(Placement {
                x: Some(140),
                y: Some(90),
                width: 1040,
                height: 760,
                maximized: true,
                scale: Some(1.0),
            })
        );

        // Wayland size updates must retain prior X11/macOS origin rather than clearing it.
        tracker.record_normal(None, (1100, 800), 1.0, (16, 40), &[], true);
        assert_eq!(
            tracker.snapshot_for_close(),
            Some(Placement {
                x: Some(140),
                y: Some(90),
                width: 1100,
                height: 800,
                maximized: false,
                scale: Some(1.0),
            })
        );
    }

    #[test]
    fn preferences_reject_missing_parent_and_write_private_regular_file() {
        let root = temp_root();
        let dir = canonical_dir(&root);
        let missing = dir.join("missing/window-placement.json");
        assert!(save(
            &missing,
            &Placement {
                x: Some(10),
                y: Some(20),
                width: 1040,
                height: 760,
                maximized: false,
                scale: Some(1.0),
            }
        )
        .is_err());
        assert!(load(&missing).is_none());
        assert!(!missing.parent().unwrap().exists());

        let path = dir.join("window-placement.json");
        let saved = Placement {
            x: Some(-1200),
            y: Some(40),
            width: 1040,
            height: 760,
            maximized: true,
            scale: Some(1.5),
        };
        save(&path, &saved).unwrap();
        assert_eq!(
            fs::symlink_metadata(&path).unwrap().mode() & 0o777,
            PRIVATE_FILE_MODE
        );
        assert_eq!(load(&path), Some(saved));

        fs::write(&path, vec![b' '; 1100]).unwrap();
        assert!(load(&path).is_none());
    }

    #[test]
    fn preferences_refuse_symlink_parent_symlink_target_hardlink_and_directory() {
        let root = temp_root();
        let dir = canonical_dir(&root);
        let real_parent = dir.join("real");
        fs::create_dir(&real_parent).unwrap();
        let linked_parent = dir.join("linked");
        std::os::unix::fs::symlink(&real_parent, &linked_parent).unwrap();

        let sample = Placement {
            x: Some(100),
            y: Some(100),
            width: 1040,
            height: 760,
            maximized: false,
            scale: Some(1.0),
        };
        assert!(save(&linked_parent.join("window-placement.json"), &sample).is_err());
        assert!(load(&linked_parent.join("window-placement.json")).is_none());

        let victim = dir.join("victim.json");
        fs::write(&victim, b"untouched").unwrap();
        let symlink_target = real_parent.join("window-placement.json");
        std::os::unix::fs::symlink(&victim, &symlink_target).unwrap();
        assert!(load(&symlink_target).is_none());
        assert!(save(&symlink_target, &sample).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"untouched");

        fs::remove_file(&symlink_target).unwrap();
        let hardlink_peer = dir.join("peer.json");
        save(&symlink_target, &sample).unwrap();
        fs::hard_link(&symlink_target, &hardlink_peer).unwrap();
        assert!(load(&symlink_target).is_none());
        assert!(save(&symlink_target, &sample).is_err());

        fs::remove_file(&hardlink_peer).unwrap();
        fs::remove_file(&symlink_target).unwrap();
        fs::create_dir(&symlink_target).unwrap();
        assert!(load(&symlink_target).is_none());
        assert!(save(&symlink_target, &sample).is_err());
    }
}
