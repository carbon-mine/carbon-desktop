//! Offline invariants for the bounded pack review and import contract.
//!
//! These cover dependency resolution, hash and payload-size refusal, download
//! URL bounds and cancellation/storage-outage handling through the public
//! `review_file`/`import_reviewed` surface only. Every archive is synthetic and
//! written into a temporary directory; no live Modrinth or CurseForge request
//! is made, no game process runs and nothing here qualifies provider access or
//! gameplay support.

use std::{
    io::{Cursor, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipWriter};

const INDEX: &str = "modrinth.index.json";
const SAMPLE: &str = include_str!("../../../fixtures/pack-index.json");
const OVERRIDES: &[(&str, &[u8])] = &[
    ("overrides/config/profile.txt", b"shared"),
    ("client-overrides/config/profile.txt", b"client"),
    ("server-overrides/config/private.txt", b"server"),
];

fn manifest() -> serde_json::Value {
    serde_json::from_str(SAMPLE).expect("fixture manifest is valid JSON")
}

fn client_pack() -> serde_json::Value {
    let mut index = manifest();
    index["dependencies"]["fabric-loader"] = "0.16.10".into();
    index
}

fn archive_parts(index: &[u8], extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(INDEX, SimpleFileOptions::default()).unwrap();
    zip.write_all(index).unwrap();
    for (name, bytes) in extra {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn archive(index: &serde_json::Value, extra: &[(&str, &[u8])]) -> Vec<u8> {
    archive_parts(index.to_string().as_bytes(), extra)
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn reviewed(dir: &Path, index: &serde_json::Value) -> Result<carbon_pack::PackReview, String> {
    let source = write(dir, "candidate.mrpack", &archive(index, &[]));
    carbon_pack::review_file(&source)
}

fn rejection(dir: &Path, index: &serde_json::Value) -> String {
    reviewed(dir, index).expect_err("descriptor should be refused before review")
}

#[test]
fn dependency_resolution_names_exactly_one_supported_loader() {
    let temp = tempfile::tempdir().unwrap();
    for (kind, version, expected) in [
        ("fabric-loader", "0.16.10", "fabric-loader 0.16.10"),
        ("quilt-loader", "0.27.1", "quilt-loader 0.27.1"),
        ("forge", "47.2.0", "forge 47.2.0"),
        ("neoforge", "21.1.66", "neoforge 21.1.66"),
    ] {
        let mut index = manifest();
        index["dependencies"][kind] = version.into();
        let review = reviewed(temp.path(), &index).unwrap();
        assert_eq!(
            review.loader.as_ref().map(ToString::to_string).as_deref(),
            Some(expected),
            "{kind}"
        );
        assert_eq!(review.game_version, "1.21.1", "{kind}");
        assert_eq!(review.pending_files, 1, "{kind}");
        assert!(
            review
                .description
                .contains("Loader installation is pending."),
            "{kind}"
        );
    }

    let vanilla = reviewed(temp.path(), &manifest()).unwrap();
    assert_eq!(vanilla.loader, None);
    assert!(!vanilla
        .description
        .contains("Loader installation is pending."));
}

#[test]
fn dependency_resolution_refuses_ambiguous_unknown_or_missing_loaders() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();

    let mut two_loaders = manifest();
    two_loaders["dependencies"]["fabric-loader"] = "0.16.10".into();
    two_loaders["dependencies"]["quilt-loader"] = "0.27.1".into();
    assert!(rejection(dir, &two_loaders).contains("ambiguous"));

    let mut unknown = manifest();
    unknown["dependencies"]["liteloader"] = "1.12.2".into();
    assert!(rejection(dir, &unknown).contains("Unsupported or ambiguous pack loader requirement."));

    let mut unlabeled = manifest();
    unlabeled["dependencies"]["fabric-loader"] = "0.16\u{202e}".into();
    assert!(rejection(dir, &unlabeled).contains("ambiguous"));

    let mut missing = manifest();
    missing["dependencies"]
        .as_object_mut()
        .unwrap()
        .remove("minecraft");
    assert_eq!(rejection(dir, &missing), "Missing Minecraft version.");

    let mut unlabeled_game = manifest();
    unlabeled_game["dependencies"]["minecraft"] = "1.21\u{200f}".into();
    assert_eq!(
        rejection(dir, &unlabeled_game),
        "Missing Minecraft version."
    );

    let mut unsupported = manifest();
    unsupported["dependencies"]["minecraft"] = "1.0".into();
    assert!(rejection(dir, &unsupported).contains("supported version catalogue"));
}

#[test]
fn hash_and_declared_size_mismatches_are_refused_before_review() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();

    let mut short_sha1 = manifest();
    short_sha1["files"][0]["hashes"]["sha1"] = "a".repeat(39).into();
    assert!(rejection(dir, &short_sha1).contains("Invalid or duplicate file descriptor"));

    let mut non_hex_sha1 = manifest();
    non_hex_sha1["files"][0]["hashes"]["sha1"] = "g".repeat(40).into();
    assert!(rejection(dir, &non_hex_sha1).contains("Invalid or duplicate file descriptor"));

    let mut short_sha512 = manifest();
    short_sha512["files"][0]["hashes"]["sha512"] = "b".repeat(127).into();
    assert!(rejection(dir, &short_sha512).contains("Invalid or duplicate file descriptor"));

    let mut missing_sha512 = manifest();
    missing_sha512["files"][0]["hashes"]
        .as_object_mut()
        .unwrap()
        .remove("sha512");
    assert!(rejection(dir, &missing_sha512).contains("Invalid or duplicate file descriptor"));

    let mut case_alias = manifest();
    let mut alias = case_alias["files"][0].clone();
    alias["path"] = "mods/FOREST.txt".into();
    case_alias["files"].as_array_mut().unwrap().push(alias);
    assert!(rejection(dir, &case_alias).contains("Invalid or duplicate file descriptor"));

    let mut payload = manifest();
    payload["files"][0]["fileSize"] = serde_json::json!((1u64 << 40) - 4);
    let mut extra = payload["files"][0].clone();
    extra["path"] = "mods/second.jar".into();
    extra["fileSize"] = serde_json::json!(8);
    payload["files"].as_array_mut().unwrap().push(extra);
    assert!(rejection(dir, &payload).contains("Declared payload is outside the pack limits."));

    let mut overflow = manifest();
    overflow["files"][0]["fileSize"] = serde_json::json!(1u64 << 40);
    let mut extra = overflow["files"][0].clone();
    extra["path"] = "mods/second.jar".into();
    extra["fileSize"] = serde_json::json!(u64::MAX);
    overflow["files"].as_array_mut().unwrap().push(extra);
    assert!(rejection(dir, &overflow).contains("Declared download size is too large."));

    let oversized_index_json = vec![b' '; 256 * 1024 + 1];
    let oversized_index = write(
        dir,
        "oversized-index.mrpack",
        &archive_parts(&oversized_index_json, &[]),
    );
    assert_eq!(
        carbon_pack::review_file(&oversized_index).unwrap_err(),
        "Pack index exceeds the 256 KiB limit."
    );

    let oversized_archive = temp.path().join("oversized.mrpack");
    std::fs::write(&oversized_archive, vec![0u8; 16 * 1024 * 1024 + 1]).unwrap();
    assert_eq!(
        carbon_pack::review_file(&oversized_archive).unwrap_err(),
        "Import requires a regular file up to 16 MiB."
    );

    let wrong_extension = write(dir, "candidate.zip", &archive(&manifest(), &[]));
    assert_eq!(
        carbon_pack::review_file(&wrong_extension).unwrap_err(),
        "Choose a .mrpack file."
    );

    let corrupt = write(dir, "corrupt.mrpack", b"not a zip archive");
    assert_eq!(
        carbon_pack::review_file(&corrupt).unwrap_err(),
        "Invalid pack ZIP directory."
    );
}

#[test]
fn download_urls_stay_inside_the_https_shape_bounds() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for url in [
        "http://example.invalid/forest.txt",
        "file:///C:/mods/forest.txt",
        "https://user:secret@example.invalid/forest.txt",
        "https://user@example.invalid/forest.txt",
        "forest.txt",
        "",
    ] {
        let mut index = manifest();
        index["files"][0]["downloads"] = serde_json::json!([url]);
        assert!(
            reviewed(dir, &index).is_err(),
            "accepted {url:?} outside the https shape bounds"
        );
    }

    let mut empty = manifest();
    empty["files"][0]["downloads"] = serde_json::json!([]);
    assert!(rejection(dir, &empty).contains("Invalid or duplicate file descriptor"));

    let mut mixed = manifest();
    mixed["files"][0]["downloads"] = serde_json::json!([
        "https://example.invalid/forest.txt",
        "http://mirror.invalid/forest.txt"
    ]);
    assert!(rejection(dir, &mixed).contains("Invalid or duplicate file descriptor"));

    // The bound is a URL shape, not a per-project host allowlist: any https
    // origin without credentials is reviewed for acquisition.
    let mut mirror = manifest();
    mirror["files"][0]["downloads"] =
        serde_json::json!(["https://mirror.example.invalid:8443/mods/forest.txt?rev=2"]);
    let review = reviewed(dir, &mirror).unwrap();
    assert_eq!(review.pending_files, 1);
}

#[test]
fn cancelled_review_publishes_nothing_and_retry_keeps_identity() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let index = client_pack();
    let reviewed_bytes = archive(&index, OVERRIDES);
    let source = write(temp.path(), "fixture.mrpack", &reviewed_bytes);
    let review = carbon_pack::review_file(&source).unwrap();
    assert_eq!((review.pending_files, review.overrides), (1, 1));

    // Cancellation is a review that goes stale before the commit step.
    std::fs::write(&source, archive(&manifest(), &[])).unwrap();
    let error =
        carbon_pack::import_reviewed(&root, &source, &review.sha256, review.import_id).unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert!(carbon_profiles::list(&root).unwrap().is_empty());

    // Outage recovery: restore the reviewed bytes and retry the same identity.
    std::fs::write(&source, &reviewed_bytes).unwrap();
    let first =
        carbon_pack::import_reviewed(&root, &source, &review.sha256, review.import_id).unwrap();
    let retry =
        carbon_pack::import_reviewed(&root, &source, &review.sha256, review.import_id).unwrap();
    assert_eq!(first.id, retry.id);

    let published = carbon_profiles::list(&root).unwrap();
    assert_eq!(published, vec![first.clone()]);
    assert_eq!(
        published[0]
            .imported_pack
            .as_ref()
            .and_then(|pack| pack.loader.as_ref())
            .map(ToString::to_string)
            .as_deref(),
        Some("fabric-loader 0.16.10")
    );
    let game = root
        .join("instances-v1")
        .join(published[0].id.to_string())
        .join("game");
    assert_eq!(
        std::fs::read(game.join("config/profile.txt")).unwrap(),
        b"client"
    );
    assert!(!game.join("config/private.txt").exists());
}

#[test]
fn storage_outage_refuses_import_and_recovers_on_retry() {
    let temp = tempfile::tempdir().unwrap();
    let blocked = temp.path().join("library");
    std::fs::write(&blocked, b"not a directory").unwrap();
    let source = write(
        temp.path(),
        "fixture.mrpack",
        &archive(&client_pack(), OVERRIDES),
    );
    let review = carbon_pack::review_file(&source).unwrap();

    assert!(
        carbon_pack::import_reviewed(&blocked, &source, &review.sha256, review.import_id).is_err()
    );
    assert!(carbon_profiles::list(&blocked).is_err());

    std::fs::remove_file(&blocked).unwrap();
    let profile =
        carbon_pack::import_reviewed(&blocked, &source, &review.sha256, review.import_id).unwrap();
    assert_eq!(carbon_profiles::list(&blocked).unwrap(), vec![profile]);
}

#[test]
fn a_reused_import_identity_cannot_claim_a_different_pack() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let first_source = write(
        temp.path(),
        "first.mrpack",
        &archive(&client_pack(), OVERRIDES),
    );
    let review = carbon_pack::review_file(&first_source).unwrap();
    carbon_pack::import_reviewed(&root, &first_source, &review.sha256, review.import_id).unwrap();

    let mut renamed = client_pack();
    renamed["name"] = "Second preview fixture".into();
    let second_source = write(temp.path(), "second.mrpack", &archive(&renamed, OVERRIDES));
    let second = carbon_pack::review_file(&second_source).unwrap();
    assert_ne!(second.sha256, review.sha256);

    let error =
        carbon_pack::import_reviewed(&root, &second_source, &second.sha256, review.import_id)
            .unwrap_err();
    assert!(
        error.contains("already belongs to another instance"),
        "{error}"
    );
    assert_eq!(carbon_profiles::list(&root).unwrap().len(), 1);
}
