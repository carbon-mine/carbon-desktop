// SPDX-License-Identifier: MPL-2.0
//! Session-side evidence for the Library. Only a qualified game-entry observer
//! and a map decoder should feed this store. It is independent of launch choices.

use crate::ServerAddress;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    LocalWorld(String),
    Multiplayer(ServerAddress),
}

/// Confirmed-entry sequence assigned by the observer across an instance's runs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntryKey {
    pub instance: Uuid,
    pub sequence: u64,
    pub destination: Destination,
    pub dimension: String,
}

/// Outcome delivered at the preview boundary. Only an independently confirmed
/// entry carries the observed destination and its order.
#[derive(Debug)]
pub enum EntryObservation {
    ProcessStarted,
    ConnectionAttempted,
    Failed,
    Confirmed { key: EntryKey, display_name: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryUpdate {
    /// The observation did not establish a visit.
    Unchanged,
    /// The confirmed entry was older than or equal to the latest visit.
    Stale,
    /// A new confirmed visit was recorded.
    Recorded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    Complete,
    Partial,
}

/// A drawable is supplied by the qualified decoder. For partial coverage the
/// drawable must preserve the uncovered area as transparent pixels.
pub enum WorldMap<Image> {
    NoCapture,
    Preparing,
    Unsupported,
    Unreadable,
    Drawable { coverage: Coverage, image: Image },
}

pub struct WorldVisit<Image> {
    pub key: EntryKey,
    pub display_name: String,
    pub map: WorldMap<Image>,
    map_revision: Option<u64>,
}

pub struct WorldPreviews<Image> {
    visits: HashMap<Uuid, WorldVisit<Image>>,
}

impl<Image> Default for WorldPreviews<Image> {
    fn default() -> Self {
        Self {
            visits: HashMap::new(),
        }
    }
}

impl<Image> WorldPreviews<Image> {
    /// A missing entry means Carbon has no verified observation in this session.
    pub fn latest(&self, instance: Uuid) -> Option<&WorldVisit<Image>> {
        self.visits.get(&instance)
    }

    /// Consume an observation supplied by the caller. This store does not
    /// independently establish that an entry occurred.
    pub fn observe_entry(&mut self, observation: EntryObservation) -> EntryUpdate {
        match observation {
            EntryObservation::ProcessStarted
            | EntryObservation::ConnectionAttempted
            | EntryObservation::Failed => EntryUpdate::Unchanged,
            EntryObservation::Confirmed { key, display_name } => {
                if self.record_confirmed_entry(key, display_name) {
                    EntryUpdate::Recorded
                } else {
                    EntryUpdate::Stale
                }
            }
        }
    }

    /// An actual world-entry event, including a dimension switch or in-game join.
    /// The supervisor must order all sessions for a given instance on one clock.
    pub fn record_confirmed_entry(&mut self, key: EntryKey, display_name: String) -> bool {
        if self
            .latest(key.instance)
            .is_some_and(|v| v.key.sequence >= key.sequence)
        {
            return false;
        }
        self.visits.insert(
            key.instance,
            WorldVisit {
                key,
                display_name,
                map: WorldMap::NoCapture,
                map_revision: None,
            },
        );
        true
    }

    /// Reserve revision numbers in request order before starting provider work.
    /// A completion for an older visit or an already superseded request is ignored.
    pub fn update_map(&mut self, key: &EntryKey, revision: u64, map: WorldMap<Image>) -> bool {
        let Some(visit) = self.visits.get_mut(&key.instance) else {
            return false;
        };
        if visit.key != *key {
            return false;
        }
        if let Some(last) = visit.map_revision {
            let completes_current_request =
                matches!(visit.map, WorldMap::Preparing) && !matches!(map, WorldMap::Preparing);
            if revision < last || (revision == last && !completes_current_request) {
                return false;
            }
        }
        visit.map_revision = Some(revision);
        visit.map = map;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(instance: Uuid, sequence: u64, dimension: &str) -> EntryKey {
        EntryKey {
            instance,
            sequence,
            destination: Destination::LocalWorld("Forest".into()),
            dimension: dimension.into(),
        }
    }

    #[test]
    fn only_confirmed_observations_replace_the_latest_visit_and_map() {
        let instance = Uuid::new_v4();
        let forest = entry(instance, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::default();
        assert_eq!(
            previews.observe_entry(EntryObservation::Confirmed {
                key: forest.clone(),
                display_name: "Forest".into(),
            }),
            EntryUpdate::Recorded
        );
        assert!(previews.update_map(
            &forest,
            3,
            WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: "forest tiles",
            }
        ));

        for event in [
            EntryObservation::ProcessStarted,
            EntryObservation::ConnectionAttempted,
            EntryObservation::Failed,
        ] {
            assert_eq!(previews.observe_entry(event), EntryUpdate::Unchanged);
            let visit = previews.latest(instance).unwrap();
            assert_eq!(visit.key, forest);
            assert_eq!(visit.display_name, "Forest");
            assert_eq!(visit.map_revision, Some(3));
            assert!(matches!(
                visit.map,
                WorldMap::Drawable {
                    coverage: Coverage::Partial,
                    image: "forest tiles",
                }
            ));
        }

        // Model a later in-game destination change during the already started
        // run. The fixture supplies its own confirmation separately.
        let server = EntryKey {
            destination: Destination::Multiplayer(
                ServerAddress::parse("play.example.org").unwrap(),
            ),
            ..entry(instance, 2, "minecraft:the_nether")
        };
        assert_eq!(
            previews.observe_entry(EntryObservation::Confirmed {
                key: server.clone(),
                display_name: "Lantern Bay".into(),
            }),
            EntryUpdate::Recorded
        );
        assert!(!previews.update_map(&forest, 4, WorldMap::Unreadable));
        for late in [forest, server.clone()] {
            assert_eq!(
                previews.observe_entry(EntryObservation::Confirmed {
                    key: late,
                    display_name: "Stale observation".into(),
                }),
                EntryUpdate::Stale
            );
        }
        let visit = previews.latest(instance).unwrap();
        assert_eq!(visit.key, server);
        assert_eq!(visit.display_name, "Lantern Bay");
        assert_eq!(visit.map_revision, None);
        assert!(matches!(visit.map, WorldMap::NoCapture));
    }

    #[test]
    fn captures_and_passive_target_inventory_are_not_entry_evidence() {
        let folder = tempfile::tempdir().unwrap();
        let instance = crate::change(
            folder.path(),
            crate::ProfileAction::Create {
                name: "Map review".into(),
                version: crate::VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )
        .unwrap()[0]
            .id;
        let key = entry(instance, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::default();
        assert!(!previews.update_map(
            &key,
            1,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: "fixture pixels",
            }
        ));
        let saves = folder
            .path()
            .join("instances-v1")
            .join(instance.to_string())
            .join("game/saves/Forest");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("level.dat"), b"fixture").unwrap();
        let inventory = crate::instance_targets(folder.path(), instance).unwrap();
        assert_eq!(inventory.worlds.len(), 1);
        let selected = crate::change_instance_targets(
            folder.path(),
            instance,
            inventory.revision,
            crate::TargetAction::Select(Some(inventory.worlds[0].key.clone())),
        )
        .unwrap();
        assert!(selected.selected.is_some());
        assert!(previews.latest(instance).is_none());
    }

    #[test]
    fn scopes_worlds_dimensions_and_server_joins_independently() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let mut previews = WorldPreviews::<()>::default();
        let first = entry(a, 1, "minecraft:overworld");
        let second = entry(a, 2, "minecraft:the_nether");
        let neighbor = entry(b, 1, "minecraft:overworld");
        for key in [&first, &neighbor, &second] {
            assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));
        }
        assert!(!previews.update_map(
            &first,
            9,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: ()
            }
        ));
        let server = EntryKey {
            destination: Destination::Multiplayer(
                ServerAddress::parse("play.example.org").unwrap(),
            ),
            ..entry(a, 3, "minecraft:overworld")
        };
        assert!(previews.record_confirmed_entry(server.clone(), "Lantern Bay".into()));
        assert!(!previews.record_confirmed_entry(second, "Old save".into()));
        assert_eq!(previews.latest(a).unwrap().key, server);
        assert_eq!(previews.latest(b).unwrap().key, neighbor);
    }

    #[test]
    fn an_old_provider_response_cannot_overwrite_a_newer_request_or_visit() {
        let a = Uuid::new_v4();
        let key = entry(a, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::default();
        assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));
        assert!(previews.update_map(&key, 1, WorldMap::Preparing));
        assert!(previews.update_map(&key, 2, WorldMap::Preparing));
        assert!(!previews.update_map(&key, 1, WorldMap::Unreadable));
        assert!(previews.update_map(
            &key,
            2,
            WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: 7
            }
        ));
        assert!(!previews.update_map(&key, 2, WorldMap::NoCapture));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: 7
            }
        ));
        let next = entry(a, 2, "minecraft:overworld");
        assert!(previews.record_confirmed_entry(next.clone(), "Forest".into()));
        assert!(!previews.update_map(
            &key,
            3,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: 8
            }
        ));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::NoCapture
        ));
        assert!(previews.update_map(&next, 1, WorldMap::Unsupported));
        assert_eq!(previews.latest(a).unwrap().display_name, "Forest");
    }

    #[test]
    fn a_reserved_revision_only_completes_one_pending_preparing_request() {
        let instance = Uuid::new_v4();
        let key = entry(instance, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::<u8>::default();
        // A completion with no confirmed visit cannot create one.
        assert!(!previews.update_map(&key, 1, WorldMap::Preparing));
        assert!(previews.latest(instance).is_none());
        assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));

        assert!(previews.update_map(&key, 1, WorldMap::Preparing));
        // The same revision cannot start a second request or replace a result.
        assert!(!previews.update_map(&key, 1, WorldMap::Preparing));
        assert!(previews.update_map(
            &key,
            1,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: 3
            }
        ));
        assert!(!previews.update_map(&key, 1, WorldMap::Unreadable));
        // A stale completion after a newer reservation is dropped.
        assert!(previews.update_map(&key, 2, WorldMap::Preparing));
        assert!(!previews.update_map(&key, 1, WorldMap::NoCapture));
        assert_eq!(previews.latest(instance).unwrap().map_revision, Some(2));
        assert!(previews.update_map(&key, 3, WorldMap::Unreadable));
        assert_eq!(previews.latest(instance).unwrap().map_revision, Some(3));
    }

    #[test]
    fn visits_order_per_instance_across_dimensions_and_destinations() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let mut previews = WorldPreviews::<()>::default();
        let overworld = entry(a, 1, "minecraft:overworld");
        assert!(previews.record_confirmed_entry(overworld.clone(), "Forest".into()));
        assert!(previews.update_map(&overworld, 1, WorldMap::Unsupported));

        // Equal or older evidence for the same instance changes nothing.
        assert!(!previews.record_confirmed_entry(overworld.clone(), "Renamed".into()));
        assert!(
            !previews.record_confirmed_entry(entry(a, 0, "minecraft:the_nether"), "Older".into())
        );
        assert_eq!(previews.latest(a).unwrap().display_name, "Forest");
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::Unsupported
        ));

        // A dimension switch is a new visit and supersedes the old key.
        let nether = entry(a, 2, "minecraft:the_nether");
        assert!(previews.record_confirmed_entry(nether.clone(), "Forest".into()));
        assert!(!previews.update_map(&overworld, 100, WorldMap::NoCapture));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::NoCapture
        ));
        assert_eq!(
            previews.latest(a).unwrap().key.dimension,
            "minecraft:the_nether"
        );

        let neighbor = entry(b, 1, "minecraft:overworld");
        assert!(previews.record_confirmed_entry(neighbor.clone(), "Neighbor".into()));
        let address = ServerAddress::parse("play.example.org").unwrap();
        let server = EntryKey {
            destination: Destination::Multiplayer(address.clone()),
            ..entry(a, 3, "minecraft:overworld")
        };
        assert!(previews.record_confirmed_entry(server.clone(), "Lantern Bay".into()));
        assert_eq!(
            previews.latest(a).unwrap().key.destination,
            Destination::Multiplayer(address)
        );
        assert_eq!(previews.latest(b).unwrap().key, neighbor);
        assert!(!previews.update_map(&nether, 3, WorldMap::NoCapture));

        // A later visit in one instance leaves the other instance untouched.
        let neighbor_two = entry(b, 2, "minecraft:overworld");
        assert!(previews.record_confirmed_entry(neighbor_two.clone(), "Neighbor two".into()));
        assert_eq!(previews.latest(a).unwrap().key, server);
        assert_eq!(previews.latest(b).unwrap().key, neighbor_two);
        assert!(previews.update_map(&neighbor_two, 1, WorldMap::Unreadable));
    }

    #[test]
    fn map_requests_never_create_or_resurrect_a_visit() {
        let unknown = Uuid::new_v4();
        let mut previews = WorldPreviews::<u8>::default();
        let key = entry(unknown, 1, "minecraft:overworld");
        assert!(!previews.update_map(&key, 0, WorldMap::Preparing));
        assert!(!previews.update_map(
            &key,
            7,
            WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: 1
            }
        ));
        assert!(previews.latest(unknown).is_none());

        assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));
        assert!(previews.update_map(&key, 4, WorldMap::Preparing));
        let newer = entry(unknown, 2, "minecraft:overworld");
        assert!(previews.record_confirmed_entry(newer.clone(), "Forest".into()));
        // An older visit's completion cannot overwrite the newer visit.
        assert!(!previews.update_map(&key, 5, WorldMap::Unreadable));
        assert!(matches!(
            previews.latest(unknown).unwrap().map,
            WorldMap::NoCapture
        ));
        assert!(previews.update_map(&newer, 1, WorldMap::Unsupported));
        assert!(matches!(
            previews.latest(unknown).unwrap().map,
            WorldMap::Unsupported
        ));
    }

    #[test]
    fn entry_sequence_is_strict_and_a_stale_entry_cannot_change_the_visit() {
        let a = Uuid::new_v4();
        let first = entry(a, 4, "minecraft:overworld");
        let mut previews = WorldPreviews::<()>::default();
        assert!(previews.record_confirmed_entry(first.clone(), "Forest".into()));
        assert!(previews.update_map(&first, 2, WorldMap::Preparing));

        let same_sequence = EntryKey {
            dimension: "minecraft:the_end".into(),
            ..first.clone()
        };
        assert!(!previews.record_confirmed_entry(same_sequence, "End".into()));
        let multiplayer = EntryKey {
            destination: Destination::Multiplayer(
                ServerAddress::parse("play.example.org").unwrap(),
            ),
            ..first.clone()
        };
        assert!(!previews.record_confirmed_entry(multiplayer, "Lantern Bay".into()));
        assert!(
            !previews.record_confirmed_entry(entry(a, 3, "minecraft:the_nether"), "Older".into())
        );

        let latest = previews.latest(a).unwrap();
        assert_eq!(latest.key, first);
        assert_eq!(latest.display_name, "Forest");
        assert!(matches!(latest.map, WorldMap::Preparing));

        // Rejected entries must not reset the revision checkpoint: the request
        // that was already in flight at revision 2 can still complete.
        assert!(previews.update_map(&first, 2, WorldMap::Unreadable));
    }

    #[test]
    fn a_provider_response_must_match_every_field_of_the_visit_key() {
        let a = Uuid::new_v4();
        let key = entry(a, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::default();
        assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));

        let other_dimension = EntryKey {
            dimension: "minecraft:the_nether".into(),
            ..key.clone()
        };
        let other_world = EntryKey {
            destination: Destination::LocalWorld("Meadow".into()),
            ..key.clone()
        };
        let other_server = EntryKey {
            destination: Destination::Multiplayer(
                ServerAddress::parse("play.example.org").unwrap(),
            ),
            ..key.clone()
        };
        for stale in [&other_dimension, &other_world, &other_server] {
            assert!(!previews.update_map(stale, 1, WorldMap::Unsupported));
        }
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::NoCapture
        ));

        let unknown = entry(Uuid::new_v4(), 1, "minecraft:overworld");
        assert!(!previews.update_map(&unknown, 1, WorldMap::Unsupported));
        assert!(previews.latest(unknown.instance).is_none());

        assert!(previews.update_map(
            &key,
            1,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: 3
            }
        ));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: 3
            }
        ));
    }

    #[test]
    fn one_revision_completes_at_most_one_preparing_request() {
        let a = Uuid::new_v4();
        let key = entry(a, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::<()>::default();
        assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));

        assert!(previews.update_map(&key, 7, WorldMap::Preparing));
        assert!(!previews.update_map(&key, 7, WorldMap::Preparing));
        assert!(previews.update_map(&key, 7, WorldMap::Unsupported));
        assert!(!previews.update_map(&key, 7, WorldMap::NoCapture));
        assert!(!previews.update_map(&key, 7, WorldMap::Preparing));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::Unsupported
        ));

        assert!(previews.update_map(&key, 8, WorldMap::Preparing));
        assert!(!previews.update_map(&key, 7, WorldMap::Unreadable));
        assert!(!previews.update_map(&key, 8, WorldMap::Preparing));
        assert!(previews.update_map(&key, 8, WorldMap::NoCapture));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::NoCapture
        ));
    }

    #[test]
    fn the_first_response_for_a_visit_needs_no_preparing_request() {
        let a = Uuid::new_v4();
        let key = entry(a, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::default();
        assert!(previews.record_confirmed_entry(key.clone(), "Forest".into()));

        assert!(previews.update_map(&key, 0, WorldMap::Unreadable));
        assert!(!previews.update_map(&key, 0, WorldMap::NoCapture));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::Unreadable
        ));

        assert!(previews.update_map(
            &key,
            1,
            WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: 1
            }
        ));
        assert!(!previews.update_map(&key, 0, WorldMap::NoCapture));
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: 1
            }
        ));
    }

    #[test]
    fn revisions_are_scoped_per_instance_and_restart_after_a_new_visit() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let a_key = entry(a, 1, "minecraft:overworld");
        let b_key = entry(b, 1, "minecraft:overworld");
        let mut previews = WorldPreviews::default();
        assert!(previews.record_confirmed_entry(a_key.clone(), "Forest".into()));
        assert!(previews.record_confirmed_entry(b_key.clone(), "Lantern Bay".into()));

        assert!(previews.update_map(&a_key, 5, WorldMap::Preparing));
        assert!(previews.update_map(
            &b_key,
            5,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: 2
            }
        ));
        assert!(previews.update_map(&a_key, 5, WorldMap::NoCapture));
        assert!(!previews.update_map(&a_key, 4, WorldMap::Unreadable));

        let next = entry(a, 2, "minecraft:the_nether");
        assert!(previews.record_confirmed_entry(next.clone(), "Forest".into()));
        assert!(previews.update_map(&next, 1, WorldMap::Unsupported));
        assert!(!previews.update_map(&next, 1, WorldMap::Preparing));
        assert!(!previews.update_map(&a_key, 6, WorldMap::Unreadable));
        assert!(previews.update_map(&next, 2, WorldMap::Preparing));

        assert_eq!(previews.latest(a).unwrap().key, next);
        assert!(matches!(
            previews.latest(a).unwrap().map,
            WorldMap::Preparing
        ));
        assert_eq!(previews.latest(b).unwrap().key, b_key);
        assert!(matches!(
            previews.latest(b).unwrap().map,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: 2
            }
        ));
    }
}
