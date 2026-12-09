// SPDX-License-Identifier: MPL-2.0
use super::{
    Launcher, Surface,
    home_playback::HomePlayback,
    scenery::{Landscape, PlaybackState, SceneView, SuspendReason, blur_backdrop},
};
use carbon_profiles::world_preview::{Destination, EntryKey, WorldMap, WorldVisit};
use gpui::{Context, Entity, ImageId, RenderImage, Task, Window, prelude::*};
use std::{path::Path, sync::Arc, time::Instant};

pub(super) struct HomeArtwork {
    pub(super) playback: HomePlayback,
    pub(super) view: Entity<SceneView>,
    pub(super) world: Option<EntryKey>,
    pub(super) world_blurred: Option<(ImageId, Arc<RenderImage>)>,
    applied: (Landscape, PlaybackState),
    minimized: bool,
    rotation: Option<(Instant, Task<()>)>,
}

impl HomeArtwork {
    pub(super) fn new(
        root: &Path,
        home_visible: bool,
        reduced_motion: bool,
        window: &Window,
        cx: &mut Context<Launcher>,
    ) -> Self {
        let playback = HomePlayback::open(root);
        let scale = window.scale_factor();
        let viewport = window.viewport_size();
        let initial_px =
            target_pixels(f32::from(viewport.width), f32::from(viewport.height), scale);
        let minimized = window_minimized(window);
        let initial_state =
            initial_playback_state(home_visible, reduced_motion, minimized, playback.paused);
        let view = cx.new(|cx| SceneView::new(playback.scene, initial_px, initial_state, cx));
        Self {
            view,
            world: None,
            world_blurred: None,
            applied: (playback.scene, initial_state),
            playback,
            minimized,
            rotation: None,
        }
    }

    fn apply(
        &mut self,
        scene: Landscape,
        state: PlaybackState,
        viewport: Option<(u32, u32)>,
        cx: &mut Context<Launcher>,
    ) {
        let Some(update) = artwork_update(self.applied, scene, state) else {
            return;
        };
        self.view.update(cx, |view, cx| {
            if let Some(viewport) = viewport {
                view.set_viewport(viewport);
            }
            // A rotation that lands on a suspension must schedule the new
            // landscape under its final state, not start and cancel a decode.
            if update.landscape && update.playback {
                view.set_landscape_and_playback(scene, state, cx);
            } else if update.landscape {
                view.set_landscape(scene, cx);
            } else if update.playback {
                view.set_playback(state, cx);
            }
        });
        self.applied = (scene, state);
    }
}

impl Launcher {
    pub(super) fn home_world_choices(&self) -> Vec<(EntryKey, String)> {
        if !self.artwork.playback.personal_worlds {
            return Vec::new();
        }
        self.profiles
            .iter()
            .filter_map(|profile| {
                let visit = self.world_previews.latest(profile.id)?;
                if !drawable_local_world(&visit.key, &visit.map) {
                    return None;
                }
                Some((
                    visit.key.clone(),
                    format!(
                        "{} · {} · {}",
                        profile.name, visit.display_name, visit.key.dimension
                    ),
                ))
            })
            .collect()
    }

    pub(super) fn home_world_image(&self) -> Option<std::sync::Arc<gpui::RenderImage>> {
        if !self.artwork.playback.personal_worlds {
            return None;
        }
        let key = self.artwork.world.as_ref()?;
        let visit = self.world_previews.latest(key.instance)?;
        world_visit_image(key, visit)
    }

    pub(super) fn rotate_home_scene(&mut self) {
        let worlds = self
            .home_world_choices()
            .into_iter()
            .filter(|(key, _)| Some(key) != self.artwork.world.as_ref())
            .collect::<Vec<_>>();
        let seed = uuid::Uuid::new_v4().as_u128();
        self.artwork.world = rotation_choice(seed, Landscape::ALL.len(), worlds.len())
            .and_then(|choice| worlds.get(choice))
            .map(|(key, _)| key.clone());
        self.artwork.playback.shuffle(&self.root.path);
    }

    pub(super) fn live_blur_source(&self) -> (Option<Arc<RenderImage>>, Entity<SceneView>) {
        let world_blur = live_blur(
            self.home_world_image().as_ref(),
            self.artwork.world_blurred.as_ref(),
        );
        (world_blur, self.artwork.view.clone())
    }

    pub(super) fn sync_home_artwork(
        &mut self,
        home_visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let popup = self.popup.is_some();
        let reduced = self.reduced_motion();
        let minimized = window_minimized(window);
        self.artwork.minimized = minimized;
        let active = playback_active(home_visible, popup, reduced, minimized);
        let now = Instant::now();
        let mut deadline = self.artwork.playback.deadline(active, now);
        if deadline_due(deadline, now) {
            self.rotate_home_scene();
            deadline = self.artwork.playback.deadline(active, now);
        }
        let world_image = self.home_world_image();
        if !keep_world(self.artwork.world.is_some(), world_image.is_some()) {
            self.artwork.world = None;
        }
        match world_image {
            Some(image) => {
                if self
                    .artwork
                    .world_blurred
                    .as_ref()
                    .is_none_or(|(id, _)| *id != image.id)
                    && let Some(blurred) = blur_backdrop(&image)
                    && let Some((_, old)) = self.artwork.world_blurred.replace((image.id, blurred))
                {
                    cx.defer(move |app| app.drop_image(old, None));
                }
            }
            None => {
                if let Some((_, old)) = self.artwork.world_blurred.take() {
                    cx.defer(move |app| app.drop_image(old, None));
                }
            }
        }
        let art = &mut self.artwork;
        let scene = art.playback.scene;
        let state = home_playback_state(
            home_visible,
            popup,
            reduced,
            minimized,
            art.playback.paused,
            art.world.is_some(),
        );
        let viewport = window.viewport_size();
        let scale = window.scale_factor();
        let target_px = target_pixels(f32::from(viewport.width), f32::from(viewport.height), scale);
        art.apply(scene, state, Some(target_px), cx);
        if art.rotation.as_ref().map(|(due, _)| *due) != deadline {
            art.rotation = deadline.map(|due| {
                let timer = cx
                    .background_executor()
                    .timer(due.saturating_duration_since(now));
                (
                    due,
                    cx.spawn(async move |this, cx| {
                        timer.await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }),
                )
            });
        }
    }

    /// Apply the current named lifecycle state without waiting for a paint.
    /// Native minimize notifications and explicit pause/surface changes use
    /// this path so an in-flight decode is retired at the interaction.
    pub(super) fn apply_home_playback_state(&mut self, cx: &mut Context<Self>) {
        let state = home_playback_state(
            self.surface == Surface::Home,
            self.popup.is_some(),
            self.reduced_motion(),
            self.artwork.minimized,
            self.artwork.playback.paused,
            self.artwork.world.is_some(),
        );
        let art = &mut self.artwork;
        let scene = art.playback.scene;
        art.apply(scene, state, None, cx);
    }

    /// Windows reports a native minimize after GPUI has already skipped its
    /// resize callback and stopped requesting frames. Update the lifecycle
    /// immediately, then let the next paint reconcile any missed transition.
    #[cfg(windows)]
    pub(super) fn set_home_minimized(&mut self, minimized: bool, cx: &mut Context<Self>) -> bool {
        if self.artwork.minimized == minimized {
            return false;
        }
        self.artwork.minimized = minimized;
        if minimized {
            // GPUI stops painting while minimized, so settle the rotation
            // budget here as well as suspending the decoder.
            let _ = self.artwork.playback.deadline(false, Instant::now());
            self.artwork.rotation = None;
        }
        self.apply_home_playback_state(cx);
        cx.notify();
        true
    }
}

/// Pixel extent handed to the scene decoder. Negative, NaN and zero scales
/// collapse to zero rather than wrapping, and oversized values saturate.
fn target_pixels(width: f32, height: f32, scale: f32) -> (u32, u32) {
    (
        (width * scale).round().max(0.) as u32,
        (height * scale).round().max(0.) as u32,
    )
}

/// The launch state matches the first paint so Home can start its poster
/// immediately, while a Library start waits until Home becomes visible. It
/// reuses the runtime derivation so reduced motion and minimize precedence
/// cannot diverge before the first frame.
fn initial_playback_state(
    home_visible: bool,
    reduced_motion: bool,
    minimized: bool,
    paused: bool,
) -> PlaybackState {
    home_playback_state(
        home_visible,
        false,
        reduced_motion,
        minimized,
        paused,
        false,
    )
}

/// Only bundled scenery animates. Every other reason is named so the view can
/// retire its reader immediately and tests can distinguish the transitions.
fn home_playback_state(
    home_visible: bool,
    popup: bool,
    reduced_motion: bool,
    minimized: bool,
    paused: bool,
    world_selected: bool,
) -> PlaybackState {
    if !home_visible {
        return PlaybackState::Suspended(SuspendReason::Hidden);
    }
    if minimized {
        return PlaybackState::Suspended(SuspendReason::Minimized);
    }
    if popup {
        return PlaybackState::Suspended(SuspendReason::Popup);
    }
    if reduced_motion {
        return PlaybackState::Suspended(SuspendReason::ReducedMotion);
    }
    if paused {
        return PlaybackState::Suspended(SuspendReason::Paused);
    }
    if world_selected {
        return PlaybackState::Suspended(SuspendReason::PersonalWorld);
    }
    PlaybackState::Playing
}

/// A selected personal world remains valid only while its artwork is present.
fn keep_world(world_selected: bool, image_available: bool) -> bool {
    world_selected && image_available
}

/// Personal worlds are only offered when the current visit is a local world
/// with a drawable map. Multiplayer visits and undecodable maps fall back to
/// bundled scenery.
fn drawable_local_world<Image>(key: &EntryKey, map: &WorldMap<Image>) -> bool {
    matches!(key.destination, Destination::LocalWorld(_))
        && matches!(map, WorldMap::Drawable { .. })
}

/// Reject a preview that no longer matches the selected entry, including a
/// newer sequence, before exposing its pixels.
fn world_visit_image<Image: Clone>(key: &EntryKey, visit: &WorldVisit<Image>) -> Option<Image> {
    if &visit.key != key {
        return None;
    }
    match &visit.map {
        WorldMap::Drawable { image, .. } => Some(image.clone()),
        _ => None,
    }
}

/// A blurred backdrop belongs to exactly one world image; a mismatched cache
/// entry must not leak into the next selection.
fn live_blur(
    world: Option<&Arc<RenderImage>>,
    cached: Option<&(ImageId, Arc<RenderImage>)>,
) -> Option<Arc<RenderImage>> {
    let world = world?;
    let (id, blurred) = cached?;
    (*id == world.id).then(|| blurred.clone())
}

/// Which parts of the scene view must be updated for the new artwork state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ArtworkUpdate {
    landscape: bool,
    playback: bool,
}

/// Idempotent view transition. `None` means the view already paints exactly
/// this landscape and playback state, so it must not be reset. A change of
/// reason while both states are suspended still retires the old generation.
fn artwork_update(
    applied: (Landscape, PlaybackState),
    scene: Landscape,
    state: PlaybackState,
) -> Option<ArtworkUpdate> {
    if applied == (scene, state) {
        return None;
    }
    Some(ArtworkUpdate {
        landscape: applied.0 != scene,
        playback: applied.1 != state,
    })
}

/// Pick a personal world when the rotation lands in the world portion of the
/// combined catalog. Otherwise the caller shuffles bundled scenery.
fn rotation_choice(seed: u128, landscapes: usize, worlds: usize) -> Option<usize> {
    let total = landscapes.checked_add(worlds)?;
    if total == 0 {
        return None;
    }
    let choice = (seed % total as u128) as usize;
    (choice < worlds).then_some(choice)
}

/// The single cancellable rotation timer fires only once its deadline arrives.
fn deadline_due(deadline: Option<Instant>, now: Instant) -> bool {
    deadline.is_some_and(|due| due <= now)
}

/// A minimised window still reports Home as visible, so stop ambient decode
/// explicitly. An unfocused but visible window keeps playing.
#[cfg(windows)]
fn window_minimized(window: &Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsIconic;
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => unsafe {
            IsIconic(HWND(handle.hwnd.get() as *mut _)).as_bool()
        },
        _ => false,
    }
}

#[cfg(not(windows))]
fn window_minimized(_window: &Window) -> bool {
    false
}

/// Ambient Home playback is intentionally independent of window focus: a
/// visible but unfocused window keeps playing, while a hidden Home, an open
/// popup, reduced motion or a minimised window stops it.
fn playback_active(home_visible: bool, popup: bool, reduced_motion: bool, minimized: bool) -> bool {
    home_visible && !popup && !reduced_motion && !minimized
}

#[cfg(test)]
mod tests {
    use super::{
        ArtworkUpdate, Landscape, PlaybackState, SuspendReason, artwork_update, deadline_due,
        drawable_local_world, home_playback_state, initial_playback_state, keep_world, live_blur,
        playback_active, rotation_choice, target_pixels, world_visit_image,
    };
    use crate::home_playback::HomePlayback;
    use carbon_profiles::{
        ServerAddress,
        world_preview::{Coverage, Destination, EntryKey, WorldMap, WorldPreviews},
    };
    use gpui::RenderImage;
    use std::{
        collections::HashSet,
        sync::Arc,
        time::{Duration, Instant},
    };
    use uuid::Uuid;

    fn entry(instance: Uuid, sequence: u64, dimension: &str, destination: Destination) -> EntryKey {
        EntryKey {
            instance,
            sequence,
            destination,
            dimension: dimension.into(),
        }
    }

    fn local_entry(instance: Uuid, sequence: u64) -> EntryKey {
        entry(
            instance,
            sequence,
            "minecraft:overworld",
            Destination::LocalWorld("Forest".into()),
        )
    }

    #[test]
    fn home_playback_is_active_only_with_visible_unobstructed_motion() {
        let cases = [
            ((false, false, false, false), false),
            ((false, false, false, true), false),
            ((false, false, true, false), false),
            ((false, false, true, true), false),
            ((false, true, false, false), false),
            ((false, true, false, true), false),
            ((false, true, true, false), false),
            ((false, true, true, true), false),
            ((true, false, false, false), true),
            ((true, false, false, true), false),
            ((true, false, true, false), false),
            ((true, false, true, true), false),
            ((true, true, false, false), false),
            ((true, true, false, true), false),
            ((true, true, true, false), false),
            ((true, true, true, true), false),
        ];
        for ((home_visible, popup, reduced_motion, minimized), expected) in cases {
            assert_eq!(
                playback_active(home_visible, popup, reduced_motion, minimized),
                expected,
                "visible={home_visible} popup={popup} reduced_motion={reduced_motion} minimized={minimized}"
            );
        }
    }

    #[test]
    fn hidden_popup_reduced_motion_and_pause_stop_the_rotation_clock() {
        let root = tempfile::tempdir().unwrap();
        let mut playback = HomePlayback::open(root.path());
        assert!(!playback.paused);
        let start = Instant::now();
        let first = playback
            .deadline(playback_active(true, false, false, false), start)
            .expect("clear Home starts the rotation clock");
        let interval = first.saturating_duration_since(start);
        assert!(!interval.is_zero());

        let blocked_at = start + Duration::from_secs(30);
        for active in [
            playback_active(false, false, false, false),
            playback_active(true, true, false, false),
            playback_active(true, false, true, false),
            playback_active(true, false, false, true),
        ] {
            assert!(!active);
            assert_eq!(playback.deadline(active, blocked_at), None);
        }

        // Hidden time is excluded rather than charged against the interval.
        assert_eq!(
            playback.deadline(playback_active(true, false, false, false), blocked_at),
            Some(first)
        );

        playback.set_paused(true, root.path());
        assert_eq!(playback.deadline(true, blocked_at), None);

        playback.set_paused(false, root.path());
        let selected = Landscape::shuffle(Some(playback.scene), 3);
        playback.select(selected, root.path());
        assert!(!playback.automatic);
        assert_eq!(playback.deadline(true, blocked_at), None);

        playback.shuffle(root.path());
        assert!(playback.automatic);
        assert_eq!(
            playback.deadline(true, blocked_at),
            Some(blocked_at + interval)
        );
    }

    #[test]
    fn artwork_pixel_size_rounds_scales_and_clamps_to_bounds() {
        assert_eq!(target_pixels(1280., 720., 1.), (1280, 720));
        assert_eq!(target_pixels(1280., 720., 1.5), (1920, 1080));
        assert_eq!(target_pixels(800.4, 600.6, 1.), (800, 601));
        assert_eq!(target_pixels(800.5, 600.5, 1.), (801, 601));
        assert_eq!(target_pixels(-10., 100., 1.), (0, 100));
        assert_eq!(target_pixels(100., 100., 0.), (0, 0));
        assert_eq!(target_pixels(100., 100., -2.), (0, 0));
        assert_eq!(target_pixels(0., 0., 2.), (0, 0));
        assert_eq!(target_pixels(f32::NAN, 10., 1.), (0, 10));
        assert_eq!(target_pixels(f32::INFINITY, 10., 1.), (u32::MAX, 10));
    }

    #[test]
    fn every_home_suspension_has_a_named_reason_and_playback_resumes_when_clear() {
        use PlaybackState::{Playing, Suspended};
        use SuspendReason::*;

        assert_eq!(
            home_playback_state(true, false, false, false, false, false),
            Playing
        );
        assert_eq!(
            home_playback_state(false, false, false, false, false, false),
            Suspended(Hidden)
        );
        assert_eq!(
            home_playback_state(true, false, false, true, false, false),
            Suspended(Minimized)
        );
        assert_eq!(
            home_playback_state(true, true, false, false, false, false),
            Suspended(Popup)
        );
        assert_eq!(
            home_playback_state(true, false, true, false, false, false),
            Suspended(ReducedMotion)
        );
        assert_eq!(
            home_playback_state(true, false, false, false, true, false),
            Suspended(Paused)
        );
        assert_eq!(
            home_playback_state(true, false, false, false, false, true),
            Suspended(PersonalWorld)
        );
    }

    #[test]
    fn launch_state_preloads_home_posters_only_when_home_is_visible() {
        assert_eq!(
            initial_playback_state(false, false, false, false),
            PlaybackState::Suspended(SuspendReason::Hidden)
        );
        assert_eq!(
            initial_playback_state(false, false, false, true),
            PlaybackState::Suspended(SuspendReason::Hidden)
        );
        assert_eq!(
            initial_playback_state(true, false, false, false),
            PlaybackState::Playing
        );
        assert_eq!(
            initial_playback_state(true, false, false, true),
            PlaybackState::Suspended(SuspendReason::Paused)
        );
    }

    #[test]
    fn launch_state_respects_reduced_motion_before_the_first_paint() {
        use PlaybackState::Suspended;
        use SuspendReason::*;

        assert_eq!(
            initial_playback_state(true, true, false, false),
            Suspended(ReducedMotion)
        );
        assert_eq!(
            initial_playback_state(true, true, false, true),
            Suspended(ReducedMotion),
            "reduced motion must outrank the stored pause preference"
        );
        assert_eq!(
            initial_playback_state(true, true, true, false),
            Suspended(Minimized)
        );
        assert_eq!(
            initial_playback_state(false, true, true, true),
            Suspended(Hidden)
        );
    }

    #[test]
    fn launch_state_matches_the_runtime_derivation_for_every_flag_combination() {
        for home_visible in [false, true] {
            for reduced_motion in [false, true] {
                for minimized in [false, true] {
                    for paused in [false, true] {
                        assert_eq!(
                            initial_playback_state(home_visible, reduced_motion, minimized, paused),
                            home_playback_state(
                                home_visible,
                                false,
                                reduced_motion,
                                minimized,
                                paused,
                                false
                            ),
                            "visible={home_visible} reduced_motion={reduced_motion} \
                             minimized={minimized} paused={paused}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn suspension_reasons_have_a_stable_precedence() {
        use PlaybackState::Suspended;
        use SuspendReason::*;

        assert_eq!(
            home_playback_state(false, true, true, true, true, true),
            Suspended(Hidden)
        );
        assert_eq!(
            home_playback_state(true, true, true, true, true, true),
            Suspended(Minimized)
        );
        assert_eq!(
            home_playback_state(true, true, true, false, true, true),
            Suspended(Popup)
        );
        assert_eq!(
            home_playback_state(true, false, true, false, true, true),
            Suspended(ReducedMotion)
        );
        assert_eq!(
            home_playback_state(true, false, false, false, true, true),
            Suspended(Paused)
        );
    }

    #[test]
    fn world_selection_is_dropped_as_soon_as_its_artwork_disappears() {
        assert!(keep_world(true, true));
        assert!(!keep_world(true, false));
        assert!(!keep_world(false, true));
        assert!(!keep_world(false, false));
    }

    #[test]
    fn missing_personal_world_falls_back_to_bundled_scenery() {
        let active = playback_active(true, false, false, false);
        let world_available = false;
        let world_selected = keep_world(true, world_available);
        assert!(!world_selected);
        assert_eq!(
            home_playback_state(true, false, false, false, false, world_selected),
            PlaybackState::Playing
        );
        assert_eq!(
            home_playback_state(true, false, false, false, false, true),
            PlaybackState::Suspended(SuspendReason::PersonalWorld),
            "a retained world still pins the view to its still map"
        );
        assert!(active, "rotation stays active while a world covers Home");
    }

    #[test]
    fn view_updates_only_for_actual_landscape_or_playback_changes() {
        let first = Landscape::ALL[0];
        let second = Landscape::ALL
            .iter()
            .copied()
            .find(|scene| *scene != first)
            .expect("catalog has at least two landscapes");
        let playing = PlaybackState::Playing;
        let paused = PlaybackState::Suspended(SuspendReason::Paused);
        let hidden = PlaybackState::Suspended(SuspendReason::Hidden);

        assert_eq!(artwork_update((first, hidden), first, hidden), None);
        assert_eq!(artwork_update((first, playing), first, playing), None);
        assert_eq!(
            artwork_update((first, hidden), second, hidden),
            Some(ArtworkUpdate {
                landscape: true,
                playback: false,
            })
        );
        assert_eq!(
            artwork_update((first, hidden), first, playing),
            Some(ArtworkUpdate {
                landscape: false,
                playback: true,
            })
        );
        assert_eq!(
            artwork_update((first, hidden), second, playing),
            Some(ArtworkUpdate {
                landscape: true,
                playback: true,
            })
        );
        assert_eq!(
            artwork_update((first, playing), second, hidden),
            Some(ArtworkUpdate {
                landscape: true,
                playback: true,
            })
        );
        assert_eq!(
            artwork_update((first, paused), first, hidden),
            Some(ArtworkUpdate {
                landscape: false,
                playback: true,
            }),
            "a reason change must retire the previous decode"
        );
    }

    #[test]
    fn only_drawable_local_worlds_are_offered_as_home_artwork() {
        let local = local_entry(Uuid::nil(), 1);
        assert!(drawable_local_world(
            &local,
            &WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: (),
            }
        ));
        assert!(drawable_local_world(
            &local,
            &WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: (),
            }
        ));
        assert!(!drawable_local_world(&local, &WorldMap::<()>::NoCapture));
        assert!(!drawable_local_world(&local, &WorldMap::<()>::Preparing));
        assert!(!drawable_local_world(&local, &WorldMap::<()>::Unsupported));
        assert!(!drawable_local_world(&local, &WorldMap::<()>::Unreadable));

        let multiplayer = EntryKey {
            destination: Destination::Multiplayer(ServerAddress::parse("127.0.0.1:25565").unwrap()),
            ..local.clone()
        };
        assert!(!drawable_local_world(
            &multiplayer,
            &WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: (),
            }
        ));
    }

    #[test]
    fn personal_world_image_requires_the_exact_visit_and_a_drawable_map() {
        let instance = Uuid::from_u128(7);
        let key = local_entry(instance, 2);
        let mut previews = WorldPreviews::<u8>::default();
        assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));

        let visit = previews.latest(instance).unwrap();
        assert_eq!(world_visit_image(&key, visit), None);

        assert!(previews.update_map(
            &key,
            0,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: 9,
            }
        ));
        assert_eq!(
            world_visit_image(&key, previews.latest(instance).unwrap()),
            Some(9)
        );

        let stale_sequence = EntryKey {
            sequence: 1,
            ..key.clone()
        };
        assert_eq!(
            world_visit_image(&stale_sequence, previews.latest(instance).unwrap()),
            None
        );
        let changed_dimension = EntryKey {
            dimension: "minecraft:the_nether".into(),
            ..key.clone()
        };
        assert_eq!(
            world_visit_image(&changed_dimension, previews.latest(instance).unwrap()),
            None
        );
        let changed_destination = EntryKey {
            destination: Destination::Multiplayer(ServerAddress::parse("127.0.0.1:25565").unwrap()),
            ..key.clone()
        };
        assert_eq!(
            world_visit_image(&changed_destination, previews.latest(instance).unwrap()),
            None
        );

        assert!(previews.update_map(&key, 1, WorldMap::Unreadable));
        assert_eq!(
            world_visit_image(&key, previews.latest(instance).unwrap()),
            None
        );
    }

    #[test]
    fn blur_cache_only_applies_to_the_current_world_image() {
        let image = Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])),
        )]));
        let blurred = Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 9, 9, 255])),
        )]));
        let cached = (image.id, Arc::clone(&blurred));

        assert!(Arc::ptr_eq(
            &live_blur(Some(&image), Some(&cached)).unwrap(),
            &blurred
        ));
        let replacement = Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255])),
        )]));
        assert!(live_blur(Some(&replacement), Some(&cached)).is_none());
        assert!(live_blur(None, Some(&cached)).is_none());
        assert!(live_blur(Some(&image), None).is_none());
    }

    #[test]
    fn rotation_choice_stays_in_bounds_and_falls_back_to_bundled_scenery() {
        assert_eq!(rotation_choice(0, 3, 0), None);
        assert_eq!(rotation_choice(u128::MAX, 3, 0), None);
        assert_eq!(rotation_choice(0, 3, 2), Some(0));
        assert_eq!(rotation_choice(1, 3, 2), Some(1));
        assert_eq!(rotation_choice(2, 3, 2), None);
        assert_eq!(rotation_choice(3, 3, 2), None);
        assert_eq!(rotation_choice(4, 3, 2), None);
        assert_eq!(rotation_choice(5, 3, 2), Some(0));
        assert_eq!(rotation_choice(0, 0, 0), None);
        for seed in 0..64u128 {
            if let Some(index) = rotation_choice(seed, 5, 3) {
                assert!(index < 3);
            }
        }
    }

    #[test]
    fn rotation_fires_only_once_the_shared_deadline_has_arrived() {
        let now = Instant::now();
        assert!(!deadline_due(None, now));
        assert!(!deadline_due(Some(now + Duration::from_millis(1)), now));
        assert!(deadline_due(Some(now), now));
        assert!(deadline_due(Some(now - Duration::from_millis(1)), now));
    }

    #[test]
    fn artwork_scene_rotation_stays_inside_the_catalog_and_changes_family() {
        assert!(Landscape::ALL.len() >= 2);
        let ids: HashSet<_> = Landscape::ALL.iter().map(|scene| scene.id()).collect();
        assert_eq!(ids.len(), Landscape::ALL.len());

        for scene in Landscape::ALL {
            assert_eq!(
                Landscape::from_id(scene.id()).map(Landscape::id),
                Some(scene.id())
            );
            assert!(!scene.name().is_empty());
            assert!(!scene.attribution().is_empty());
            assert!(!scene.source_credit().is_empty());
            assert!(!scene.source_credit().contains("Rendered in "));
        }
        assert!(Landscape::from_id("").is_none());
        assert!(Landscape::from_id("no-such-scene").is_none());

        for previous in Landscape::ALL.iter().copied() {
            let other_family = Landscape::ALL
                .iter()
                .any(|scene| scene.family() != previous.family());
            for seed in 0..(Landscape::ALL.len() as u128 * 3) {
                let next = Landscape::shuffle(Some(previous), seed);
                assert!(ids.contains(next.id()));
                assert!(next != previous);
                if other_family {
                    assert_ne!(next.family(), previous.family(), "seed {seed}");
                }
            }
        }
    }

    #[test]
    fn unknown_or_unreadable_scenery_preferences_fall_back_to_a_catalog_scene() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("home-scenery.json");
        std::fs::write(
            &path,
            r#"{"last":"missing-scene","paused":true,"personal_worlds":true}"#,
        )
        .unwrap();
        let playback = HomePlayback::open(root.path());
        assert!(Landscape::from_id(playback.scene.id()).is_some());
        assert!(playback.paused);
        assert!(playback.personal_worlds);
        assert!(playback.automatic);

        let previous = Landscape::ALL[0];
        std::fs::write(
            &path,
            format!(
                r#"{{"last":"{}","paused":false,"personal_worlds":false}}"#,
                previous.id()
            ),
        )
        .unwrap();
        let playback = HomePlayback::open(root.path());
        assert!(Landscape::from_id(playback.scene.id()).is_some());
        assert!(!playback.paused);
        assert!(!playback.personal_worlds);
        if Landscape::ALL
            .iter()
            .any(|scene| scene.family() != previous.family())
        {
            assert_ne!(playback.scene.family(), previous.family());
        }

        std::fs::write(&path, "{not json").unwrap();
        let playback = HomePlayback::open(root.path());
        assert!(Landscape::from_id(playback.scene.id()).is_some());
        assert!(!playback.paused);
        assert!(!playback.personal_worlds);
    }
}
