/* SPDX-License-Identifier: MPL-2.0 */
//! The single owner of operating-system window chrome.
//!
//! The caption carries window-system chrome only. Identity, navigation,
//! account, search and workspace actions stay in the surface header, so the
//! caption can never duplicate it. `CaptionKind::Native` is the only kind that
//! ships today and is deliberately inert: it renders no row, adds no
//! accessibility node and reserves no layout geometry.

use super::Launcher;
use super::theme::Palette;
use gpui::{AnyElement, Context, Empty, IntoElement, Window};

/// Width at or above which the caption uses the wide layout.
const WIDE_MIN_WIDTH: f32 = 1040.0;
/// Width at or above which the caption uses the medium layout.
const MEDIUM_MIN_WIDTH: f32 = 560.0;
/// Space between the drawn minimize and close buttons.
const WINDOW_BUTTON_GAP: f32 = 8.0;
/// Width of the leading menu entry point in drawn modes.
const MENU_WIDTH: f32 = 46.0;

/// Which layer draws the window chrome for this window.
#[allow(dead_code, reason = "drawn kinds arrive in CDESK-115/116/117")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CaptionKind {
    /// The OS draws the frame; the caption renders nothing.
    Native,
    /// Client-side minimize and close buttons.
    DrawnButtons { min: f32, close: f32 },
    /// Native macOS traffic lights with an inert leading inset.
    NativeTrafficLights { inset: f32 },
}

impl CaptionKind {
    /// The only kind this slice ships.
    pub(super) const SHIPPING: Self = Self::Native;

    /// Native mode draws nothing, so it must not project an accessibility group.
    #[allow(dead_code, reason = "asserted inert by the Native caption tests")]
    pub(super) fn renders_group(self) -> bool {
        !matches!(self, Self::Native)
    }

    /// Leading and trailing reserved widths.
    pub(super) fn caption_reserve(self) -> (f32, f32) {
        match self {
            Self::Native => (0.0, 0.0),
            Self::DrawnButtons { min, close } => (0.0, min + close + WINDOW_BUTTON_GAP),
            Self::NativeTrafficLights { inset } => (inset, 0.0),
        }
    }

    /// Fixed width the caption lays out before the drag region.
    fn content_width(self) -> f32 {
        match self {
            Self::Native => 0.0,
            Self::DrawnButtons { .. } => MENU_WIDTH,
            Self::NativeTrafficLights { .. } => 0.0,
        }
    }
}

/// Caption layout band, derived from the current viewport width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptionBreakpoint {
    Wide,
    Medium,
    Narrow,
}

impl CaptionBreakpoint {
    pub(super) fn for_width(width: f32) -> Self {
        if width >= WIDE_MIN_WIDTH {
            Self::Wide
        } else if width >= MEDIUM_MIN_WIDTH {
            Self::Medium
        } else {
            Self::Narrow
        }
    }

    pub(super) fn caption_height(self) -> f32 {
        match self {
            Self::Wide | Self::Medium => 40.0,
            Self::Narrow => 36.0,
        }
    }

    pub(super) fn drag_min(self) -> f32 {
        match self {
            Self::Wide => 48.0,
            Self::Medium => 32.0,
            Self::Narrow => 24.0,
        }
    }
}

/// The resolved caption plan for one width and kind.
///
/// CDESK-114 only proves that `Native` is inert; the Windows, Linux and macOS
/// slices consume the plan accessors.
#[allow(dead_code, reason = "consumed by CDESK-115/116/117")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CaptionShell {
    kind: CaptionKind,
    breakpoint: CaptionBreakpoint,
}

#[allow(dead_code, reason = "consumed by CDESK-115/116/117")]
impl CaptionShell {
    pub(super) fn new(kind: CaptionKind, width: f32) -> Self {
        Self {
            kind,
            breakpoint: CaptionBreakpoint::for_width(width),
        }
    }

    pub(super) fn kind(self) -> CaptionKind {
        self.kind
    }

    pub(super) fn breakpoint(self) -> CaptionBreakpoint {
        self.breakpoint
    }

    pub(super) fn height(self) -> f32 {
        self.breakpoint.caption_height()
    }

    pub(super) fn reserve(self) -> (f32, f32) {
        self.kind.caption_reserve()
    }

    pub(super) fn drag_min(self) -> f32 {
        self.breakpoint.drag_min()
    }

    /// Width left for dragging after both reserves and the fixed content.
    pub(super) fn drag(self, width: f32) -> f32 {
        let (leading, trailing) = self.reserve();
        width - leading - trailing - self.kind.content_width()
    }

    /// Whether this width still leaves the breakpoint's drag minimum.
    pub(super) fn fits(self, width: f32) -> bool {
        self.drag(width) >= self.drag_min()
    }
}

impl Launcher {
    /// Render the caption seam.
    ///
    /// `CaptionKind::Native` returns the zero-sized empty element: no row, no
    /// reserve and no accessibility node, so Home and Library keep the exact
    /// geometry they ship without the seam. The later slices replace the
    /// unreachable arm without changing this call site.
    pub(super) fn caption(
        &self,
        _p: Palette,
        window: &mut Window,
        _cx: &Context<Self>,
    ) -> AnyElement {
        let shell = CaptionShell::new(
            CaptionKind::SHIPPING,
            f32::from(window.viewport_size().width),
        );
        match shell.kind() {
            CaptionKind::Native => Empty.into_any_element(),
            CaptionKind::DrawnButtons { .. } | CaptionKind::NativeTrafficLights { .. } => {
                unreachable!("CDESK-114 ships only CaptionKind::Native")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWN: CaptionKind = CaptionKind::DrawnButtons {
        min: 46.0,
        close: 46.0,
    };
    const TRAFFIC: CaptionKind = CaptionKind::NativeTrafficLights { inset: 86.0 };
    const WIDTHS: [f32; 6] = [1368.0, 1040.0, 900.0, 620.0, 560.0, 400.0];

    #[test]
    fn caption_native_reserves_nothing() {
        assert_eq!(CaptionKind::Native.caption_reserve(), (0.0, 0.0));
        assert_eq!(
            CaptionShell::new(CaptionKind::Native, 1368.0).reserve(),
            (0.0, 0.0)
        );
    }

    #[test]
    fn caption_native_renders_no_group() {
        assert!(!CaptionKind::Native.renders_group());
        assert!(DRAWN.renders_group());
        assert!(TRAFFIC.renders_group());
    }

    #[test]
    fn caption_reserve_matches_kind() {
        assert_eq!(CaptionKind::Native.caption_reserve(), (0.0, 0.0));
        assert_eq!(DRAWN.caption_reserve(), (0.0, 100.0));
        assert_eq!(TRAFFIC.caption_reserve(), (86.0, 0.0));
    }

    #[test]
    fn drag_minimum_per_breakpoint() {
        assert_eq!(CaptionBreakpoint::Wide.drag_min(), 48.0);
        assert_eq!(CaptionBreakpoint::Medium.drag_min(), 32.0);
        assert_eq!(CaptionBreakpoint::Narrow.drag_min(), 24.0);
    }

    #[test]
    fn breakpoints_match_supported_widths() {
        assert_eq!(
            CaptionBreakpoint::for_width(1368.0),
            CaptionBreakpoint::Wide
        );
        assert_eq!(
            CaptionBreakpoint::for_width(1040.0),
            CaptionBreakpoint::Wide
        );
        assert_eq!(
            CaptionBreakpoint::for_width(1039.0),
            CaptionBreakpoint::Medium
        );
        assert_eq!(
            CaptionBreakpoint::for_width(900.0),
            CaptionBreakpoint::Medium
        );
        assert_eq!(
            CaptionBreakpoint::for_width(560.0),
            CaptionBreakpoint::Medium
        );
        assert_eq!(
            CaptionBreakpoint::for_width(559.0),
            CaptionBreakpoint::Narrow
        );
        assert_eq!(
            CaptionBreakpoint::for_width(400.0),
            CaptionBreakpoint::Narrow
        );
    }

    #[test]
    fn caption_heights_match_breakpoints() {
        assert_eq!(CaptionBreakpoint::Wide.caption_height(), 40.0);
        assert_eq!(CaptionBreakpoint::Medium.caption_height(), 40.0);
        assert_eq!(CaptionBreakpoint::Narrow.caption_height(), 36.0);
        assert_eq!(
            CaptionShell::new(CaptionKind::Native, 1368.0).height(),
            40.0
        );
        assert_eq!(CaptionShell::new(CaptionKind::Native, 900.0).height(), 40.0);
        assert_eq!(CaptionShell::new(CaptionKind::Native, 400.0).height(), 36.0);
    }

    #[test]
    fn caption_plan_meets_drag_minimum_at_supported_widths() {
        for width in WIDTHS {
            for kind in [CaptionKind::Native, DRAWN, TRAFFIC] {
                let shell = CaptionShell::new(kind, width);
                assert!(
                    shell.fits(width),
                    "{kind:?} at {width} left {} < {}",
                    shell.drag(width),
                    shell.drag_min()
                );
            }
        }
    }
}
