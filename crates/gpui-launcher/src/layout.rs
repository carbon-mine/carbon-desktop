/* SPDX-License-Identifier: MPL-2.0 */

//! Pure library layout contract for the approved "Staged split (V1)" plan.
//!
//! This module holds only arithmetic: the stage boundaries, the reserved
//! context column and the narrowest usable main column. The library view uses
//! the stage to decide whether context sits beside or below the main detail.

/// Smallest content width that shows the compact split.
pub(crate) const COMPACT_MIN_WIDTH: f32 = 736.0;
/// Smallest content width that shows the standard split.
pub(crate) const STANDARD_MIN_WIDTH: f32 = 1008.0;
/// Smallest content width that may show the wide split.
pub(crate) const WIDE_MIN_WIDTH: f32 = 1200.0;
/// Width the wide split reserves for its context column.
pub(crate) const CONTEXT_WIDTH: f32 = 264.0;
/// Narrowest main column that still counts as usable in the wide split.
pub(crate) const WIDE_MAIN_MIN_WIDTH: f32 = 560.0;

/// How the library splits its content at a given content width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayoutStage {
    Single,
    Compact,
    Standard,
    Wide,
}

/// Whether the wide split leaves a usable main column beside the rail.
///
/// This is the fallback predicate behind [`layout_stage`]. With a rail clamped
/// to the launcher's `RAIL_MIN_WIDTH..=RAIL_MAX_WIDTH` band the predicate always
/// holds once `width >= WIDE_MIN_WIDTH` (1200 - 290 - 264 = 646 >= 560), so the
/// `Standard` fallback is unreachable through the public entry point and is
/// covered here by direct arithmetic instead of a fabricated rail width.
fn wide_fits(width: f32, rail: f32) -> bool {
    width - rail - CONTEXT_WIDTH >= WIDE_MAIN_MIN_WIDTH
}

/// Classify a content width into the stage the staged-split plan selects.
///
/// `rail` is normalised with the launcher's existing rail clamping before the
/// wide-stage arithmetic, so callers may pass a raw drag or restored width.
pub(crate) fn layout_stage(width: f32, rail: f32) -> LayoutStage {
    let rail = crate::clamp_rail_width(rail);
    if width >= WIDE_MIN_WIDTH {
        if wide_fits(width, rail) {
            LayoutStage::Wide
        } else {
            LayoutStage::Standard
        }
    } else if width >= STANDARD_MIN_WIDTH {
        LayoutStage::Standard
    } else if width >= COMPACT_MIN_WIDTH {
        LayoutStage::Compact
    } else {
        LayoutStage::Single
    }
}

/// Width left for the main detail column at `stage`.
///
/// The single pane replaces the rail, so it uses the full width. At compact and
/// standard the rail stays and only the context column moves below the main
/// column. The wide split reserves both the rail and the context column beside
/// the main column. A negative result is clamped because a transiently tiny
/// viewport must not produce a negative flex basis.
pub(crate) fn main_column_width(width: f32, rail: f32, stage: LayoutStage) -> f32 {
    let rail = crate::clamp_rail_width(rail);
    let width = match stage {
        LayoutStage::Single => width,
        LayoutStage::Wide => width - rail - CONTEXT_WIDTH,
        LayoutStage::Compact | LayoutStage::Standard => width - rail,
    };
    width.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RAIL_DEFAULT_WIDTH, RAIL_MAX_WIDTH, RAIL_MIN_WIDTH};

    /// The rail widths the launcher can actually produce: its clamp endpoints
    /// plus the restored default.
    const RAIL_BAND: [f32; 3] = [RAIL_MIN_WIDTH, RAIL_DEFAULT_WIDTH, RAIL_MAX_WIDTH];

    fn rank(stage: LayoutStage) -> u8 {
        match stage {
            LayoutStage::Single => 0,
            LayoutStage::Compact => 1,
            LayoutStage::Standard => 2,
            LayoutStage::Wide => 3,
        }
    }

    #[test]
    fn stage_boundaries_are_exact() {
        let rail = RAIL_DEFAULT_WIDTH;
        assert_eq!(layout_stage(735.0, rail), LayoutStage::Single);
        assert_eq!(layout_stage(736.0, rail), LayoutStage::Compact);
        assert_eq!(layout_stage(1007.0, rail), LayoutStage::Compact);
        assert_eq!(layout_stage(1008.0, rail), LayoutStage::Standard);
        assert_eq!(layout_stage(1199.0, rail), LayoutStage::Standard);
        assert_eq!(layout_stage(1200.0, rail), LayoutStage::Wide);
    }

    #[test]
    fn wide_keeps_a_usable_main_column() {
        for rail in [RAIL_MIN_WIDTH, RAIL_DEFAULT_WIDTH, RAIL_MAX_WIDTH] {
            assert_eq!(layout_stage(WIDE_MIN_WIDTH, rail), LayoutStage::Wide);
            assert!(WIDE_MIN_WIDTH - rail - CONTEXT_WIDTH >= WIDE_MAIN_MIN_WIDTH);
            assert!(
                main_column_width(WIDE_MIN_WIDTH, rail, LayoutStage::Wide) >= WIDE_MAIN_MIN_WIDTH
            );
        }
    }

    #[test]
    fn wide_fits_arithmetic_is_exact_and_the_fallback_is_unreachable_with_a_clamped_rail() {
        // Clamped rails always satisfy the predicate at the wide boundary.
        for rail in [RAIL_MIN_WIDTH, RAIL_DEFAULT_WIDTH, RAIL_MAX_WIDTH] {
            assert!(wide_fits(WIDE_MIN_WIDTH, rail));
        }

        // The predicate itself is the exclusive boundary: exactly
        // WIDE_MAIN_MIN_WIDTH is usable, one pixel less is not.
        assert!(wide_fits(1114.0, 290.0));
        assert_eq!(1114.0 - 290.0 - CONTEXT_WIDTH, WIDE_MAIN_MIN_WIDTH);
        assert!(!wide_fits(1113.0, 290.0));

        // Only a rail far outside the clamp band makes the branch fail.
        assert!(!wide_fits(WIDE_MIN_WIDTH, 400.0));
    }

    #[test]
    fn raw_rails_are_clamped_before_classification() {
        let width = WIDE_MIN_WIDTH;
        assert_eq!(
            layout_stage(width, 0.0),
            layout_stage(width, RAIL_MIN_WIDTH)
        );
        assert_eq!(
            layout_stage(width, 10_000.0),
            layout_stage(width, RAIL_MAX_WIDTH)
        );
        assert_eq!(layout_stage(width, 10_000.0), LayoutStage::Wide);
    }

    #[test]
    fn main_column_reserves_the_rail_and_only_the_wide_context() {
        let rail = RAIL_DEFAULT_WIDTH;
        assert_eq!(main_column_width(500.0, rail, LayoutStage::Single), 500.0);
        assert_eq!(
            main_column_width(900.0, rail, LayoutStage::Compact),
            900.0 - rail
        );
        assert_eq!(
            main_column_width(1100.0, rail, LayoutStage::Standard),
            1100.0 - rail
        );
        assert_eq!(
            main_column_width(1300.0, rail, LayoutStage::Wide),
            1300.0 - rail - CONTEXT_WIDTH
        );
    }

    #[test]
    fn main_column_width_never_goes_negative() {
        assert_eq!(
            main_column_width(100.0, RAIL_DEFAULT_WIDTH, LayoutStage::Standard),
            0.0
        );
        assert_eq!(
            main_column_width(100.0, RAIL_DEFAULT_WIDTH, LayoutStage::Wide),
            0.0
        );
    }

    #[test]
    fn stages_are_monotonic() {
        for rail in [RAIL_MIN_WIDTH, RAIL_DEFAULT_WIDTH, RAIL_MAX_WIDTH] {
            let mut previous = 0;
            for step in 0..=(2000 - 320) {
                let rank = rank(layout_stage(320.0 + step as f32, rail));
                assert!(rank >= previous, "stage went backwards at {step}");
                previous = rank;
            }
        }
    }

    #[test]
    fn every_integer_width_selects_the_documented_stage() {
        for rail in RAIL_BAND {
            for width in 0..=2400 {
                let width = width as f32;
                let expected = if width >= WIDE_MIN_WIDTH {
                    LayoutStage::Wide
                } else if width >= STANDARD_MIN_WIDTH {
                    LayoutStage::Standard
                } else if width >= COMPACT_MIN_WIDTH {
                    LayoutStage::Compact
                } else {
                    LayoutStage::Single
                };
                assert_eq!(
                    layout_stage(width, rail),
                    expected,
                    "width {width} with rail {rail}"
                );
            }
        }
    }

    #[test]
    fn breakpoint_edges_are_half_open() {
        for rail in RAIL_BAND {
            assert_eq!(layout_stage(735.999, rail), LayoutStage::Single);
            assert_eq!(layout_stage(736.0, rail), LayoutStage::Compact);
            assert_eq!(layout_stage(1007.999, rail), LayoutStage::Compact);
            assert_eq!(layout_stage(1008.0, rail), LayoutStage::Standard);
            assert_eq!(layout_stage(1199.999, rail), LayoutStage::Standard);
            assert_eq!(layout_stage(1200.0, rail), LayoutStage::Wide);
        }
    }

    #[test]
    fn zero_and_negative_viewports_collapse_to_single() {
        for width in [0.0, -1.0, -640.0, -f32::MAX] {
            for rail in RAIL_BAND {
                assert_eq!(
                    layout_stage(width, rail),
                    LayoutStage::Single,
                    "width {width} with rail {rail}"
                );
            }
        }
    }

    #[test]
    fn extreme_viewports_stay_wide_with_a_usable_main_column() {
        for width in [WIDE_MIN_WIDTH, 1.0e6, f32::MAX, f32::INFINITY] {
            for rail in RAIL_BAND {
                assert_eq!(
                    layout_stage(width, rail),
                    LayoutStage::Wide,
                    "width {width} with rail {rail}"
                );
                assert!(width - rail - CONTEXT_WIDTH >= WIDE_MAIN_MIN_WIDTH);
            }
        }
    }

    #[test]
    fn column_budget_fits_the_breakpoint_with_the_widest_rail() {
        let budget = RAIL_MAX_WIDTH + CONTEXT_WIDTH + WIDE_MAIN_MIN_WIDTH;
        assert!(
            budget <= WIDE_MIN_WIDTH,
            "rail, context and main ({budget}) exceed the wide breakpoint"
        );

        let main = WIDE_MIN_WIDTH - RAIL_MAX_WIDTH - CONTEXT_WIDTH;
        assert_eq!(main, 646.0);
        assert!(main >= WIDE_MAIN_MIN_WIDTH);
    }

    #[test]
    fn entering_the_wide_split_keeps_a_usable_main_column() {
        for rail in RAIL_BAND {
            let standard_width = WIDE_MIN_WIDTH - 1.0;
            assert_eq!(layout_stage(standard_width, rail), LayoutStage::Standard);
            assert!(standard_width - rail >= WIDE_MAIN_MIN_WIDTH);

            let wide_main = WIDE_MIN_WIDTH - rail - CONTEXT_WIDTH;
            assert!(wide_main >= WIDE_MAIN_MIN_WIDTH);
        }
    }

    #[test]
    fn rail_width_only_matters_in_the_wide_band() {
        for width in [0.0, 320.0, 736.0, 900.0, 1008.0, 1114.0, 1199.0] {
            let expected = layout_stage(width, RAIL_DEFAULT_WIDTH);
            for rail in RAIL_BAND {
                assert_eq!(
                    layout_stage(width, rail),
                    expected,
                    "width {width} with rail {rail}"
                );
            }
        }
    }

    #[test]
    fn a_wider_rail_never_promotes_the_stage() {
        for width in [1008.0, 1114.0, 1199.0, 1200.0, 1280.0, 1920.0] {
            let narrow = rank(layout_stage(width, RAIL_MIN_WIDTH));
            let wide = rank(layout_stage(width, RAIL_MAX_WIDTH));
            assert!(wide <= narrow, "width {width} promoted a wider rail");
        }
    }

    #[test]
    fn unbounded_rails_normalise_to_the_clamp_band() {
        for width in [WIDE_MIN_WIDTH, 1600.0] {
            assert_eq!(
                layout_stage(width, f32::INFINITY),
                layout_stage(width, RAIL_MAX_WIDTH)
            );
            assert_eq!(
                layout_stage(width, f32::NEG_INFINITY),
                layout_stage(width, RAIL_MIN_WIDTH)
            );
            assert_eq!(
                layout_stage(width, -1.0e9),
                layout_stage(width, RAIL_MIN_WIDTH)
            );
            assert_eq!(
                layout_stage(width, 1.0e9),
                layout_stage(width, RAIL_MAX_WIDTH)
            );
        }
    }

    #[test]
    fn clamping_is_idempotent_and_preserves_classification() {
        let width = WIDE_MIN_WIDTH;
        for raw in [
            -1000.0,
            0.0,
            180.0,
            RAIL_MIN_WIDTH,
            RAIL_DEFAULT_WIDTH,
            RAIL_MAX_WIDTH,
            320.0,
            5000.0,
        ] {
            let clamped = crate::clamp_rail_width(raw);
            assert_eq!(
                crate::clamp_rail_width(clamped),
                clamped,
                "clamping {raw} was not idempotent"
            );
            assert_eq!(
                layout_stage(width, raw),
                layout_stage(width, clamped),
                "raw rail {raw} classified differently from its clamp"
            );
        }
    }
}
