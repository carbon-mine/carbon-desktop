// SPDX-License-Identifier: MPL-2.0
//! Deterministic synthetic work for sustained-load responsiveness checks.
//!
//! The task only sleeps and publishes progress. It never reads or writes a
//! profile, package, runtime, game process or network resource, and the
//! launcher only offers it from a disposable large fixture root.

use crate::{
    data::Activity,
    progress::{Transfer, Update},
};
use std::{sync::atomic::Ordering, time::Duration};

pub(crate) const LABEL: &str = "Synthetic fixture activity";
const TICK: Duration = Duration::from_millis(250);
/// 24 seconds, inside the required 20–30 second window.
const TICKS: u64 = 96;
const STEP_BYTES: u64 = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Finished,
    Cancelled,
}

impl Outcome {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Finished => {
                "Synthetic fixture activity finished. No game files, packages, runtime or network were used."
            }
            Self::Cancelled => {
                "Synthetic fixture activity cancelled. No game files, packages, runtime or network were used."
            }
        }
    }
}

pub(crate) fn run(activity: &Activity) -> Outcome {
    run_with(activity, std::thread::sleep)
}

fn run_with<W>(activity: &Activity, mut wait: W) -> Outcome
where
    W: FnMut(Duration),
{
    for tick in 0..TICKS {
        if activity.cancel.load(Ordering::Acquire) {
            return Outcome::Cancelled;
        }
        activity.progress(Update::Transfer(Transfer {
            phase: LABEL,
            files: None,
            bytes: (tick * STEP_BYTES, TICKS * STEP_BYTES),
        }));
        wait(TICK);
    }
    if activity.cancel.load(Ordering::Acquire) {
        return Outcome::Cancelled;
    }
    activity.progress(Update::Transfer(Transfer {
        phase: LABEL,
        files: None,
        bytes: (TICKS * STEP_BYTES, TICKS * STEP_BYTES),
    }));
    Outcome::Finished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_stays_inside_the_review_window() {
        let total = TICK * u32::try_from(TICKS).unwrap();
        assert!(total >= Duration::from_secs(20));
        assert!(total <= Duration::from_secs(30));
    }

    #[test]
    fn progress_and_messages_identify_a_synthetic_fixture() {
        let activity = Activity::default();
        let mut waits = 0;
        let outcome = run_with(&activity, |_| waits += 1);
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(waits, TICKS);
        let Update::Transfer(latest) = activity.latest() else {
            panic!("synthetic activity must publish transfer progress");
        };
        assert_eq!(latest.phase, LABEL);
        assert!(latest.files.is_none());
        assert_eq!(latest.bytes, (TICKS * STEP_BYTES, TICKS * STEP_BYTES));
        assert!(LABEL.contains("Synthetic"));
        assert!(!LABEL.to_lowercase().contains("install"));
        assert!(outcome.message().contains("No game files"));
        assert!(Outcome::Cancelled.message().contains("cancelled"));
    }

    #[test]
    fn cancellation_is_observed_within_one_tick() {
        let activity = Activity::default();
        let cancel = activity.cancel.clone();
        let mut waits = 0;
        let outcome = run_with(&activity, |_| {
            waits += 1;
            if waits == 5 {
                cancel.store(true, Ordering::Release);
            }
        });
        assert_eq!(outcome, Outcome::Cancelled);
        assert_eq!(waits, 5);
    }
}
