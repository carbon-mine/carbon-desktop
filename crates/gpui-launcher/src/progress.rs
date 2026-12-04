// SPDX-License-Identifier: MPL-2.0
use super::data::size_label;
use gpui::{Context, Div, FontFeatures, Window, div, prelude::*, px, relative};
use std::time::{Duration, Instant};

/// A backend callback measurement. File and byte totals belong to this phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub phase: &'static str,
    pub files: Option<(u64, u64)>,
    pub bytes: (u64, u64),
}

impl Transfer {
    fn same_series(self, other: Self) -> bool {
        self.phase == other.phase
            && self.files.map(|(_, total)| total) == other.files.map(|(_, total)| total)
            && self.bytes.1 == other.bytes.1
            && self.bytes.0 >= other.bytes.0
            && self
                .files
                .zip(other.files)
                .is_none_or(|(new, old)| new.0 >= old.0)
    }

    pub fn fraction(self) -> Option<f64> {
        let (done, total) = self.files.unwrap_or(self.bytes);
        (total > 0).then(|| done.min(total) as f64 / total as f64)
    }

    pub fn counts(self) -> String {
        let bytes = format!(
            "{} / {}",
            size_label(self.bytes.0),
            size_label(self.bytes.1)
        );
        match self.files {
            Some((done, total)) => format!("{done} / {total} files · {bytes}"),
            None => bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    Busy(&'static str),
    Transfer(Transfer),
}

impl From<&'static str> for Update {
    fn from(value: &'static str) -> Self {
        Self::Busy(value)
    }
}

impl Update {
    pub fn label(self) -> &'static str {
        match self {
            Self::Busy(label) => label,
            Self::Transfer(value) => value.phase,
        }
    }
}

const SETTLE: Duration = Duration::from_millis(180);
const BUSY_MOTION: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    value: Transfer,
    fraction: Option<f64>,
}

impl From<Transfer> for Sample {
    fn from(value: Transfer) -> Self {
        Self {
            value,
            fraction: value.fraction(),
        }
    }
}

/// The launcher samples worker updates independently of the display refresh rate.
/// This child requests frames only while its own visible values are moving.
pub struct Meter {
    pub target: Update,
    from: Option<Sample>,
    changed: Instant,
    reduced: bool,
    digits: FontFeatures,
}

impl Meter {
    pub fn new(now: Instant, reduced: bool) -> Self {
        Self {
            target: Update::Busy("Starting…"),
            from: None,
            changed: now,
            reduced,
            digits: FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])),
        }
    }

    pub fn retarget(&mut self, update: Update, reduced: bool, now: Instant) -> bool {
        if self.target == update && self.reduced == reduced {
            return false;
        }
        let current = self.sample(now).0;
        self.from = match (current, update) {
            (Some(old), Update::Transfer(new))
                if !reduced
                    && !self.reduced
                    && matches!(self.target, Update::Transfer(last) if new.same_series(last))
                    && new.fraction() != Some(1.0) =>
            {
                Some(old)
            }
            _ => None,
        };
        self.target = update;
        self.changed = now;
        self.reduced = reduced;
        true
    }

    fn sample(&self, now: Instant) -> (Option<Sample>, bool) {
        let age = now.saturating_duration_since(self.changed);
        let Update::Transfer(mut value) = self.target else {
            return (None, !self.reduced && age < BUSY_MOTION);
        };
        let Some(old) = self.from.filter(|_| age < SETTLE && !self.reduced) else {
            return (Some(value.into()), false);
        };
        let t = age.as_secs_f64() / SETTLE.as_secs_f64();
        let ease = 1.0 - (1.0 - t).powi(3);
        let count = |start: u64, end: u64| {
            start
                .saturating_add(((end - start) as f64 * ease) as u64)
                .min(end)
        };
        let fraction = old
            .fraction
            .zip(value.fraction())
            .map(|(start, end)| start + (end - start) * ease);
        value.bytes.0 = count(old.value.bytes.0, value.bytes.0);
        if let (Some((start, _)), Some((end, _))) = (old.value.files, &mut value.files) {
            *end = count(start, *end);
        }
        (Some(Sample { value, fraction }), true)
    }
}

impl Render for Meter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_component::ActiveTheme;
        let now = Instant::now();
        let (sample, moving) = self.sample(now);
        if moving {
            window.request_animation_frame();
        }
        if let Some(value) = sample {
            let track = div().flex().h(px(3.)).w_full().bg(cx.theme().border);
            let mut body = div().flex().flex_col().gap_1().min_w_0().w_full();
            if let Some(fraction) = value.fraction {
                body = body.child(
                    track.child(
                        div()
                            .h_full()
                            .w(relative(fraction as f32))
                            .bg(cx.theme().foreground),
                    ),
                );
            }
            let mut numbers = div().text_xs().text_color(cx.theme().muted_foreground);
            numbers
                .text_style()
                .get_or_insert_with(Default::default)
                .font_features = Some(self.digits.clone());
            return body.child(numbers.child(value.value.counts()));
        }
        busy_dots(now.saturating_duration_since(self.changed), moving, cx)
    }
}

fn busy_dots(age: Duration, moving: bool, cx: &Context<Meter>) -> Div {
    use gpui_component::ActiveTheme;
    let mut row = div().flex().items_center().gap(px(3.)).h(px(12.));
    for i in 0..3 {
        let wave = (age.as_secs_f32() / 1.2 - i as f32 / 5.) * std::f32::consts::TAU;
        let opacity = if moving {
            0.65 + 0.35 * wave.sin()
        } else {
            0.7
        };
        row = row.child(
            div()
                .size(px(4.))
                .rounded_full()
                .bg(cx.theme().muted_foreground)
                .opacity(opacity),
        );
    }
    row
}

/// Read the platform preference without a `Launcher`, so the artwork view can
/// derive its first state before the app entity exists.
pub(super) fn reduced_motion_preference() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut enabled = 0i32;
        // SPI_GETCLIENTAREAANIMATION writes one Win32 BOOL to the provided address.
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(std::ptr::from_mut(&mut enabled).cast()),
                Default::default(),
            );
        }
        enabled == 0
    }
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(target_os = "linux")]
    {
        // The async settings observer publishes a later change; the first frame
        // stays still until it reports otherwise.
        true
    }
}

impl super::Launcher {
    pub(super) fn reduced_motion(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.reduced_motion
        }
        #[cfg(not(target_os = "linux"))]
        {
            reduced_motion_preference()
        }
    }
}

#[cfg(target_os = "linux")]
pub fn observe_linux_motion(cx: &mut Context<super::Launcher>) {
    use ashpd::desktop::settings::Settings;
    use futures::StreamExt;
    const APPEARANCE: &str = "org.freedesktop.appearance";
    const GNOME: &str = "org.gnome.desktop.interface";
    cx.spawn(async move |this, cx| {
        let Ok(settings) = Settings::new().await else {
            return;
        };
        let mut changes = settings.receive_setting_changed().await.ok().map(Box::pin);
        loop {
            let reduced = match settings.read::<u32>(APPEARANCE, "reduced-motion").await {
                Ok(value) => value == 1,
                Err(_) => !settings
                    .read::<bool>(GNOME, "enable-animations")
                    .await
                    .unwrap_or(false),
            };
            if this
                .update(cx, |this, cx| {
                    if this.reduced_motion != reduced {
                        this.reduced_motion = reduced;
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
            let Some(stream) = changes.as_mut() else {
                break;
            };
            loop {
                let Some(event) = stream.next().await else {
                    return;
                };
                if matches!(
                    (event.namespace(), event.key()),
                    (APPEARANCE, "reduced-motion") | (GNOME, "enable-animations")
                ) {
                    break;
                }
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(done: u64) -> Transfer {
        Transfer {
            phase: "Verifying files",
            files: Some((done, 100)),
            bytes: (done * 1000, 100_000),
        }
    }

    #[test]
    fn interrupted_animation_continues_from_the_visible_sample() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        meter.retarget(Update::Transfer(files(0)), false, start);
        meter.retarget(Update::Transfer(files(40)), false, start);
        let middle = start + SETTLE / 2;
        let sample = meter.sample(middle).0.unwrap();
        assert!(sample.value.files.unwrap().0 > 0 && sample.value.files.unwrap().0 < 40);
        assert!(sample.value.bytes.0 > 0 && sample.value.bytes.0 < 40_000);
        assert!(!meter.retarget(Update::Transfer(files(40)), false, middle));
        meter.retarget(Update::Transfer(files(80)), false, middle);
        assert_eq!(meter.sample(middle), (Some(sample), true));
        assert_eq!(
            meter.sample(middle + SETTLE),
            (Some(files(80).into()), false)
        );
    }

    #[test]
    fn new_series_corrections_reduced_motion_and_completion_snap() {
        let now = Instant::now();
        let mut meter = Meter::new(now, false);
        meter.retarget(Update::Transfer(files(10)), false, now);
        meter.retarget(Update::Transfer(files(80)), false, now);
        // This correction is above the current visual value but below the previous real value.
        meter.retarget(Update::Transfer(files(30)), false, now);
        assert_eq!(meter.sample(now), (Some(files(30).into()), false));
        for next in [
            Transfer {
                phase: "Copying",
                ..files(60)
            },
            Transfer {
                files: Some((2, 300)),
                ..files(1)
            },
        ] {
            meter.retarget(Update::Transfer(next), false, now);
            assert_eq!(meter.sample(now), (Some(next.into()), false));
        }
        meter.retarget(Update::Transfer(files(88)), false, now);
        meter.retarget(Update::Transfer(files(90)), false, now);
        meter.retarget(Update::Transfer(files(90)), true, now);
        assert_eq!(meter.sample(now), (Some(files(90).into()), false));
        meter.retarget(Update::Transfer(files(91)), false, now);
        meter.retarget(Update::Transfer(files(100)), false, now);
        assert_eq!(meter.sample(now), (Some(files(100).into()), false));
    }

    #[test]
    fn rail_moves_continuously_between_two_discrete_files() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        let sample = |n| Transfer {
            files: Some((n, 2)),
            ..files(n)
        };
        meter.retarget(Update::Transfer(sample(0)), false, start);
        meter.retarget(Update::Transfer(sample(1)), false, start);
        let middle = meter.sample(start + SETTLE / 2).0.unwrap();
        assert_eq!(middle.value.files, Some((0, 2)));
        assert!(middle.fraction.unwrap() > 0. && middle.fraction.unwrap() < 0.5);
        assert_eq!(meter.target, Update::Transfer(sample(1)));
    }

    #[test]
    fn busy_motion_is_bounded_and_does_not_retain_transfer_amounts() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        assert_eq!(meter.sample(start), (None, true));
        assert_eq!(meter.sample(start + BUSY_MOTION), (None, false));
        meter.retarget(Update::Transfer(files(12)), false, start);
        meter.retarget(Update::Busy("Activating"), true, start);
        assert_eq!(meter.sample(start), (None, false));
        assert_eq!(
            Transfer {
                files: None,
                bytes: (0, 0),
                ..files(0)
            }
            .fraction(),
            None
        );
    }

    #[test]
    fn fraction_prefers_files_clamps_overshoot_and_rejects_empty_totals() {
        let mixed = Transfer {
            phase: "Verifying files",
            files: Some((25, 100)),
            bytes: (900, 1_000),
        };
        // File counts take precedence over byte counts whenever they are present.
        assert_eq!(mixed.fraction(), Some(0.25));
        // A zero file total is indeterminate even if the byte total could answer.
        assert_eq!(
            Transfer {
                files: Some((0, 0)),
                ..mixed
            }
            .fraction(),
            None
        );
        // Overshoot in either counter saturates instead of leaving the unit interval.
        assert_eq!(
            Transfer {
                files: Some((250, 100)),
                ..mixed
            }
            .fraction(),
            Some(1.0)
        );
        assert_eq!(
            Transfer {
                bytes: (2_000, 1_000),
                ..mixed
            }
            .fraction(),
            Some(0.25)
        );
        // Without files the byte totals decide, and absent totals stay indeterminate.
        let bytes_only = Transfer {
            files: None,
            ..mixed
        };
        assert_eq!(bytes_only.fraction(), Some(0.9));
        assert_eq!(
            Transfer {
                bytes: (9, 0),
                ..bytes_only
            }
            .fraction(),
            None
        );
    }

    #[test]
    fn fraction_stays_finite_within_the_unit_interval_for_extreme_totals() {
        let base = Transfer {
            phase: "Downloading",
            files: None,
            bytes: (0, 0),
        };
        for (done, total) in [
            (0, u64::MAX),
            (1, u64::MAX),
            (u64::MAX / 2, u64::MAX),
            (u64::MAX - 1, u64::MAX),
            (u64::MAX, u64::MAX),
            (u64::MAX, 1),
            (1, 1),
        ] {
            let fraction = Transfer {
                bytes: (done, total),
                ..base
            }
            .fraction()
            .expect("a positive total always has a fraction");
            assert!(fraction.is_finite(), "{done}/{total} produced {fraction}");
            assert!(
                (0.0..=1.0).contains(&fraction),
                "{done}/{total} produced {fraction}"
            );
            // The rail is rendered from this f32, so conversion must stay bounded too.
            let rendered = fraction as f32;
            assert!(
                (0.0..=1.0).contains(&rendered),
                "{done}/{total} rendered as {rendered}"
            );
        }
        assert_eq!(
            Transfer {
                bytes: (0, u64::MAX),
                ..base
            }
            .fraction(),
            Some(0.0)
        );
        assert_eq!(
            Transfer {
                bytes: (u64::MAX, 1),
                ..base
            }
            .fraction(),
            Some(1.0)
        );
        assert_eq!(
            Transfer {
                bytes: (u64::MAX, u64::MAX),
                ..base
            }
            .fraction(),
            Some(1.0)
        );
    }

    #[test]
    fn counts_render_exact_progress_text_for_files_and_bytes() {
        let with_files = Transfer {
            phase: "Verifying files",
            files: Some((7, 12)),
            bytes: (1_572_864, 2_097_152),
        };
        assert_eq!(with_files.counts(), "7 / 12 files · 1.5 MiB / 2.0 MiB");
        // Without file counts only the byte totals are exposed.
        assert_eq!(
            Transfer {
                files: None,
                ..with_files
            }
            .counts(),
            "1.5 MiB / 2.0 MiB"
        );
        // Zero totals still render a stable label for a busy-looking transfer.
        assert_eq!(
            Transfer {
                phase: "Preparing",
                files: None,
                bytes: (0, 0),
            }
            .counts(),
            "0 KiB / 0 KiB"
        );
        assert_eq!(
            Transfer {
                files: Some((0, 2)),
                ..with_files
            }
            .counts(),
            "0 / 2 files · 1.5 MiB / 2.0 MiB"
        );
    }

    #[test]
    fn labels_expose_phase_copy_and_ignore_amounts() {
        let busy: Update = "Activating".into();
        assert_eq!(busy, Update::Busy("Activating"));
        assert_eq!(busy.label(), "Activating");

        let transfer = Update::Transfer(files(3));
        assert_eq!(transfer.label(), "Verifying files");
        // The accessible label is the phase alone; live counts stay in the value.
        assert_eq!(Update::Transfer(files(99)).label(), transfer.label());
        assert_ne!(
            Update::Transfer(Transfer {
                phase: "Copying",
                ..files(3)
            })
            .label(),
            transfer.label()
        );
    }

    #[test]
    fn retarget_reports_only_new_targets_or_motion_preference_changes() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        // Re-sending the default busy text must not restart the animation clock.
        assert!(!meter.retarget(Update::Busy("Starting…"), false, start));
        assert_eq!(meter.changed, start);
        let later = start + Duration::from_millis(50);
        assert!(!meter.retarget(Update::Busy("Starting…"), false, later));
        assert_eq!(meter.changed, start);
        // A new phase restarts motion at the caller's timestamp.
        assert!(meter.retarget(Update::Busy("Activating"), false, later));
        assert_eq!(meter.changed, later);
        assert_eq!(meter.target, Update::Busy("Activating"));
        // A motion preference change is a visible change even with identical copy.
        let even_later = later + Duration::from_millis(10);
        assert!(meter.retarget(Update::Busy("Activating"), true, even_later));
        assert_eq!(meter.changed, even_later);
        assert!(meter.reduced);
        assert_eq!(meter.sample(even_later), (None, false));
    }

    #[test]
    fn same_series_rejects_regressions_phase_and_total_changes() {
        let base = files(40);
        assert!(base.same_series(base));
        assert!(files(60).same_series(base));
        // Counters must never move backwards within a series.
        assert!(!files(39).same_series(base));
        assert!(
            !Transfer {
                bytes: (39_999, 100_000),
                ..files(40)
            }
            .same_series(base)
        );
        // Phase, totals and the presence of file data all delimit series.
        assert!(
            !Transfer {
                phase: "Copying",
                ..files(60)
            }
            .same_series(base)
        );
        assert!(
            !Transfer {
                files: Some((60, 101)),
                ..files(60)
            }
            .same_series(base)
        );
        assert!(
            !Transfer {
                bytes: (60_000, 100_001),
                ..files(60)
            }
            .same_series(base)
        );
        assert!(
            !Transfer {
                files: None,
                ..files(60)
            }
            .same_series(base)
        );
        assert!(
            !(Transfer {
                files: None,
                ..files(60)
            })
            .same_series(files(60))
        );
    }

    #[test]
    fn out_of_order_or_cross_series_updates_snap_without_animation() {
        let now = Instant::now();
        let mut meter = Meter::new(now, false);
        meter.retarget(Update::Transfer(files(60)), false, now);
        let cases = [
            // Counter regression inside the same series.
            files(59),
            // Same file count but a different file total.
            Transfer {
                files: Some((59, 200)),
                ..files(59)
            },
            // Same file totals but a different expected byte count.
            Transfer {
                bytes: (59_000, 120_000),
                ..files(59)
            },
            // Phase boundaries are never tweened.
            Transfer {
                phase: "Copying",
                ..files(59)
            },
            // Dropping file counts changes the series even inside one phase.
            Transfer {
                phase: "Copying",
                files: None,
                ..files(59)
            },
        ];
        for next in cases {
            assert!(meter.retarget(Update::Transfer(next), false, now));
            assert_eq!(meter.sample(now), (Some(next.into()), false));
            assert!(meter.from.is_none());
        }
    }

    #[test]
    fn animation_starts_at_the_visible_value_and_converges_monotonically() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        meter.retarget(Update::Transfer(files(0)), false, start);
        meter.retarget(Update::Transfer(files(80)), false, start);
        let first = meter.sample(start);
        assert_eq!(first.0, Some(files(0).into()));
        assert!(first.1);
        let mut previous = first.0.unwrap();
        for step in 1..18u32 {
            let sample = meter
                .sample(start + SETTLE * step / 18)
                .0
                .expect("a transfer target always has a sample");
            assert!(sample.value.files.unwrap().0 >= previous.value.files.unwrap().0);
            assert!(sample.value.bytes.0 >= previous.value.bytes.0);
            assert!(sample.fraction.unwrap() >= previous.fraction.unwrap());
            assert!((0.0..=1.0).contains(&sample.fraction.unwrap()));
            previous = sample;
        }
        assert_eq!(
            meter.sample(start + SETTLE),
            (Some(files(80).into()), false)
        );
    }

    #[test]
    fn settle_boundary_ends_motion_and_keeps_the_last_value() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        meter.retarget(Update::Transfer(files(10)), false, start);
        meter.retarget(Update::Transfer(files(50)), false, start);
        let middle = meter
            .sample(start + SETTLE / 2)
            .0
            .expect("a transfer target always has a sample");
        assert!(matches!(middle.value.files, Some((done, 100)) if (10..50).contains(&done)));
        assert!(matches!(middle.value.bytes.0, 10_000..50_000));
        assert!((0.1..0.5).contains(&middle.fraction.unwrap()));
        assert!(meter.sample(start + SETTLE - Duration::from_nanos(1)).1);
        assert_eq!(
            meter.sample(start + SETTLE),
            (Some(files(50).into()), false)
        );
        // A follow-up update animates from the settled value rather than the stale one.
        assert!(meter.retarget(Update::Transfer(files(60)), false, start + SETTLE));
        assert_eq!(meter.sample(start + SETTLE), (Some(files(50).into()), true));
    }

    #[test]
    fn completed_and_reduced_motion_transfers_never_interpolate() {
        let now = Instant::now();
        let mut meter = Meter::new(now, false);
        meter.retarget(Update::Transfer(files(10)), false, now);
        meter.retarget(Update::Transfer(files(100)), false, now);
        assert_eq!(meter.sample(now), (Some(files(100).into()), false));
        assert!(meter.from.is_none());

        let mut reduced = Meter::new(now, true);
        reduced.retarget(Update::Transfer(files(10)), true, now);
        reduced.retarget(Update::Transfer(files(80)), true, now);
        assert_eq!(reduced.sample(now), (Some(files(80).into()), false));
        assert!(reduced.from.is_none());

        // Enabling reduced motion mid-tween drops the in-flight animation.
        let mut meter = Meter::new(now, false);
        meter.retarget(Update::Transfer(files(10)), false, now);
        meter.retarget(Update::Transfer(files(80)), false, now);
        let middle = now + SETTLE / 2;
        assert!(meter.sample(middle).1);
        assert!(meter.retarget(Update::Transfer(files(90)), true, middle));
        assert_eq!(meter.sample(middle), (Some(files(90).into()), false));
        assert!(meter.from.is_none());
    }

    #[test]
    fn busy_target_discards_amounts_and_bounds_motion() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        let just_before = BUSY_MOTION - Duration::from_nanos(1);
        assert_eq!(meter.sample(start + just_before), (None, true));
        assert_eq!(meter.sample(start + BUSY_MOTION), (None, false));
        assert_eq!(
            meter.sample(start + BUSY_MOTION + Duration::from_secs(60)),
            (None, false)
        );
        // Requesting the same busy phase again keeps motion stopped until it changes.
        assert!(!meter.retarget(
            Update::Busy("Starting…"),
            false,
            start + BUSY_MOTION + Duration::from_secs(60)
        ));

        let mut meter = Meter::new(start, false);
        meter.retarget(Update::Transfer(files(10)), false, start);
        meter.retarget(Update::Transfer(files(60)), false, start);
        let middle = start + SETTLE / 2;
        assert!(meter.sample(middle).0.is_some());
        assert!(meter.retarget(Update::Busy("Activating"), false, middle));
        assert_eq!(meter.sample(middle), (None, true));
        assert_eq!(meter.sample(middle + BUSY_MOTION), (None, false));
        // Returning to a transfer starts from scratch instead of the abandoned tween.
        let after = middle + BUSY_MOTION;
        assert!(meter.retarget(Update::Transfer(files(70)), false, after));
        assert_eq!(meter.sample(after), (Some(files(70).into()), false));
    }

    #[test]
    fn zero_total_series_animates_counts_without_inventing_a_fraction() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        let empty = Transfer {
            phase: "Preparing",
            files: None,
            bytes: (0, 0),
        };
        meter.retarget(Update::Transfer(empty), false, start);
        let overshoot = Transfer {
            bytes: (5, 0),
            ..empty
        };
        meter.retarget(Update::Transfer(overshoot), false, start);
        assert!(meter.sample(start).0.unwrap().fraction.is_none());
        let (sample, moving) = meter.sample(start + SETTLE / 2);
        assert!(moving);
        let sample = sample.expect("a transfer target always has a sample");
        assert!(sample.fraction.is_none());
        assert_eq!(sample.value.bytes.1, 0);
        assert!((1..5).contains(&sample.value.bytes.0));
        assert_eq!(
            meter.sample(start + SETTLE),
            (Some(overshoot.into()), false)
        );
    }

    #[test]
    fn extreme_counts_stay_bounded_and_finite_during_interpolation() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        let empty = Transfer {
            phase: "Downloading",
            files: None,
            bytes: (0, u64::MAX),
        };
        let target = Transfer {
            bytes: (u64::MAX - (1u64 << 40), u64::MAX),
            ..empty
        };
        meter.retarget(Update::Transfer(empty), false, start);
        assert!(meter.retarget(Update::Transfer(target), false, start));
        for step in 0..10u32 {
            let sample = meter
                .sample(start + SETTLE * step / 10)
                .0
                .expect("a transfer target always has a sample");
            assert_eq!(sample.value.bytes.1, u64::MAX);
            assert!(sample.value.bytes.0 <= target.bytes.0);
            let fraction = sample.fraction.unwrap();
            assert!(fraction.is_finite());
            assert!((0.0..=1.0).contains(&fraction));
        }
        assert_eq!(meter.sample(start + SETTLE), (Some(target.into()), false));
    }

    #[test]
    fn clock_regressions_saturate_to_the_animation_start() {
        let start = Instant::now();
        let mut meter = Meter::new(start, false);
        meter.retarget(Update::Transfer(files(10)), false, start);
        // A caller clock that jumps forward starts the tween at the new timestamp.
        let future = start + Duration::from_secs(1);
        meter.retarget(Update::Transfer(files(50)), false, future);
        // A later sample timestamp at or before `changed` must hold the start value.
        assert_eq!(meter.sample(start), (Some(files(10).into()), true));
        assert_eq!(
            meter.sample(future + SETTLE),
            (Some(files(50).into()), false)
        );
    }
}
