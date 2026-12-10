use crate::{
    add_local, inspect, remove, set_enabled, store, verify, ContentCounts, ContentError,
    ContentIndex, ContentSnapshot, ContentSource, ContentState, NoteReason, MAX_ENTRIES,
    MAX_FILE_BYTES, MAX_INDEX_BYTES, MAX_TOTAL_BYTES,
};
use carbon_compat::ContentKind;
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use uuid::Uuid;

const SHA1_ABC: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";
const SHA512_ABC: &str = "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f";

struct Tree {
    _dir: TempDir,
    root: PathBuf,
    id: Uuid,
    instance: PathBuf,
}

fn tree() -> Tree {
    let dir = TempDir::new().unwrap();
    let root = dir.path().to_path_buf();
    let id = Uuid::new_v4();
    let instance = root.join("instances-v1").join(id.to_string());
    fs::create_dir_all(instance.join("game").join("mods")).unwrap();
    Tree {
        _dir: dir,
        root,
        id,
        instance,
    }
}

fn mods(tree: &Tree) -> PathBuf {
    tree.instance.join("game").join("mods")
}

fn disabled(tree: &Tree) -> PathBuf {
    tree.instance.join("content-disabled")
}

fn entry(name: &str, size: u64, enabled: bool) -> Value {
    json!({
        "filename": name,
        "kind": "mod",
        "size": size,
        "sha1": SHA1_ABC,
        "sha512": SHA512_ABC,
        "source": {"kind": "local"},
        "enabled": enabled,
        "pinnedAt": null,
        "installedAt": 0
    })
}

fn entry_kind(name: &str, kind: &str, size: u64, enabled: bool, pinned_at: Option<u64>) -> Value {
    let mut value = entry(name, size, enabled);
    value["kind"] = json!(kind);
    value["pinnedAt"] = json!(pinned_at);
    value
}

fn index_json(entries: Vec<Value>, generation: u64) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format": 1,
        "generation": generation,
        "entries": entries
    }))
    .unwrap()
}

fn write_index(tree: &Tree, entries: Vec<Value>, generation: u64) {
    fs::write(
        tree.instance.join(crate::INDEX_FILE),
        index_json(entries, generation),
    )
    .unwrap();
}

fn row<'a>(snapshot: &'a ContentSnapshot, name: &str) -> &'a crate::ContentRow {
    snapshot
        .entries
        .iter()
        .find(|row| row.filename == name)
        .unwrap_or_else(|| panic!("missing row {name}"))
}

#[test]
fn inspection_scan_limit_does_not_reject_a_committed_install() {
    let tree = tree();
    let mods = mods(&tree);
    for index in 0..MAX_ENTRIES {
        File::create(mods.join(format!("sample-{index}.jar"))).unwrap();
    }
    assert_eq!(
        inspect(&tree.root, tree.id).unwrap().untracked.len(),
        MAX_ENTRIES
    );

    let source = tree.root.join("over-limit.jar");
    fs::write(&source, b"abc").unwrap();
    let installed = add_local(&tree.root, tree.id, 0, &source);

    assert_eq!(fs::read(mods.join("over-limit.jar")).unwrap(), b"abc");
    assert_eq!(
        store::read_index(&tree.instance)
            .unwrap()
            .unwrap()
            .generation(),
        1
    );
    let committed = installed.expect("an install at the inspection boundary must report success");
    assert_eq!(committed.generation, 1);
    assert_eq!(row(&committed, "over-limit.jar").state, ContentState::Ready);
    assert_eq!(committed.untracked.len(), MAX_ENTRIES);
    assert!(matches!(
        inspect(&tree.root, tree.id),
        Err(ContentError::LimitExceeded)
    ));
}

#[test]
fn index_round_trips_local_and_provider_sources() {
    let provider = json!({
        "filename": "Sodium.jar",
        "kind": "mod",
        "size": 3,
        "sha1": SHA1_ABC,
        "sha512": SHA512_ABC,
        "source": {"kind": "provider", "projectId": "AbCd1234", "versionId": "EFgh5678"},
        "enabled": true,
        "pinnedAt": null,
        "installedAt": 0
    });
    let bytes = index_json(vec![entry("Forest.jar", 3, true), provider], 4);
    let index = ContentIndex::parse(&bytes).unwrap();
    assert_eq!(index.generation(), 4);
    assert_eq!(index.entries().len(), 2);
    assert_eq!(index.entries()[0].source(), &ContentSource::Local);
    assert_eq!(index.entries()[1].source().project_id(), Some("AbCd1234"));
    assert_eq!(index.entries()[1].source().version_id(), Some("EFgh5678"));
    let again = ContentIndex::parse(&index.to_bytes().unwrap()).unwrap();
    assert_eq!(again, index);
}

#[test]
fn index_rejects_unknown_and_malformed_fields() {
    let base =
        || serde_json::from_slice::<Value>(&index_json(vec![entry("ok.jar", 3, true)], 1)).unwrap();
    let check = |value: Value| {
        let bytes = value.to_string();
        assert!(
            matches!(
                ContentIndex::parse(bytes.as_bytes()),
                Err(ContentError::IndexInvalid)
            ),
            "{value}"
        );
    };

    let mut value = base();
    value["format"] = json!(2);
    check(value);

    let mut value = base();
    value["entries"][0]["kind"] = json!("texture");
    check(value);

    let mut value = base();
    value["entries"][0]["sha1"] = json!("zz");
    check(value);

    let mut value = base();
    value["entries"][0]["sha512"] = json!("zz");
    check(value);

    let mut value = base();
    value["entries"][0]["source"] = json!({"kind": "mirror"});
    check(value);

    let mut value = base();
    value["entries"][0]["source"] =
        json!({"kind": "provider", "projectId": "short", "versionId": "12345678"});
    check(value);

    let mut value = base();
    value["entries"][0]["source"] =
        json!({"kind": "provider", "projectId": "12345678", "versionId": "short"});
    check(value);

    let mut value = base();
    value["entries"][0]["pinnedAt"] = json!("soon");
    check(value);

    let mut value = base();
    value["extra"] = json!(1);
    check(value);

    let mut value = base();
    value["entries"][0]["extra"] = json!(1);
    check(value);
}

#[test]
fn index_rejects_unsafe_names() {
    for name in [
        "../evil.jar",
        "a/b.jar",
        "a\\b.jar",
        "for\u{00ea}t.jar",
        "for\u{202e}t.jar",
        "forest.",
        "forest ",
        "CON.jar",
        "com1.jar",
        "",
    ] {
        let bytes = index_json(vec![entry(name, 3, true)], 1);
        assert!(
            matches!(
                ContentIndex::parse(&bytes),
                Err(ContentError::InvalidFilename)
            ),
            "{name:?}"
        );
    }
}

#[test]
fn index_rejects_case_and_exact_duplicates() {
    let bytes = index_json(
        vec![entry("Forest.jar", 3, true), entry("forest.jar", 3, true)],
        1,
    );
    assert!(matches!(
        ContentIndex::parse(&bytes),
        Err(ContentError::NameConflict)
    ));
    let bytes = index_json(
        vec![entry("Forest.jar", 3, true), entry("Forest.jar", 3, true)],
        1,
    );
    assert!(matches!(
        ContentIndex::parse(&bytes),
        Err(ContentError::NameConflict)
    ));
}

#[test]
fn index_rejects_count_file_and_total_limits() {
    let many = (0..MAX_ENTRIES + 1)
        .map(|index| entry(&format!("m{index}.jar"), 1, true))
        .collect();
    assert!(matches!(
        ContentIndex::parse(&index_json(many, 1)),
        Err(ContentError::LimitExceeded)
    ));

    let oversized = index_json(vec![entry("big.jar", MAX_FILE_BYTES + 1, true)], 1);
    assert!(matches!(
        ContentIndex::parse(&oversized),
        Err(ContentError::LimitExceeded)
    ));

    let total = (0..9)
        .map(|index| entry(&format!("t{index}.jar"), MAX_FILE_BYTES, true))
        .collect();
    assert!(matches!(
        ContentIndex::parse(&index_json(total, 1)),
        Err(ContentError::LimitExceeded)
    ));
    const { assert!(MAX_TOTAL_BYTES < 9 * MAX_FILE_BYTES) };
}

#[test]
fn inspect_refuses_an_oversized_sidecar() {
    let tree = tree();
    fs::write(
        tree.instance.join(crate::INDEX_FILE),
        vec![b' '; MAX_INDEX_BYTES as usize + 1],
    )
    .unwrap();
    assert!(matches!(
        inspect(&tree.root, tree.id),
        Err(ContentError::IndexOversized)
    ));
}

#[test]
fn inspect_classifies_records_and_untracked_files() {
    let tree = tree();
    fs::write(mods(&tree).join("ready.jar"), b"abc").unwrap();
    fs::write(mods(&tree).join("damaged.jar"), b"abcd").unwrap();
    fs::write(mods(&tree).join("Alias.jar"), b"abc").unwrap();
    fs::write(mods(&tree).join("loose.jar"), b"x").unwrap();
    fs::create_dir_all(disabled(&tree)).unwrap();
    fs::write(disabled(&tree).join("off.jar"), b"abc").unwrap();
    fs::write(disabled(&tree).join("moved.jar"), b"abc").unwrap();
    write_index(
        &tree,
        vec![
            entry("ready.jar", 3, true),
            entry("damaged.jar", 3, true),
            entry("missing.jar", 3, true),
            entry("alias.jar", 3, true),
            entry("off.jar", 3, false),
            entry_kind("pack.zip", "resourcepack", 1, true, None),
            entry("moved.jar", 3, true),
        ],
        7,
    );

    let snapshot = inspect(&tree.root, tree.id).unwrap();
    assert!(snapshot.instance_present);
    assert!(snapshot.index_present);
    assert_eq!(snapshot.generation, 7);
    assert_eq!(row(&snapshot, "ready.jar").state, ContentState::Ready);
    assert_eq!(row(&snapshot, "damaged.jar").state, ContentState::Damaged);
    assert_eq!(row(&snapshot, "missing.jar").state, ContentState::Missing);
    assert_eq!(
        row(&snapshot, "alias.jar").state,
        ContentState::NameConflict
    );
    assert_eq!(row(&snapshot, "off.jar").state, ContentState::Ready);
    assert!(!row(&snapshot, "off.jar").enabled);
    assert_eq!(
        row(&snapshot, "pack.zip").state,
        ContentState::UnsupportedKind
    );
    assert_eq!(row(&snapshot, "moved.jar").state, ContentState::Interrupted);
    assert_eq!(
        snapshot.counts,
        ContentCounts {
            ready: 2,
            untracked: 1,
            missing: 1,
            damaged: 1,
            name_conflicts: 1,
            unsupported: 1,
            interrupted: 1,
        }
    );
    assert_eq!(snapshot.untracked.len(), 1);
    assert_eq!(snapshot.untracked[0].filename, "loose.jar");
}

#[test]
fn inspect_without_an_instance_returns_an_empty_snapshot() {
    let dir = TempDir::new().unwrap();
    let id = Uuid::new_v4();
    let snapshot = inspect(dir.path(), id).unwrap();
    assert!(!snapshot.instance_present);
    assert!(!snapshot.index_present);
    assert_eq!(snapshot.generation, 0);
    assert_eq!(snapshot.entries.len(), 0);
    assert_eq!(snapshot.notes.len(), 1);
    assert_eq!(snapshot.notes[0].reason, NoteReason::InstanceMissing);
}

#[test]
fn inspect_without_an_index_lists_every_file_as_untracked() {
    let tree = tree();
    fs::write(mods(&tree).join("loose.jar"), b"x").unwrap();
    let snapshot = inspect(&tree.root, tree.id).unwrap();
    assert!(!snapshot.index_present);
    assert_eq!(snapshot.generation, 0);
    assert_eq!(snapshot.untracked.len(), 1);
    assert_eq!(snapshot.counts.untracked, 1);
    assert!(snapshot
        .notes
        .iter()
        .any(|note| note.reason == NoteReason::IndexMissing));
}

#[test]
fn inspect_does_not_write_anything() {
    let tree = tree();
    fs::write(mods(&tree).join("ready.jar"), b"abc").unwrap();
    write_index(&tree, vec![entry("ready.jar", 3, true)], 1);
    let before = top_level(&tree.instance);
    let snapshot = inspect(&tree.root, tree.id).unwrap();
    assert_eq!(row(&snapshot, "ready.jar").state, ContentState::Ready);
    assert_eq!(top_level(&tree.instance), before);
    assert!(!tree.instance.join("content-index.next").exists());
    assert!(!disabled(&tree).exists());
}

#[test]
fn inspect_reports_busy_when_the_lease_is_held_exclusively() {
    let tree = tree();
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(tree.instance.join("view.lock"))
        .unwrap();
    lock.lock().unwrap();
    assert!(matches!(
        inspect(&tree.root, tree.id),
        Err(ContentError::Busy)
    ));
    drop(lock);
    assert!(inspect(&tree.root, tree.id).is_ok());
}

#[test]
fn verify_reports_matching_and_changed_bytes() {
    let tree = tree();
    fs::write(mods(&tree).join("forest.jar"), b"abc").unwrap();
    write_index(&tree, vec![entry("forest.jar", 3, true)], 1);

    let verification = verify(&tree.root, tree.id, "forest.jar").unwrap();
    assert!(verification.matched);
    assert_eq!(verification.size, 3);
    assert_eq!(verification.sha1.as_str(), SHA1_ABC);
    assert_eq!(verification.sha512.as_str(), SHA512_ABC);

    fs::write(mods(&tree).join("forest.jar"), b"abd").unwrap();
    assert!(matches!(
        verify(&tree.root, tree.id, "forest.jar"),
        Err(ContentError::DigestMismatch)
    ));

    fs::write(mods(&tree).join("forest.jar"), b"abcd").unwrap();
    assert!(matches!(
        verify(&tree.root, tree.id, "forest.jar"),
        Err(ContentError::SizeMismatch)
    ));

    fs::remove_file(mods(&tree).join("forest.jar")).unwrap();
    assert!(matches!(
        verify(&tree.root, tree.id, "forest.jar"),
        Err(ContentError::MissingFile)
    ));
    assert!(matches!(
        verify(&tree.root, tree.id, "../forest.jar"),
        Err(ContentError::InvalidFilename)
    ));
}

#[test]
fn verify_accepts_untracked_files_and_requires_an_index() {
    let tree = tree();
    fs::write(mods(&tree).join("loose.jar"), b"x").unwrap();
    assert!(matches!(
        verify(&tree.root, tree.id, "loose.jar"),
        Err(ContentError::IndexMissing)
    ));
    write_index(&tree, Vec::new(), 1);
    let verification = verify(&tree.root, tree.id, "loose.jar").unwrap();
    assert!(!verification.matched);
    assert_eq!(verification.size, 1);
}

#[test]
fn verify_refuses_an_unmanaged_kind() {
    let tree = tree();
    fs::write(mods(&tree).join("pack.zip"), b"x").unwrap();
    write_index(
        &tree,
        vec![entry_kind("pack.zip", "resourcepack", 1, true, None)],
        1,
    );
    assert!(matches!(
        verify(&tree.root, tree.id, "pack.zip"),
        Err(ContentError::UnsupportedKind)
    ));
}

#[test]
fn add_local_copies_and_records_the_file() {
    let tree = tree();
    let source = tree.root.join("Sodium.jar");
    fs::write(&source, b"abc").unwrap();

    let snapshot = add_local(&tree.root, tree.id, 0, &source).unwrap();
    assert_eq!(snapshot.generation, 1);
    assert!(snapshot.index_present);
    assert_eq!(row(&snapshot, "Sodium.jar").state, ContentState::Ready);
    assert_eq!(row(&snapshot, "Sodium.jar").source, ContentSource::Local);
    assert_eq!(fs::read(mods(&tree).join("Sodium.jar")).unwrap(), b"abc");
    assert!(tree.instance.join("view.lock").exists());
    assert!(!tree.instance.join("content-index.next").exists());

    let index = store::read_index(&tree.instance).unwrap().unwrap();
    assert_eq!(index.generation(), 1);
    assert_eq!(index.entries().len(), 1);
    assert_eq!(index.entries()[0].sha1().as_str(), SHA1_ABC);
    assert_eq!(index.entries()[0].sha512().as_str(), SHA512_ABC);
    assert!(index.entries()[0].enabled());
    assert_eq!(index.entries()[0].kind(), ContentKind::Mod);
}

#[test]
fn add_local_rejects_unsafe_non_jar_missing_and_stale_sources() {
    let tree = tree();

    let unicode = tree.root.join("for\u{00ea}t.jar");
    fs::write(&unicode, b"abc").unwrap();
    assert!(matches!(
        add_local(&tree.root, tree.id, 0, &unicode),
        Err(ContentError::InvalidFilename)
    ));

    let notes = tree.root.join("notes.txt");
    fs::write(&notes, b"abc").unwrap();
    assert!(matches!(
        add_local(&tree.root, tree.id, 0, &notes),
        Err(ContentError::InvalidFilename)
    ));

    let missing = tree.root.join("absent.jar");
    assert!(matches!(
        add_local(&tree.root, tree.id, 0, &missing),
        Err(ContentError::Io(_))
    ));

    let source = tree.root.join("Sodium.jar");
    fs::write(&source, b"abc").unwrap();
    add_local(&tree.root, tree.id, 0, &source).unwrap();
    assert!(matches!(
        add_local(&tree.root, tree.id, 0, &source),
        Err(ContentError::Stale)
    ));

    let second = tree.root.join("Iron.jar");
    fs::write(&second, b"def").unwrap();
    assert!(matches!(
        add_local(&tree.root, tree.id, 5, &second),
        Err(ContentError::Stale)
    ));
    assert!(!mods(&tree).join("Iron.jar").exists());
}

#[test]
fn add_local_rejects_the_same_name_and_oversized_input() {
    let tree = tree();
    let source = tree.root.join("Sodium.jar");
    fs::write(&source, b"abc").unwrap();
    add_local(&tree.root, tree.id, 0, &source).unwrap();
    assert!(matches!(
        add_local(&tree.root, tree.id, 1, &source),
        Err(ContentError::NameConflict)
    ));

    let huge = tree.root.join("Huge.jar");
    let file = File::create(&huge).unwrap();
    file.set_len(MAX_FILE_BYTES + 1).unwrap();
    drop(file);
    assert!(matches!(
        add_local(&tree.root, tree.id, 1, &huge),
        Err(ContentError::LimitExceeded)
    ));
    assert!(!mods(&tree).join("Huge.jar").exists());
}

#[test]
fn add_local_notes_duplicate_bytes_under_a_second_name() {
    let tree = tree();
    let first = tree.root.join("First.jar");
    let second = tree.root.join("Second.jar");
    fs::write(&first, b"abc").unwrap();
    fs::write(&second, b"abc").unwrap();
    add_local(&tree.root, tree.id, 0, &first).unwrap();
    let snapshot = add_local(&tree.root, tree.id, 1, &second).unwrap();
    assert_eq!(snapshot.generation, 2);
    assert_eq!(
        snapshot
            .notes
            .iter()
            .filter(|note| note.reason == NoteReason::DuplicateBytes)
            .count(),
        2
    );
}

#[test]
fn enable_and_disable_round_trip_with_the_generation() {
    let tree = tree();
    let source = tree.root.join("Sodium.jar");
    fs::write(&source, b"abc").unwrap();
    add_local(&tree.root, tree.id, 0, &source).unwrap();

    let snapshot = set_enabled(&tree.root, tree.id, 1, "Sodium.jar", false).unwrap();
    assert_eq!(snapshot.generation, 2);
    assert!(!row(&snapshot, "Sodium.jar").enabled);
    assert!(!mods(&tree).join("Sodium.jar").exists());
    assert_eq!(
        fs::read(disabled(&tree).join("Sodium.jar")).unwrap(),
        b"abc"
    );

    let snapshot = set_enabled(&tree.root, tree.id, 2, "Sodium.jar", false).unwrap();
    assert_eq!(snapshot.generation, 2);

    let snapshot = set_enabled(&tree.root, tree.id, 2, "Sodium.jar", true).unwrap();
    assert_eq!(snapshot.generation, 3);
    assert!(row(&snapshot, "Sodium.jar").enabled);
    assert!(mods(&tree).join("Sodium.jar").exists());
    assert!(!disabled(&tree).join("Sodium.jar").exists());

    assert!(matches!(
        set_enabled(&tree.root, tree.id, 1, "Sodium.jar", false),
        Err(ContentError::Stale)
    ));
    assert!(matches!(
        set_enabled(&tree.root, tree.id, 3, "absent.jar", false),
        Err(ContentError::MissingFile)
    ));
    assert!(matches!(
        set_enabled(&tree.root, tree.id, 3, "../Sodium.jar", false),
        Err(ContentError::InvalidFilename)
    ));
}

#[test]
fn enable_refuses_changed_size_and_digest_without_moving() {
    let tree = tree();
    let source = tree.root.join("Sodium.jar");
    fs::write(&source, b"abc").unwrap();
    add_local(&tree.root, tree.id, 0, &source).unwrap();

    fs::write(mods(&tree).join("Sodium.jar"), b"abd").unwrap();
    assert!(matches!(
        set_enabled(&tree.root, tree.id, 1, "Sodium.jar", false),
        Err(ContentError::DigestMismatch)
    ));
    assert!(mods(&tree).join("Sodium.jar").exists());

    fs::write(mods(&tree).join("Sodium.jar"), b"abcd").unwrap();
    assert!(matches!(
        set_enabled(&tree.root, tree.id, 1, "Sodium.jar", false),
        Err(ContentError::SizeMismatch)
    ));
    assert!(mods(&tree).join("Sodium.jar").exists());
}

#[test]
fn enable_refuses_interrupted_and_ambiguous_locations() {
    let tree = tree();
    let source = tree.root.join("Sodium.jar");
    fs::write(&source, b"abc").unwrap();
    add_local(&tree.root, tree.id, 0, &source).unwrap();

    fs::create_dir_all(disabled(&tree)).unwrap();
    fs::rename(
        mods(&tree).join("Sodium.jar"),
        disabled(&tree).join("Sodium.jar"),
    )
    .unwrap();
    assert!(matches!(
        set_enabled(&tree.root, tree.id, 1, "Sodium.jar", false),
        Err(ContentError::Interrupted)
    ));

    fs::write(mods(&tree).join("Sodium.jar"), b"abc").unwrap();
    assert!(matches!(
        set_enabled(&tree.root, tree.id, 1, "Sodium.jar", false),
        Err(ContentError::NameConflict)
    ));
}

#[test]
fn mutations_are_busy_while_the_lease_is_held() {
    let tree = tree();
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(tree.instance.join("view.lock"))
        .unwrap();
    lock.lock().unwrap();
    let source = tree.root.join("Sodium.jar");
    assert!(matches!(
        add_local(&tree.root, tree.id, 0, &source),
        Err(ContentError::Busy)
    ));
    assert!(matches!(
        set_enabled(&tree.root, tree.id, 0, "Sodium.jar", false),
        Err(ContentError::Busy)
    ));
    assert!(matches!(
        remove(&tree.root, tree.id, 0, "Sodium.jar"),
        Err(ContentError::Busy)
    ));
}

#[test]
fn remove_preserves_the_bytes_and_manifest_then_is_idempotent() {
    let tree = tree();
    let source = tree.root.join("Sodium.jar");
    fs::write(&source, b"abc").unwrap();
    add_local(&tree.root, tree.id, 0, &source).unwrap();

    let snapshot = remove(&tree.root, tree.id, 1, "Sodium.jar").unwrap();
    assert_eq!(snapshot.generation, 2);
    assert!(snapshot.entries.is_empty());
    assert!(!mods(&tree).join("Sodium.jar").exists());

    let batches: Vec<PathBuf> = fs::read_dir(tree.instance.join("removed"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(batches.len(), 1);
    let batch = &batches[0];
    assert_eq!(fs::read(batch.join("Sodium.jar")).unwrap(), b"abc");
    let manifest: Value =
        serde_json::from_slice(&fs::read(batch.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format"], 1);
    assert_eq!(manifest["filename"], "Sodium.jar");
    assert_eq!(manifest["size"], 3);
    assert_eq!(manifest["sha1"], SHA1_ABC);
    assert_eq!(manifest["sha512"], SHA512_ABC);

    let snapshot = remove(&tree.root, tree.id, 2, "Sodium.jar").unwrap();
    assert_eq!(snapshot.generation, 2);
}

#[test]
fn remove_refuses_pinned_untracked_and_stale_records() {
    let tree = tree();
    fs::write(mods(&tree).join("Pinned.jar"), b"abc").unwrap();
    write_index(
        &tree,
        vec![entry_kind("Pinned.jar", "mod", 3, true, Some(1))],
        1,
    );
    assert!(matches!(
        remove(&tree.root, tree.id, 1, "Pinned.jar"),
        Err(ContentError::Pinned)
    ));
    assert!(mods(&tree).join("Pinned.jar").exists());

    fs::write(mods(&tree).join("Loose.jar"), b"x").unwrap();
    assert!(matches!(
        remove(&tree.root, tree.id, 1, "Loose.jar"),
        Err(ContentError::Untracked)
    ));
    assert!(matches!(
        remove(&tree.root, tree.id, 0, "Pinned.jar"),
        Err(ContentError::Stale)
    ));
}

#[test]
fn remove_drops_a_record_whose_file_is_already_missing() {
    let tree = tree();
    write_index(&tree, vec![entry("Ghost.jar", 3, true)], 1);
    let snapshot = remove(&tree.root, tree.id, 1, "Ghost.jar").unwrap();
    assert_eq!(snapshot.generation, 2);
    assert!(snapshot.entries.is_empty());
    assert!(!tree.instance.join("removed").exists());
}

#[test]
fn remove_refuses_ambiguous_locations() {
    let tree = tree();
    fs::write(mods(&tree).join("Sodium.jar"), b"abc").unwrap();
    fs::create_dir_all(disabled(&tree)).unwrap();
    fs::write(disabled(&tree).join("Sodium.jar"), b"abc").unwrap();
    write_index(&tree, vec![entry("Sodium.jar", 3, true)], 1);
    assert!(matches!(
        remove(&tree.root, tree.id, 1, "Sodium.jar"),
        Err(ContentError::NameConflict)
    ));
}

fn top_level(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}
