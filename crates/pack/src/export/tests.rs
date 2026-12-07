use super::{
    export_instance, export_reviewed, review_export, ExportError, ExportOptions, ExportWarning,
};
use crate::{import_reviewed, overrides, review_file, INDEX};
use carbon_profiles::Profile;
use serde_json::{json, Value};
use sha1::{Digest as _, Sha1};
use sha2::{Digest as _, Sha512};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zip::{write::SimpleFileOptions, DateTime, ZipArchive, ZipWriter};

fn sha1_hex(bytes: &[u8]) -> String {
    hex::encode(Sha1::digest(bytes))
}

fn sha512_hex(bytes: &[u8]) -> String {
    hex::encode(Sha512::digest(bytes))
}

fn entry(path: &str, bytes: &[u8], env: Option<(&str, &str)>) -> Value {
    let mut value = json!({
        "path": path,
        "fileSize": bytes.len(),
        "hashes": {
            "sha1": sha1_hex(bytes),
            "sha512": sha512_hex(bytes),
        },
        "downloads": [format!("https://example.invalid/{path}")],
    });
    if let Some((key, state)) = env {
        value["env"] = json!({ (key): state });
    }
    value
}

fn manifest(files: Vec<Value>) -> String {
    json!({
        "formatVersion": 1,
        "game": "minecraft",
        "versionId": "fixture-a",
        "name": "Export fixture",
        "dependencies": { "minecraft": "1.21.1", "fabric-loader": "0.16.10" },
        "files": files,
    })
    .to_string()
}

fn archive(index: &str, entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(INDEX, SimpleFileOptions::default()).unwrap();
    zip.write_all(index.as_bytes()).unwrap();
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn import(root: &Path, temp: &Path, index: &str, entries: &[(&str, &[u8])]) -> (Profile, PathBuf) {
    let source = temp.join(format!("pack-{}.mrpack", Uuid::new_v4()));
    fs::write(&source, archive(index, entries)).unwrap();
    let review = review_file(&source).unwrap();
    let profile = import_reviewed(root, &source, &review.sha256, review.import_id).unwrap();
    let instance = root.join("instances-v1").join(profile.id.to_string());
    (profile, instance)
}

fn read_zip(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut archive = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        entries.insert(name, bytes);
    }
    entries
}

fn opted_in() -> ExportOptions {
    ExportOptions {
        include_pack_overrides: true,
        ..ExportOptions::default()
    }
}

fn lenient() -> ExportOptions {
    ExportOptions {
        include_pack_overrides: true,
        allow_override_omissions: true,
        ..ExportOptions::default()
    }
}

#[test]
fn export_round_trips_index_and_overrides() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![
        entry(
            "mods/forest.txt",
            b"artifact-a\n",
            Some(("client", "required")),
        ),
        entry(
            "mods/server.txt",
            b"artifact-b\n",
            Some(("client", "unsupported")),
        ),
    ]);
    let overrides = [
        ("overrides/config/forest.txt", b"sample=true\n" as &[u8]),
        ("client-overrides/config/client.txt", b"client\n"),
    ];
    let (profile, instance) = import(&root, temp.path(), &index, &overrides);
    let options = opted_in();
    let review = review_export(&root, profile.id, &options).unwrap();
    assert_eq!(review.profile_name, "Export fixture");
    assert_eq!(review.version, "fixture-a");
    assert_eq!(review.loader.as_deref(), Some("fabric-loader 0.16.10"));
    assert_eq!(review.game_version, "1.21.1");
    assert_eq!(review.artifact_count, 2);
    assert_eq!(review.artifact_present_verified, 0);
    assert_eq!(review.artifact_present_mismatch, 0);
    assert_eq!(review.artifact_absent, 2);
    assert_eq!(review.override_count, 2);
    assert_eq!(review.override_omitted, 0);
    assert_eq!(review.override_bytes, 19);
    assert_eq!(review.untracked_count, 0);
    assert!(!review.requires_override_opt_in);
    assert!(review.can_export);
    assert_eq!(review.warnings, vec![ExportWarning::ArtifactAbsent]);

    let destination = temp.path().join("out.mrpack");
    let outcome = export_instance(&root, profile.id, &options, &destination).unwrap();
    assert_eq!(outcome.destination, destination);
    assert_eq!(outcome.entries, 3);
    assert_eq!(outcome.artifact_refs, 2);
    assert_eq!(outcome.overrides, 2);
    assert_eq!(outcome.omissions, 0);
    assert_eq!(outcome.bytes, fs::metadata(&destination).unwrap().len());
    assert_eq!(outcome.sha256.len(), 64);

    let exported = read_zip(&destination);
    assert_eq!(exported.len(), 3);
    let original: Value = serde_json::from_str(&index).unwrap();
    let written: Value = serde_json::from_slice(&exported[INDEX]).unwrap();
    assert_eq!(written["files"], original["files"]);
    assert_eq!(written["dependencies"], original["dependencies"]);
    assert_eq!(written["formatVersion"], 1);
    assert_eq!(
        exported["overrides/config/forest.txt"].as_slice(),
        b"sample=true\n"
    );
    assert_eq!(
        exported["client-overrides/config/client.txt"].as_slice(),
        b"client\n"
    );

    let mut archive = ZipArchive::new(fs::File::open(&destination).unwrap()).unwrap();
    let first = archive.by_index(0).unwrap();
    assert_eq!(first.name().unwrap(), INDEX);
    assert_eq!(first.unix_mode(), Some(0o100644));
    assert_eq!(
        first.last_modified(),
        Some(DateTime::from_date_and_time(2020, 1, 1, 0, 0, 0).unwrap())
    );

    let rereview = review_file(&destination).unwrap();
    assert_eq!(rereview.name, review.profile_name);
    assert_eq!(rereview.game_version, "1.21.1");
    assert_eq!(
        rereview.loader.as_ref().map(ToString::to_string).as_deref(),
        Some("fabric-loader 0.16.10")
    );
    assert_eq!(rereview.pending_files, 1);
    assert_eq!(rereview.overrides, 2);
    let second =
        import_reviewed(&root, &destination, &rereview.sha256, rereview.import_id).unwrap();
    let second_game = root
        .join("instances-v1")
        .join(second.id.to_string())
        .join("game");
    assert_eq!(
        fs::read(second_game.join("config/forest.txt"))
            .unwrap()
            .as_slice(),
        b"sample=true\n"
    );
    assert_eq!(
        fs::read(second_game.join("config/client.txt"))
            .unwrap()
            .as_slice(),
        b"client\n"
    );
    assert!(instance.ends_with(profile.id.to_string()));
}

#[test]
fn overrides_only_export_is_byte_identical_when_reexported() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(Vec::new());
    let overrides = [
        ("overrides/config/a.txt", b"a\n" as &[u8]),
        ("client-overrides/config/b.txt", b"b\n"),
    ];
    let (profile, instance) = import(&root, temp.path(), &index, &overrides);
    let options = opted_in();
    let review = review_export(&root, profile.id, &options).unwrap();
    assert_eq!(review.warnings, vec![ExportWarning::EmptyIndex]);
    let game = instance.join("game");
    assert_eq!(
        fs::read(game.join("config/a.txt")).unwrap().as_slice(),
        b"a\n"
    );

    let first = temp.path().join("first.mrpack");
    export_instance(&root, profile.id, &options, &first).unwrap();

    let rereview = review_file(&first).unwrap();
    assert_eq!(rereview.pending_files, 0);
    assert_eq!(rereview.overrides, 2);
    let second_profile =
        import_reviewed(&root, &first, &rereview.sha256, rereview.import_id).unwrap();
    let second = temp.path().join("second.mrpack");
    export_instance(&root, second_profile.id, &options, &second).unwrap();
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
}

#[test]
fn exports_without_overrides_need_no_opt_in() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let (profile, _) = import(&root, temp.path(), &index, &[]);
    let options = ExportOptions::default();
    let review = review_export(&root, profile.id, &options).unwrap();
    assert!(!review.requires_override_opt_in);
    assert!(review.can_export);
    assert_eq!(review.override_count, 0);
    let destination = temp.path().join("out.mrpack");
    let outcome = export_instance(&root, profile.id, &options, &destination).unwrap();
    assert_eq!(outcome.entries, 1);
    assert_eq!(read_zip(&destination).len(), 1);
}

#[test]
fn imported_overrides_require_explicit_opt_in() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let overrides = [("overrides/config/a.txt", b"a\n" as &[u8])];
    let (profile, _) = import(&root, temp.path(), &index, &overrides);
    let review = review_export(&root, profile.id, &ExportOptions::default()).unwrap();
    assert!(review.requires_override_opt_in);
    assert!(!review.can_export);
    assert_eq!(review.override_count, 1);
    let destination = temp.path().join("out.mrpack");
    assert_eq!(
        export_instance(&root, profile.id, &ExportOptions::default(), &destination),
        Err(ExportError::RequiresOverrideOptIn)
    );
    assert!(!destination.exists());
}

#[test]
fn missing_or_drifted_overrides_refuse_the_write_unless_explicitly_omitted() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let overrides = [
        ("overrides/config/a.txt", b"a\n" as &[u8]),
        ("overrides/config/b.txt", b"b\n"),
    ];
    let (profile, instance) = import(&root, temp.path(), &index, &overrides);
    let game = instance.join("game");
    fs::remove_file(game.join("config/a.txt")).unwrap();

    let strict = review_export(&root, profile.id, &opted_in()).unwrap();
    assert!(!strict.can_export);
    assert_eq!(strict.override_omitted, 1);
    assert_eq!(strict.override_count, 2);
    assert!(strict.warnings.contains(&ExportWarning::OverrideMissing));
    let destination = temp.path().join("out.mrpack");
    assert_eq!(
        export_instance(&root, profile.id, &opted_in(), &destination),
        Err(ExportError::OverrideMissing)
    );
    assert!(!destination.exists());

    let relaxed = review_export(&root, profile.id, &lenient()).unwrap();
    assert!(relaxed.can_export);
    assert_eq!(relaxed.override_omitted, 1);
    let outcome = export_instance(&root, profile.id, &lenient(), &destination).unwrap();
    assert_eq!(outcome.omissions, 1);
    assert_eq!(outcome.entries, 2);
    let exported = read_zip(&destination);
    assert_eq!(exported["overrides/config/b.txt"].as_slice(), b"b\n");
    assert!(!exported.contains_key("overrides/config/a.txt"));

    fs::write(game.join("config/a.txt"), b"edited\n").unwrap();
    let drifted = review_export(&root, profile.id, &opted_in()).unwrap();
    assert!(!drifted.can_export);
    assert!(drifted.warnings.contains(&ExportWarning::OverrideDrifted));
    let destination = temp.path().join("drifted.mrpack");
    assert_eq!(
        export_instance(&root, profile.id, &opted_in(), &destination),
        Err(ExportError::OverrideDrifted)
    );
    assert!(!destination.exists());
    let omitted = export_instance(&root, profile.id, &lenient(), &destination).unwrap();
    assert_eq!(omitted.omissions, 1);
    assert!(!read_zip(&destination).contains_key("overrides/config/a.txt"));
}

#[test]
fn artifacts_keep_declared_references_and_report_local_state() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let good = b"good-artifact\n";
    let bad = b"bad-artifact\n";
    let index = manifest(vec![
        entry("mods/absent.txt", b"absent\n", None),
        entry("mods/bad.txt", bad, None),
        entry("mods/good.txt", good, None),
    ]);
    let (profile, instance) = import(&root, temp.path(), &index, &[]);
    let game = instance.join("game");
    fs::create_dir_all(game.join("mods")).unwrap();
    fs::write(game.join("mods/good.txt"), good).unwrap();
    fs::write(game.join("mods/bad.txt"), b"tampered\n").unwrap();

    let options = ExportOptions::default();
    let review = review_export(&root, profile.id, &options).unwrap();
    assert_eq!(review.artifact_present_verified, 1);
    assert_eq!(review.artifact_present_mismatch, 1);
    assert_eq!(review.artifact_absent, 1);
    assert!(review.warnings.contains(&ExportWarning::ArtifactAbsent));
    assert!(review.warnings.contains(&ExportWarning::ArtifactMismatch));
    assert_eq!(review.artifact_count, 3);

    let destination = temp.path().join("out.mrpack");
    export_instance(&root, profile.id, &options, &destination).unwrap();
    let original: Value = serde_json::from_str(&index).unwrap();
    let written: Value = serde_json::from_slice(&read_zip(&destination)[INDEX]).unwrap();
    assert_eq!(written["files"], original["files"]);
    assert!(!read_zip(&destination).contains_key("mods/good.txt"));
}

#[test]
fn untracked_game_files_are_counted_but_never_archived() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let overrides = [("overrides/config/a.txt", b"a\n" as &[u8])];
    let (profile, instance) = import(&root, temp.path(), &index, &overrides);
    let game = instance.join("game");
    for name in [
        "saves/world/level.dat",
        "logs/latest.log",
        "options.txt",
        "mods/user.jar",
    ] {
        let path = game.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"personal").unwrap();
    }
    let options = opted_in();
    let review = review_export(&root, profile.id, &options).unwrap();
    assert_eq!(review.untracked_count, 4);
    assert!(review
        .warnings
        .contains(&ExportWarning::UntrackedFilesIgnored));
    assert!(review.can_export);

    let destination = temp.path().join("out.mrpack");
    export_instance(&root, profile.id, &options, &destination).unwrap();
    let names: Vec<String> = read_zip(&destination).into_keys().collect();
    assert_eq!(
        names,
        vec![INDEX.to_owned(), "overrides/config/a.txt".into()]
    );
}

#[test]
fn instances_without_a_receipt_are_refused_as_legacy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let overrides = [("overrides/config/a.txt", b"a\n" as &[u8])];
    let (profile, instance) = import(&root, temp.path(), &index, &overrides);
    fs::remove_file(instance.join(overrides::OVERRIDES_RECEIPT)).unwrap();
    let destination = temp.path().join("out.mrpack");
    assert_eq!(
        review_export(&root, profile.id, &opted_in()),
        Err(ExportError::LegacyInstance)
    );
    assert_eq!(
        export_instance(&root, profile.id, &opted_in(), &destination),
        Err(ExportError::LegacyInstance)
    );
    assert!(!destination.exists());
}

#[test]
fn unsafe_duplicate_or_reserved_receipt_paths_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let overrides = [("overrides/config/a.txt", b"a\n" as &[u8])];
    let (profile, instance) = import(&root, temp.path(), &index, &overrides);
    let receipt = instance.join(overrides::OVERRIDES_RECEIPT);
    let original: Value = serde_json::from_str(&fs::read_to_string(&receipt).unwrap()).unwrap();

    let mut duplicate = original.clone();
    let first = duplicate["entries"][0].clone();
    duplicate["entries"].as_array_mut().unwrap().push(first);
    fs::write(&receipt, duplicate.to_string()).unwrap();
    assert_eq!(
        review_export(&root, profile.id, &opted_in()),
        Err(ExportError::InvalidReceipt)
    );

    let mut collision = original.clone();
    let mut second = original["entries"][0].clone();
    second["path"] = "config/A.txt".into();
    collision["entries"].as_array_mut().unwrap().push(second);
    fs::write(&receipt, collision.to_string()).unwrap();
    assert_eq!(
        review_export(&root, profile.id, &opted_in()),
        Err(ExportError::InvalidReceipt)
    );

    for path in [
        "../saves/x",
        "saves/world/level.dat",
        "options.txt",
        "config/../x",
    ] {
        let mut value = original.clone();
        value["entries"][0]["path"] = path.into();
        fs::write(&receipt, value.to_string()).unwrap();
        assert_eq!(
            review_export(&root, profile.id, &opted_in()),
            Err(ExportError::InvalidReceipt),
            "{path}"
        );
    }
}

#[test]
fn unsafe_instance_indexes_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let (profile, instance) = import(&root, temp.path(), &index, &[]);
    let stored = instance.join(INDEX);
    let original: Value = serde_json::from_str(&fs::read_to_string(&stored).unwrap()).unwrap();
    let mut unsafe_index = original.clone();
    unsafe_index["files"][0]["path"] = "../saves/x".into();
    fs::write(&stored, unsafe_index.to_string()).unwrap();
    assert_eq!(
        review_export(&root, profile.id, &ExportOptions::default()),
        Err(ExportError::IndexInvalid)
    );

    fs::write(&stored, b"{}").unwrap();
    assert_eq!(
        review_export(&root, profile.id, &ExportOptions::default()),
        Err(ExportError::IndexInvalid)
    );
    fs::remove_file(&stored).unwrap();
    assert_eq!(
        review_export(&root, profile.id, &ExportOptions::default()),
        Err(ExportError::IndexUnavailable)
    );
}

#[test]
fn unsorted_index_and_receipt_export_in_path_order() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![
        entry("mods/zeta.txt", b"zeta\n", None),
        entry("mods/alpha.txt", b"alpha\n", None),
    ]);
    let overrides = [
        ("overrides/config/zeta.txt", b"zeta=true\n" as &[u8]),
        ("overrides/config/alpha.txt", b"alpha=true\n"),
    ];
    let (profile, instance) = import(&root, temp.path(), &index, &overrides);

    // Import writes the receipt sorted; reorder it to prove export imposes its
    // own order instead of trusting the stored one.
    let receipt = instance.join(overrides::OVERRIDES_RECEIPT);
    let mut stored: Value = serde_json::from_str(&fs::read_to_string(&receipt).unwrap()).unwrap();
    stored["entries"].as_array_mut().unwrap().reverse();
    fs::write(&receipt, stored.to_string()).unwrap();

    let destination = temp.path().join("out.mrpack");
    let outcome = export_instance(&root, profile.id, &opted_in(), &destination).unwrap();
    assert_eq!(outcome.entries, 3);

    let exported = read_zip(&destination);
    let written: Value = serde_json::from_slice(&exported[INDEX]).unwrap();
    let paths: Vec<&str> = written["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["mods/alpha.txt", "mods/zeta.txt"]);

    let mut archive = ZipArchive::new(fs::File::open(&destination).unwrap()).unwrap();
    let names: Vec<String> = (0..archive.len())
        .map(|index| {
            archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        vec![
            INDEX.to_owned(),
            "overrides/config/alpha.txt".to_owned(),
            "overrides/config/zeta.txt".to_owned(),
        ]
    );
}

#[test]
fn destination_is_never_overwritten_without_replace_and_exports_are_deterministic() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let (profile, _) = import(&root, temp.path(), &index, &[]);
    let options = ExportOptions::default();
    let destination = temp.path().join("out.mrpack");
    export_instance(&root, profile.id, &options, &destination).unwrap();
    let first = fs::read(&destination).unwrap();

    fs::write(&destination, b"personal").unwrap();
    assert_eq!(
        export_instance(&root, profile.id, &options, &destination),
        Err(ExportError::DestinationExists)
    );
    assert_eq!(fs::read(&destination).unwrap().as_slice(), b"personal");

    let replace = ExportOptions {
        replace: true,
        ..ExportOptions::default()
    };
    export_instance(&root, profile.id, &replace, &destination).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), first);

    let second = temp.path().join("second.mrpack");
    export_instance(&root, profile.id, &options, &second).unwrap();
    assert_eq!(fs::read(&second).unwrap(), first);

    let directory = temp.path().join("directory.mrpack");
    fs::create_dir(&directory).unwrap();
    assert_eq!(
        export_instance(&root, profile.id, &replace, &directory),
        Err(ExportError::DestinationExists)
    );
}

#[test]
fn failed_writes_leave_no_destination_and_report_write_errors() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let (profile, _) = import(&root, temp.path(), &index, &[]);
    let destination = temp.path().join("missing/out.mrpack");
    assert_eq!(
        export_instance(&root, profile.id, &ExportOptions::default(), &destination),
        Err(ExportError::WriteFailed)
    );
    assert!(!destination.exists());
    assert!(!temp.path().join("missing").exists());
}

#[test]
fn a_preview_refuses_the_write_when_the_instance_changed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = manifest(vec![entry("mods/forest.txt", b"artifact\n", None)]);
    let (profile, instance) = import(&root, temp.path(), &index, &[]);
    let options = ExportOptions::default();
    let review = review_export(&root, profile.id, &options).unwrap();
    let stored = instance.join(INDEX);
    let mut changed: Value = serde_json::from_str(&fs::read_to_string(&stored).unwrap()).unwrap();
    changed["name"] = "Renamed fixture".into();
    fs::write(&stored, changed.to_string()).unwrap();
    let destination = temp.path().join("out.mrpack");
    assert_eq!(
        export_reviewed(&root, profile.id, &options, &review, &destination),
        Err(ExportError::SourceChanged)
    );
    assert!(!destination.exists());

    export_instance(&root, profile.id, &options, &destination).unwrap();
    assert!(destination.exists());
}
