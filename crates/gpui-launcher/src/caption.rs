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
    ///
    /// A viewport narrower than the reserved chrome has no drag region. Report
    /// zero rather than a negative width; `fits` still refuses that viewport.
    pub(super) fn drag(self, width: f32) -> f32 {
        let (leading, trailing) = self.reserve();
        (width - leading - trailing - self.kind.content_width()).max(0.0)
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
    const WIDTHS: [f32; 8] = [1368.0, 1040.0, 1039.0, 900.0, 620.0, 560.0, 559.0, 400.0];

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

    #[test]
    fn native_caption_drags_across_the_whole_viewport() {
        for width in WIDTHS {
            let shell = CaptionShell::new(CaptionKind::Native, width);
            assert_eq!(shell.reserve(), (0.0, 0.0));
            assert_eq!(CaptionKind::Native.content_width(), 0.0);
            assert_eq!(shell.drag(width), width);
        }
    }

    #[test]
    fn caption_chrome_and_drag_partition_each_supported_viewport() {
        for width in WIDTHS {
            for kind in [CaptionKind::Native, DRAWN, TRAFFIC] {
                let shell = CaptionShell::new(kind, width);
                let (leading, trailing) = shell.reserve();
                let content = kind.content_width();
                let drag = shell.drag(width);

                assert!(leading >= 0.0, "{kind:?} at {width} has a negative inset");
                assert!(
                    trailing >= 0.0,
                    "{kind:?} at {width} has a negative button reserve"
                );
                assert!(
                    content >= 0.0,
                    "{kind:?} at {width} has a negative fixed content width"
                );
                assert!(
                    drag >= 0.0,
                    "{kind:?} at {width} has a negative drag region"
                );
                assert!(
                    (leading + content + drag + trailing - width).abs() <= 1e-3,
                    "{kind:?} at {width} left a gap or overlap"
                );
            }
        }
    }

    #[test]
    fn drawn_caption_keeps_menu_and_buttons_outside_the_drag_region() {
        let width = 1368.0;
        let shell = CaptionShell::new(DRAWN, width);
        let (leading, trailing) = shell.reserve();

        assert_eq!(leading, 0.0);
        assert_eq!(DRAWN.content_width(), MENU_WIDTH);
        assert_eq!(trailing, 46.0 + 46.0 + WINDOW_BUTTON_GAP);
        assert_eq!(shell.drag(width), width - MENU_WIDTH - trailing);

        // The drag region ends exactly where the trailing button reserve starts.
        let drag_left = leading + DRAWN.content_width();
        let drag_right = drag_left + shell.drag(width);
        assert_eq!(drag_right, width - trailing);
        assert!(drag_left < drag_right);
    }

    #[test]
    fn traffic_light_inset_stays_outside_the_drag_region() {
        let width = 1368.0;
        let shell = CaptionShell::new(TRAFFIC, width);
        let (leading, trailing) = shell.reserve();

        assert_eq!((leading, trailing), (86.0, 0.0));
        assert_eq!(TRAFFIC.content_width(), 0.0);
        assert_eq!(shell.drag(width), width - leading);
        assert_eq!(leading + shell.drag(width), width);
    }

    #[test]
    fn caption_reserve_stays_logical_as_the_viewport_grows() {
        // The caption reserves logical pixels, so a wider (or higher-DPI)
        // physical viewport must not scale the inset or button allowance.
        for width in [400.0, 560.0, 1040.0, 1368.0, 1920.0, 2736.0] {
            for kind in [CaptionKind::Native, DRAWN, TRAFFIC] {
                let shell = CaptionShell::new(kind, width);
                let (leading, trailing) = kind.caption_reserve();
                assert_eq!(shell.reserve(), (leading, trailing));
                assert_eq!(
                    shell.drag(width),
                    width - leading - trailing - kind.content_width()
                );
            }
        }
    }

    #[test]
    fn narrow_drag_minimum_is_exact_at_the_overflow_boundary() {
        let cases = [
            (CaptionKind::Native, 24.0),
            // Menu 46 + buttons 100 + drag minimum 24.
            (DRAWN, 170.0),
            // Traffic-light inset 86 + drag minimum 24.
            (TRAFFIC, 110.0),
        ];

        for (kind, threshold) in cases {
            let shell = CaptionShell::new(kind, threshold);
            assert_eq!(shell.breakpoint(), CaptionBreakpoint::Narrow);
            assert_eq!(shell.drag(threshold), 24.0);
            assert!(shell.fits(threshold), "{kind:?} at {threshold} must fit");
            assert!(
                !CaptionShell::new(kind, threshold - 0.5).fits(threshold - 0.5),
                "{kind:?} just below {threshold} must not fit"
            );
        }
    }

    #[test]
    fn over_reserved_and_zero_area_viewports_report_no_drag() {
        let over_reserved = [(CaptionKind::Native, 0.0), (DRAWN, 145.0), (TRAFFIC, 85.0)];

        for (kind, width) in over_reserved {
            let shell = CaptionShell::new(kind, width);
            assert_eq!(shell.drag(width), 0.0, "{kind:?} at {width}");
            assert!(!shell.fits(width), "{kind:?} at {width} must not fit");
        }

        for kind in [CaptionKind::Native, DRAWN, TRAFFIC] {
            let shell = CaptionShell::new(kind, 0.0);
            assert_eq!(shell.drag(0.0), 0.0, "{kind:?} at zero width");
            assert!(!shell.fits(0.0), "{kind:?} at zero width must not fit");
            assert_eq!(shell.drag(f32::NAN), 0.0, "{kind:?} with NaN width");
            assert!(
                !shell.fits(f32::NAN),
                "{kind:?} with NaN width must not fit"
            );
        }
    }
}
