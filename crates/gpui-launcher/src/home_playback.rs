// SPDX-License-Identifier: MPL-2.0
use super::{scenery::Landscape, shell};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const FILE: &str = "home-scenery.json";
const INTERVAL: Duration = Duration::from_secs(180);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    last: String,
    paused: bool,
    personal_worlds: bool,
}

pub(super) struct HomePlayback {
    pub(super) scene: Landscape,
    pub(super) paused: bool,
    pub(super) automatic: bool,
    pub(super) personal_worlds: bool,
    remaining: Duration,
    started: Option<Instant>,
}

impl HomePlayback {
    pub(super) fn open(root: &Path) -> Self {
        let prefs: Preferences = shell::read(root, FILE).unwrap_or_default();
        let scene = Landscape::shuffle(
            Landscape::from_id(&prefs.last),
            uuid::Uuid::new_v4().as_u128(),
        );
        let playback = Self {
            scene,
            paused: prefs.paused,
            personal_worlds: prefs.personal_worlds,
            automatic: true,
            remaining: INTERVAL,
            started: None,
        };
        playback.save(root);
        playback
    }

    fn save(&self, root: &Path) {
        let prefs = Preferences {
            last: self.scene.id().to_string(),
            paused: self.paused,
            personal_worlds: self.personal_worlds,
        };
        if let Err(error) = shell::write(root, FILE, &prefs) {
            eprintln!("Could not save Home scenery preferences: {error}");
        }
    }

    pub(super) fn select(&mut self, scene: Landscape, root: &Path) {
        self.scene = scene;
        self.automatic = false;
        self.reset_clock();
        self.save(root);
    }

    pub(super) fn set_personal_worlds(&mut self, enabled: bool, root: &Path) {
        self.personal_worlds = enabled;
        self.save(root);
    }

    pub(super) fn set_paused(&mut self, paused: bool, root: &Path) {
        self.paused = paused;
        self.save(root);
    }

    pub(super) fn shuffle(&mut self, root: &Path) {
        self.scene = Landscape::shuffle(Some(self.scene), uuid::Uuid::new_v4().as_u128());
        self.automatic = true;
        self.reset_clock();
        self.save(root);
    }

    fn reset_clock(&mut self) {
        self.started = None;
        self.remaining = INTERVAL;
    }

    /// Advance only while Home is visible and motion is permitted. The caller
    /// owns a single cancellable timer for this deadline.
    pub(super) fn deadline(&mut self, visible_motion: bool, now: Instant) -> Option<Instant> {
        if self.automatic && !self.paused && visible_motion {
            Some(*self.started.get_or_insert(now) + self.remaining)
        } else {
            if let Some(started) = self.started.take() {
                self.remaining = self
                    .remaining
                    .saturating_sub(now.saturating_duration_since(started));
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn prefs(root: &Path) -> Option<Preferences> {
        shell::read(root, FILE)
    }

    fn assert_catalog_scene(playback: &HomePlayback) {
        assert!(
            Landscape::from_id(playback.scene.id()).is_some(),
            "fallback scene must come from the bundled catalog: {}",
            playback.scene.id()
        );
    }

    /// Home rotation is a visible-time budget, not a decode loop: every emitted
    /// deadline must stay inside one interval of the poll instant, and polling
    /// the same running clock must not drift it forward.
    #[test]
    fn visible_polling_holds_one_bounded_deadline_without_drift() {
        let root = tempfile::tempdir().unwrap();
        let mut state = HomePlayback::open(root.path());
        let start = Instant::now();
        let expected = start + INTERVAL;
        assert_eq!(state.deadline(true, start), Some(expected));
        for step in 1..=12u32 {
            let now = start + Duration::from_secs(u64::from(step) * 7);
            let deadline = state.deadline(true, now);
            assert_eq!(deadline, Some(expected));
            assert!(deadline.unwrap().saturating_duration_since(now) <= INTERVAL);
        }
        assert_eq!(
            state.remaining, INTERVAL,
            "polling never consumes the budget"
        );
    }

    #[test]
    fn automatic_scenery_pacing_stays_inside_a_sane_window() {
        assert!(
            INTERVAL >= Duration::from_secs(60),
            "rotation must not re-decode faster than once a minute"
        );
        assert!(
            INTERVAL <= Duration::from_secs(600),
            "rotation must advance within a session"
        );
    }

    /// One long absence must clamp the remaining budget at zero instead of
    /// underflowing, and the resumed deadline is due immediately rather than
    /// scheduled into the past or an overflowing instant.
    #[test]
    fn hidden_time_saturates_instead_of_underflowing_the_interval() {
        let root = tempfile::tempdir().unwrap();
        let mut state = HomePlayback::open(root.path());
        let start = Instant::now();
        assert_eq!(state.deadline(true, start), Some(start + INTERVAL));
        assert_eq!(
            state.deadline(false, start + Duration::from_secs(10_000)),
            None
        );
        assert_eq!(state.remaining, Duration::ZERO);
        assert!(state.started.is_none());
        let resume = start + Duration::from_secs(20_000);
        assert_eq!(state.deadline(true, resume), Some(resume));
        assert_eq!(
            state.deadline(true, resume + Duration::from_secs(30)),
            Some(resume),
            "a saturated budget stays pinned to the resume instant"
        );
    }

    #[test]
    fn pausing_mid_interval_keeps_the_consumed_portion_and_stops_the_clock() {
        let root = tempfile::tempdir().unwrap();
        let mut state = HomePlayback::open(root.path());
        let start = Instant::now();
        assert_eq!(state.deadline(true, start), Some(start + INTERVAL));
        state.set_paused(true, root.path());
        let paused_at = start + Duration::from_secs(45);
        assert_eq!(state.deadline(true, paused_at), None);
        let left = INTERVAL - Duration::from_secs(45);
        assert_eq!(state.remaining, left);
        assert!(state.started.is_none());
        assert_eq!(
            state.deadline(false, paused_at + Duration::from_secs(600)),
            None
        );
        assert_eq!(state.remaining, left, "paused hidden time consumes nothing");
        state.set_paused(false, root.path());
        let resume = paused_at + Duration::from_secs(900);
        assert_eq!(state.deadline(true, resume), Some(resume + left));
        assert!(state.remaining <= INTERVAL);
    }

    #[test]
    fn manual_selection_stops_rotation_and_shuffle_restores_a_full_interval() {
        let root = tempfile::tempdir().unwrap();
        let mut state = HomePlayback::open(root.path());
        let start = Instant::now();
        state.deadline(true, start);
        state.deadline(true, start + Duration::from_secs(120));
        let manual = Landscape::ALL[0];
        state.select(manual, root.path());
        assert!(!state.automatic);
        assert_eq!(state.scene.id(), manual.id());
        assert_eq!(
            state.deadline(true, start + Duration::from_secs(121)),
            None,
            "manual picks must not be auto-rotated"
        );
        assert!(state.started.is_none());
        assert_eq!(state.remaining, INTERVAL);
        let paused = state.paused;
        state.shuffle(root.path());
        assert!(state.automatic);
        assert_ne!(state.scene.family(), manual.family());
        assert_eq!(state.paused, paused, "shuffle leaves pause state alone");
        let shuffled_at = start + Duration::from_secs(500);
        assert_eq!(
            state.deadline(true, shuffled_at),
            Some(shuffled_at + INTERVAL)
        );
    }

    #[test]
    fn remaining_stays_inside_the_interval_across_pause_hide_and_resume() {
        let root = tempfile::tempdir().unwrap();
        let mut state = HomePlayback::open(root.path());
        let mut now = Instant::now();
        for (index, visible) in [true, true, false, true, false, false, true]
            .into_iter()
            .enumerate()
        {
            now += Duration::from_secs(17 * (index as u64 + 1));
            if let Some(deadline) = state.deadline(visible, now) {
                assert!(deadline <= now + INTERVAL);
            }
            assert!(state.remaining <= INTERVAL);
        }
        assert!(
            state.started.is_some(),
            "a final visible poll runs the clock"
        );
    }

    #[test]
    fn missing_preferences_open_with_catalog_fallback_and_healthy_defaults() {
        let root = tempfile::tempdir().unwrap();
        assert!(prefs(root.path()).is_none());
        let playback = HomePlayback::open(root.path());
        assert_catalog_scene(&playback);
        assert!(playback.automatic && !playback.paused && !playback.personal_worlds);
        assert_eq!(playback.remaining, INTERVAL);
        assert!(playback.started.is_none());
        let saved = prefs(root.path()).expect("open writes repaired preferences");
        assert_eq!(saved.last, playback.scene.id());
        assert!(!saved.paused && !saved.personal_worlds);
    }

    #[test]
    fn corrupt_preferences_are_repaired_without_panicking() {
        for corrupt in [
            "",
            "{",
            "null",
            "[1,2,3]",
            "{\"last\": 7, \"paused\": true}",
            "\u{0}\u{1}\u{2}",
        ] {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join(FILE), corrupt).unwrap();
            let playback = HomePlayback::open(root.path());
            assert_catalog_scene(&playback);
            assert!(
                playback.automatic,
                "corrupt state must not disable rotation"
            );
            assert!(!playback.paused);
            assert_eq!(playback.remaining, INTERVAL);
            assert!(
                prefs(root.path()).is_some(),
                "open replaces unreadable preferences: {corrupt:?}"
            );
            assert!(fs::metadata(root.path().join(FILE)).unwrap().len() <= 4096);
        }
    }

    #[test]
    fn unknown_scene_ids_fall_back_to_a_catalog_scene_and_keep_valid_flags() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join(FILE),
            br#"{"last":"not-a-landscape","paused":true,"personal_worlds":true}"#,
        )
        .unwrap();
        let playback = HomePlayback::open(root.path());
        assert_catalog_scene(&playback);
        assert_ne!(playback.scene.id(), "not-a-landscape");
        assert!(playback.paused && playback.personal_worlds);
        let saved = prefs(root.path()).unwrap();
        assert_eq!(saved.last, playback.scene.id());
        assert!(saved.paused && saved.personal_worlds);
    }

    /// The preference reader caps input, so an oversized or padded document is
    /// ignored rather than parsed into playback state.
    #[test]
    fn oversized_preferences_are_rejected_by_the_bounded_read() {
        let root = tempfile::tempdir().unwrap();
        let padding = "x".repeat(8 * 1024);
        let raw = format!(
            "{{\"last\":\"{}\",\"paused\":true,\"padding\":\"{padding}\"}}",
            Landscape::ALL[0].id()
        );
        assert!(raw.len() > 4096);
        fs::write(root.path().join(FILE), &raw).unwrap();
        assert!(prefs(root.path()).is_none());
        let playback = HomePlayback::open(root.path());
        assert!(!playback.paused, "oversized preferences must not apply");
        assert_eq!(playback.remaining, INTERVAL);
        let repaired = fs::metadata(root.path().join(FILE)).unwrap().len();
        assert!(
            repaired <= 4096,
            "repaired preferences stay tiny: {repaired}"
        );
    }

    #[test]
    fn preference_rewrites_stay_small_and_do_not_accumulate() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(FILE);
        let mut state = HomePlayback::open(root.path());
        let first = fs::metadata(&path).unwrap().len();
        assert!(first <= 4096);
        let mut largest = first;
        for (index, scene) in Landscape::ALL.iter().copied().enumerate() {
            state.select(scene, root.path());
            state.set_personal_worlds(index.is_multiple_of(2), root.path());
            state.set_paused(index.is_multiple_of(3), root.path());
            if index.is_multiple_of(2) {
                state.shuffle(root.path());
            }
            let len = fs::metadata(&path).unwrap().len();
            assert!(len <= 4096);
            largest = largest.max(len);
        }
        assert!(
            largest - first <= 64,
            "preference size must not grow with rewrites"
        );
    }

    /// A blocked root must not abort playback; the in-memory state stays usable
    /// and the save diagnostic is the only side effect.
    #[test]
    fn unwritable_root_keeps_playback_usable() {
        let root = tempfile::tempdir().unwrap();
        let blocked = root.path().join("blocked");
        fs::write(&blocked, b"not a directory").unwrap();
        let playback = HomePlayback::open(&blocked);
        assert_catalog_scene(&playback);
        assert!(playback.automatic && !playback.paused);
        assert_eq!(playback.remaining, INTERVAL);
        assert!(playback.started.is_none());
    }

    #[test]
    fn dropping_playback_stops_its_clock_and_persists_selection_and_flags() {
        let root = tempfile::tempdir().unwrap();
        let scene = Landscape::ALL[Landscape::ALL.len() / 2];
        let started = Instant::now();
        {
            let mut state = HomePlayback::open(root.path());
            state.select(scene, root.path());
            state.set_personal_worlds(true, root.path());
            state.set_paused(true, root.path());
            assert_eq!(state.deadline(true, started), None);
            assert!(state.started.is_none());
            assert_eq!(state.deadline(true, started + Duration::from_secs(5)), None);
        }
        let saved = prefs(root.path()).expect("selection is persisted before drop");
        assert_eq!(saved.last, scene.id());
        assert!(saved.paused && saved.personal_worlds);
        let mut reopened = HomePlayback::open(root.path());
        // Reopening rotates to a fresh family rather than restoring the exact
        // saved landscape, so only the stored selection and flags persist.
        assert_ne!(reopened.scene.family(), scene.family());
        assert!(reopened.paused && reopened.personal_worlds);
        assert!(reopened.started.is_none());
        assert_eq!(reopened.remaining, INTERVAL);
        assert_eq!(
            reopened.deadline(true, Instant::now()),
            None,
            "a persisted pause keeps rotation stopped after reopen"
        );
    }

    #[test]
    fn every_shuffle_changes_the_landscape_even_if_a_second_angle_exists() {
        for previous in Landscape::ALL.iter().copied() {
            for seed in 0..14 {
                assert_ne!(
                    Landscape::shuffle(Some(previous), seed).family(),
                    previous.family()
                );
            }
        }
    }

    #[test]
    fn time_hidden_is_excluded_and_manual_selection_stops_shuffle() {
        let root = tempfile::tempdir().unwrap();
        let mut state = HomePlayback::open(root.path());
        let start = Instant::now();
        assert_eq!(state.deadline(true, start), Some(start + INTERVAL));
        assert_eq!(state.deadline(false, start + Duration::from_secs(15)), None);
        let resume = start + Duration::from_secs(900);
        assert_eq!(
            state.deadline(true, resume),
            Some(resume + INTERVAL - Duration::from_secs(15))
        );
        state.select(state.scene, root.path());
        assert_eq!(state.deadline(true, resume), None);
        state.set_paused(true, root.path());
        assert!(HomePlayback::open(root.path()).paused);
    }
}
