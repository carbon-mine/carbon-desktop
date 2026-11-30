use super::*;
use crate::prepare_with;
use carbon_profiles::{ProfileAction, VanillaVersion};
use serde_json::{json, Value};
use std::{fs, path::Path};

const MALFORMED: &str =
    include_str!("../../tests/resources/version_manifest_v2.malformed.fixture.json");

/// A right-padded hex digest, so no test needs a hashing dependency for synthetic pins.
fn digest(tag: &str) -> String {
    format!("{tag:0<40}")
}

fn entry(id: &str, kind: &str, tag: &str, released: Option<&str>) -> Value {
    let sha1 = digest(tag);
    let mut entry = json!({
        "id": id,
        "type": kind,
        "sha1": sha1,
        "url": format!("https://piston-meta.mojang.com/v1/packages/{sha1}/{id}.json"),
    });
    if let Some(released) = released {
        entry["releaseTime"] = json!(released);
    }
    entry
}

fn listing(entries: &[Value]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "latest": {"release": "1.20.4", "snapshot": "24w14a"},
        "versions": entries
    }))
    .unwrap()
}

fn sortable(catalog: &VersionCatalog) -> Vec<(&str, &VersionKind)> {
    catalog
        .versions
        .iter()
        .map(|version| (version.id.as_str(), &version.kind))
        .collect()
}

fn sha1_hex(raw: &[u8]) -> String {
    use sha1::{Digest as _, Sha1};
    hex::encode(Sha1::digest(raw))
}

fn version_document(id: &str, kind: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "id": id, "type": kind,
        "javaVersion": {"component": "java-runtime-gamma", "majorVersion": 17},
        "downloads": {"client": {"size": 1024, "sha1": digest("c1"),
            "url": "https://piston-data.mojang.com/v1/objects/c100000000000000000000000000000000000000/client.jar"}},
        "assetIndex": {"id": "12", "size": 512, "sha1": digest("a2"), "totalSize": 4096},
        "libraries": [{"name": "example:library:1"}]
    }))
    .unwrap()
}

fn metadata_files(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for name in ["objects", "versions"] {
        let dir = root.join("vanilla-metadata-v1").join(name);
        let mut entries: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        for entry in entries {
            files.push((
                format!("{name}/{entry}"),
                fs::read(dir.join(&entry)).unwrap(),
            ));
        }
    }
    files
}

#[test]
fn fixture_catalog_lists_every_category_newest_first() {
    let catalog = parse(FIXTURE.as_bytes(), CatalogSource::Fixture, None).unwrap();
    assert_eq!(
        (catalog.source, catalog.fetched_at.as_deref()),
        (CatalogSource::Fixture, None)
    );
    assert_eq!(
        catalog.latest_release.as_deref(),
        Some("fixture-release-1.0")
    );
    assert_eq!(
        catalog.latest_snapshot.as_deref(),
        Some("fixture-snapshot-1")
    );
    assert!(catalog.known_gaps.is_empty());
    assert_eq!(
        sortable(&catalog),
        [
            ("fixture-snapshot-1", &VersionKind::Snapshot),
            ("fixture-release-1.0", &VersionKind::Release),
            ("fixture-beta-1", &VersionKind::OldBeta),
            ("fixture-alpha-1", &VersionKind::OldAlpha),
        ]
    );
    let again = parse(FIXTURE.as_bytes(), CatalogSource::Fixture, None).unwrap();
    assert_eq!(
        serde_json::to_vec(&catalog).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
}

#[test]
fn an_offline_catalog_read_uses_the_bundled_fixture_without_a_request() {
    let temp = tempfile::tempdir().unwrap();
    let catalog = version_catalog(temp.path(), true, |_, _, _| {
        panic!("offline catalog request")
    })
    .unwrap();
    assert_eq!(catalog.source, CatalogSource::Fixture);
    assert_eq!(catalog.versions.len(), 4);
    assert!(!temp
        .path()
        .join("vanilla-metadata-v1/catalog/version_manifest_v2.json")
        .exists());
}

#[test]
fn malformed_manifest_entries_are_gapped_and_never_selectable() {
    let catalog = parse(MALFORMED.as_bytes(), CatalogSource::Network, None).unwrap();
    assert_eq!(
        sortable(&catalog),
        [
            (
                "fixture-unknown",
                &VersionKind::Unknown("ancient_experimental".into())
            ),
            ("fixture-ok", &VersionKind::Release),
        ]
    );
    let gap = |id: &str| {
        catalog
            .known_gaps
            .iter()
            .find(|gap| gap.id == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        (
            gap("fixture-bad-digest").reason,
            gap("fixture-bad-digest").official_metadata_available
        ),
        (GapReason::InvalidDigest, true)
    );
    assert_eq!(gap("fixture-bad-host").reason, GapReason::UnapprovedSource);
    assert_eq!(gap("fixture-bad-path").reason, GapReason::UnapprovedSource);
    let duplicate = gap("fixture-duplicate");
    assert_eq!(duplicate.reason, GapReason::DuplicateId);
    assert!(duplicate.official_metadata_available);
    assert_eq!(
        catalog
            .known_gaps
            .iter()
            .filter(|gap| gap.id == "fixture-duplicate")
            .count(),
        1
    );
    let unlisted = gap("fixture-beta-unlisted");
    assert_eq!(
        (unlisted.kind, unlisted.reason),
        (Some(VersionKind::OldBeta), GapReason::MissingMetadata)
    );
    assert!(!unlisted.official_metadata_available);
    let blank = gap("");
    assert_eq!(
        (blank.kind, blank.reason),
        (Some(VersionKind::Release), GapReason::MissingMetadata)
    );
    assert_eq!(catalog.known_gaps.len(), 6);
    for id in [
        "fixture-bad-digest",
        "fixture-bad-host",
        "fixture-bad-path",
        "fixture-duplicate",
        "fixture-beta-unlisted",
    ] {
        assert!(catalog.find(id).is_none());
    }
}

#[test]
fn undated_entries_keep_manifest_order_after_the_dated_ones() {
    let raw = listing(&[
        entry("1.20.4", "release", "a1", None),
        entry(
            "24w14a",
            "snapshot",
            "b2",
            Some("2026-01-08T12:00:00+00:00"),
        ),
        entry("1.21.1", "release", "c3", None),
    ]);
    let catalog = parse(&raw, CatalogSource::Network, None).unwrap();
    let ids: Vec<&str> = catalog
        .versions
        .iter()
        .map(|version| version.id.as_str())
        .collect();
    assert_eq!(ids, ["24w14a", "1.20.4", "1.21.1"]);
}

#[test]
fn an_oversized_manifest_is_rejected_before_it_is_cached() {
    let temp = tempfile::tempdir().unwrap();
    let error = version_catalog(temp.path(), false, |_, _, limit| {
        Ok(vec![b' '; limit as usize + 1])
    })
    .unwrap_err();
    assert!(error.contains("exceeds the supported size"), "{error}");
    assert!(!temp
        .path()
        .join("vanilla-metadata-v1/catalog/version_manifest_v2.json")
        .exists());
}

#[test]
fn a_fetched_catalog_is_reverified_and_reopened_offline() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let raw = listing(&[
        entry("1.20.4", "release", "a1", Some("2023-12-07T12:00:00+00:00")),
        entry(
            "24w14a",
            "snapshot",
            "b2",
            Some("2024-03-27T12:00:00+00:00"),
        ),
    ]);
    let mut requested = Vec::new();
    let fetched = version_catalog(root, false, |url, path, limit| {
        requested.push((url.to_owned(), path.to_owned(), limit));
        Ok(raw.clone())
    })
    .unwrap();
    assert_eq!(
        requested,
        [(
            format!("https://{LIST_HOST}{LIST_PATH}"),
            LIST_PATH.to_owned(),
            LIST_LIMIT
        )]
    );
    assert_eq!(fetched.source, CatalogSource::Network);
    assert!(fetched.fetched_at.is_some());

    let dir = root.join("vanilla-metadata-v1/catalog");
    assert_eq!(fs::read(dir.join("version_manifest_v2.json")).unwrap(), raw);
    let record: Value =
        serde_json::from_slice(&fs::read(dir.join("version_manifest_v2.meta.json")).unwrap())
            .unwrap();
    assert_eq!(record["bytes"], json!(raw.len()));
    assert_eq!(record["sha256"], json!(hex::encode(Sha256::digest(&raw))));
    assert_eq!(record["source"], json!("network"));

    let cached = version_catalog(root, true, |_, _, _| panic!("offline catalog request")).unwrap();
    assert_eq!(cached.source, CatalogSource::Cache);
    assert_eq!(
        (cached.versions, cached.known_gaps, cached.fetched_at),
        (fetched.versions, fetched.known_gaps, fetched.fetched_at)
    );
}

#[test]
fn a_damaged_or_unlabelled_catalog_is_ignored_and_never_returned_as_truth() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let raw = listing(&[
        entry("1.20.4", "release", "a1", Some("2023-12-07T12:00:00+00:00")),
        entry(
            "24w14a",
            "snapshot",
            "b2",
            Some("2024-03-27T12:00:00+00:00"),
        ),
    ]);
    version_catalog(root, false, |_, _, _| Ok(raw.clone())).unwrap();
    let dir = root.join("vanilla-metadata-v1/catalog");
    let body = dir.join("version_manifest_v2.json");
    let sidecar = dir.join("version_manifest_v2.meta.json");
    let record = fs::read(&sidecar).unwrap();
    let offline = || version_catalog(root, true, |_, _, _| panic!("offline catalog request"));
    assert_eq!(offline().unwrap().source, CatalogSource::Cache);

    // A body that no longer matches the recorded digest is ignored, never half-trusted.
    let mut damaged = raw.clone();
    damaged.push(b' ');
    fs::write(&body, &damaged).unwrap();
    let fallback = offline().unwrap();
    assert_eq!(fallback.source, CatalogSource::Fixture);
    assert!(fallback.find("1.20.4").is_none());

    // A record that does not claim an accepted network download is ignored as well.
    fs::write(&body, &raw).unwrap();
    let mut relabelled: Value = serde_json::from_slice(&record).unwrap();
    relabelled["source"] = json!("fixture");
    fs::write(&sidecar, serde_json::to_vec(&relabelled).unwrap()).unwrap();
    assert_eq!(offline().unwrap().source, CatalogSource::Fixture);

    // Matching digest over unreadable JSON is still not a catalog.
    let truncated = b"{\"latest\":{\"release\":\"1.20.4\"},\"versions\":[{\"id\":".to_vec();
    fs::write(&body, &truncated).unwrap();
    relabelled["source"] = json!("network");
    relabelled["sha256"] = json!(hex::encode(Sha256::digest(&truncated)));
    relabelled["bytes"] = json!(truncated.len());
    fs::write(&sidecar, serde_json::to_vec(&relabelled).unwrap()).unwrap();
    assert_eq!(offline().unwrap().source, CatalogSource::Fixture);

    // The next online read repairs the cache and reopens offline.
    assert_eq!(
        version_catalog(root, false, |_, _, _| Ok(raw.clone()))
            .unwrap()
            .source,
        CatalogSource::Network
    );
    assert_eq!(fs::read(&body).unwrap(), raw);
    assert_eq!(offline().unwrap().source, CatalogSource::Cache);
}

#[test]
fn publishing_a_catalog_leaves_an_existing_version_pin_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let profile = carbon_profiles::change(
        root,
        ProfileAction::Create {
            name: "Catalog and pin".into(),
            version: VanillaVersion::Release1_20_4,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        },
    )
    .unwrap()
    .last()
    .unwrap()
    .id;
    let body = version_document("1.20.4", "release");
    let sha1 = sha1_hex(&body);
    let listing_raw = listing(&[json!({
        "id": "1.20.4", "type": "release", "sha1": sha1,
        "url": format!("https://piston-meta.mojang.com/v1/packages/{sha1}/1.20.4.json"),
    })]);
    prepare_with(root, profile, false, |_, path, _| {
        Ok(if path == LIST_PATH {
            listing_raw.clone()
        } else {
            body.clone()
        })
    })
    .unwrap();
    let pinned = {
        let store = cache::Cache::open(root).unwrap();
        store.pin("1.20.4", "release").unwrap().unwrap().sha1
    };
    assert_eq!(pinned, sha1);
    let before = metadata_files(root);

    version_catalog(root, false, |_, _, _| {
        Ok(listing(&[entry(
            "1.20.4",
            "release",
            "a1",
            Some("2023-12-07T12:00:00+00:00"),
        )]))
    })
    .unwrap();

    assert_eq!(metadata_files(root), before);
    let store = cache::Cache::open(root).unwrap();
    assert_eq!(
        store.pin("1.20.4", "release").unwrap().unwrap().sha1,
        pinned
    );
    drop(store);
    assert!(root
        .join("vanilla-metadata-v1/catalog/version_manifest_v2.json")
        .exists());
}

#[test]
fn a_pin_missing_from_the_catalog_is_recorded_once_as_a_typed_gap() {
    let mut catalog = parse(FIXTURE.as_bytes(), CatalogSource::Fixture, None).unwrap();
    assert!(catalog.record_missing_pin("1.20.4"));
    assert!(!catalog.record_missing_pin("1.20.4"));
    assert!(!catalog.record_missing_pin(""));
    assert!(!catalog.record_missing_pin("fixture-release-1.0"));
    assert_eq!(
        catalog.known_gaps,
        [KnownGap {
            id: "1.20.4".into(),
            kind: None,
            reason: GapReason::PinnedVersionMissing,
            official_metadata_available: false,
        }]
    );
}

#[test]
fn version_kinds_parse_manifest_types_and_keep_unknown_values() {
    for (raw, expected) in [
        ("release", VersionKind::Release),
        ("snapshot", VersionKind::Snapshot),
        ("old_beta", VersionKind::OldBeta),
        ("old_alpha", VersionKind::OldAlpha),
        ("ancient", VersionKind::Unknown("ancient".into())),
    ] {
        assert_eq!(VersionKind::parse(raw), expected);
        let encoded = serde_json::to_vec(&expected).unwrap();
        assert_eq!(
            serde_json::from_slice::<VersionKind>(&encoded).unwrap(),
            expected
        );
    }
    assert!(VersionKind::Release.preparation_supported());
    assert!(VersionKind::Snapshot.preparation_supported());
    for kind in [
        VersionKind::OldBeta,
        VersionKind::OldAlpha,
        VersionKind::Unknown("ancient".into()),
    ] {
        assert!(!kind.preparation_supported());
    }
}

#[test]
fn the_catalog_timestamp_is_rfc3339_utc() {
    assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
    assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(rfc3339(1_704_067_200), "2024-01-01T00:00:00Z");
    assert_eq!(rfc3339(1_704_067_201), "2024-01-01T00:00:01Z");
    assert!(timestamp().ends_with('Z'));
}

#[test]
#[ignore = "live Mojang HTTPS; downloads the public version manifest only"]
fn live_mojang_version_catalog_and_offline_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let live = catalog(temp.path(), false).unwrap();
    assert_eq!(live.source, CatalogSource::Network);
    assert!(!live.versions.is_empty());
    println!(
        "{} versions, {} known gaps, {} releases, fetched {}",
        live.versions.len(),
        live.known_gaps.len(),
        live.versions
            .iter()
            .filter(|version| version.kind == VersionKind::Release)
            .count(),
        live.fetched_at.clone().unwrap_or_default()
    );
    let cached = catalog(temp.path(), true).unwrap();
    assert_eq!(cached.source, CatalogSource::Cache);
    assert_eq!(cached.versions, live.versions);
}
