// SPDX-License-Identifier: MPL-2.0
//! CDESK-46: qualify one same-volume directory move between owned parents.
//! Source and stage are independently seeded synthetic trees. The journal is
//! a canary only. This tests neither a copy service nor admission or recovery.

use super::journal_publication::{create_record, read_record};
use cap_fs_ext::{DirExt, MetadataExt};
use cap_std::fs::Dir;

const JOURNAL: &str = "world-copy.intent";
const INTENT: &[u8] = b"synthetic pending world copy";
pub(super) const STAGE: &str = ".world-stage-1";
pub(super) const WORLD: &str = "Riverside";
type Id = (u64, u64);

fn create(parent: &Dir, name: &str) -> Dir {
    parent.create_dir(name).unwrap();
    parent.open_dir_nofollow(name).unwrap()
}

fn id(dir: &Dir) -> Id {
    let meta = dir.dir_metadata().unwrap();
    assert_ne!(meta.ino(), 0);
    (meta.dev(), meta.ino())
}

fn absent(parent: &Dir, name: &str) {
    assert_eq!(
        parent.symlink_metadata(name).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

fn entries(dir: &Dir) -> Vec<String> {
    let mut names: Vec<_> = dir
        .entries()
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn seed_world(parent: &Dir, leaf: &str) {
    let world = create(parent, leaf);
    create_record(&world, "level.dat", b"synthetic level").unwrap();
    let region = create(&world, "region");
    create_record(&region, "r.0.0.mca", b"synthetic terrain").unwrap();
}

// Check exact contents as well as identities. Return no open descendant
// handles that could independently prevent the Windows rename.
fn snapshot(parent: &Dir, leaf: &str) -> [Id; 4] {
    let world = parent.open_dir_nofollow(leaf).unwrap();
    assert_eq!(entries(&world), ["level.dat", "region"]);
    let region = world.open_dir_nofollow("region").unwrap();
    assert_eq!(entries(&region), ["r.0.0.mca"]);
    [
        id(&world),
        read_record(&world, "level.dat", b"synthetic level"),
        id(&region),
        read_record(&region, "r.0.0.mca", b"synthetic terrain"),
    ]
}

#[derive(Clone, Copy, Debug)]
enum Case {
    Vacant,
    EmptyDirectory,
    PopulatedDirectory,
    File,
}

impl Case {
    fn occupant(self, saves: &Dir) -> Vec<Id> {
        match self {
            Self::Vacant => {
                absent(saves, WORLD);
                Vec::new()
            }
            Self::File => vec![read_record(saves, WORLD, b"other file")],
            Self::EmptyDirectory | Self::PopulatedDirectory => {
                let dir = saves.open_dir_nofollow(WORLD).unwrap();
                if matches!(self, Self::EmptyDirectory) {
                    assert!(entries(&dir).is_empty());
                    vec![id(&dir)]
                } else {
                    assert_eq!(entries(&dir), ["level.dat"]);
                    vec![id(&dir), read_record(&dir, "level.dat", b"other level")]
                }
            }
        }
    }
}

fn exercise(case: Case) {
    eprintln!("Synthetic world publication with {case:?} destination");
    let temp = tempfile::tempdir().unwrap();
    let root = Dir::open_ambient_dir(temp.path(), cap_std::ambient_authority()).unwrap();
    let source = create(&root, "source-saves");
    seed_world(&source, WORLD);
    let original = snapshot(&source, WORLD);
    let instance = create(&root, "destination-instance");
    let game = create(&instance, "game");
    let saves = create(&game, "saves");
    let sibling = create_record(&saves, "sibling", b"untouched").unwrap();
    absent(&saves, WORLD);
    let journal = create_record(&instance, JOURNAL, INTENT).unwrap();
    seed_world(&instance, STAGE);
    let staged = snapshot(&instance, STAGE);
    assert_eq!(staged[0].0, id(&saves).0);
    for identity in staged {
        assert!(!original.contains(&identity));
    }

    // Install the competitor after the final absence observation. In
    // particular, ordinary POSIX rename can replace an empty directory.
    absent(&saves, WORLD);
    match case {
        Case::Vacant => {}
        Case::EmptyDirectory => saves.create_dir(WORLD).unwrap(),
        Case::PopulatedDirectory => {
            let dir = create(&saves, WORLD);
            create_record(&dir, "level.dat", b"other level").unwrap();
        }
        Case::File => {
            create_record(&saves, WORLD, b"other file").unwrap();
        }
    }
    let before = case.occupant(&saves);

    // Only this fixture can change the Unix stage name. No replacement,
    // path-based retry or cross-device fallback is permitted.
    #[cfg(unix)]
    let moved = super::unix_no_replace::publish_destination(&instance, STAGE, &saves, WORLD);
    #[cfg(windows)]
    let moved = super::windows_no_replace::move_world_no_replace(&instance, &saves, staged[0]);

    assert_eq!(snapshot(&source, WORLD), original);
    assert_eq!(read_record(&instance, JOURNAL, INTENT), journal);
    assert_eq!(read_record(&saves, "sibling", b"untouched"), sibling);
    if moved.is_err() {
        assert_eq!(snapshot(&instance, STAGE), staged);
        assert_eq!(case.occupant(&saves), before);
    }
    if matches!(case, Case::Vacant) {
        moved.expect("directory no-replace unavailable on this filesystem");
        absent(&instance, STAGE);
        assert_eq!(snapshot(&saves, WORLD), staged);
    } else {
        #[cfg(unix)]
        let occupied = rustix::io::Errno::EXIST;
        #[cfg(windows)]
        let occupied = windows_sys::Win32::Foundation::STATUS_OBJECT_NAME_COLLISION;
        assert_eq!(moved, Err(occupied), "{case:?}");
    }
    assert_eq!(entries(&saves), [WORLD, "sibling"]);
}

#[test]
fn publishes_a_staged_directory_and_preserves_late_occupants() {
    fn checks() {
        for case in [
            Case::Vacant,
            Case::EmptyDirectory,
            Case::PopulatedDirectory,
            Case::File,
        ] {
            exercise(case);
        }
    }
    #[cfg(windows)]
    super::windows_no_replace::in_disposable_cwd(
        "world_copy_publication::publishes_a_staged_directory_and_preserves_late_occupants",
        checks,
    );
    #[cfg(unix)]
    checks();
}
