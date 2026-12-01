use super::*;
use crate::{prepare_with, verified, Origin, VERSION_LIMIT};
use carbon_profiles::{ProfileAction, VanillaVersion};
use serde_json::{json, Value};
use std::{fs, path::Path};
use uuid::Uuid;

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

/// A named in-place edit of a synthetic version document.
type DocumentEdit = fn(&mut Value);

fn document_with(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut document: Value =
        serde_json::from_slice(&version_document("1.20.4", "release")).unwrap();
    edit(&mut document);
    serde_json::to_vec(&document).unwrap()
}

/// A pin that matches `raw` byte for byte, so only the intended field can fail verification.
fn pin_for(id: &str, kind: &str, raw: &[u8]) -> Pin {
    let sha1 = sha1_hex(raw);
    Pin {
        id: id.to_owned(),
        kind: kind.to_owned(),
        url: format!("https://{LIST_HOST}/v1/packages/{sha1}/{id}.json"),
        sha1,
    }
}

fn pin_with_digest(id: &str, sha1: &str) -> Pin {
    let path = format!("/v1/packages/{sha1}/{id}.json");
    Pin {
        id: id.to_owned(),
        kind: "release".into(),
        url: format!("https://{LIST_HOST}{path}"),
        sha1: sha1.to_owned(),
    }
}

fn traversal_digest() -> String {
    format!("{}0123456789", "../".repeat(10))
}

fn create_profile(root: &Path) -> Uuid {
    carbon_profiles::change(
        root,
        ProfileAction::Create {
            name: "Catalog cache invariants".into(),
            version: VanillaVersion::Release1_20_4,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        },
    )
    .unwrap()
    .last()
    .unwrap()
    .id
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
fn manifest_entries_outside_the_digest_bounds_are_typed_gaps() {
    let cases = [
        ("fixture-upper", "A".repeat(40)),
        ("fixture-short", "a".repeat(39)),
        ("fixture-long", "a".repeat(41)),
        ("fixture-traversal", traversal_digest()),
        ("fixture-dots", ".".repeat(40)),
    ];
    let entries: Vec<Value> = cases
        .iter()
        .map(|(id, sha1)| {
            json!({
                "id": id,
                "type": "release",
                "sha1": sha1,
                "url": format!("https://{LIST_HOST}/v1/packages/{sha1}/{id}.json"),
            })
        })
        .collect();
    let catalog = parse(&listing(&entries), CatalogSource::Network, None).unwrap();
    assert!(catalog.versions.is_empty());
    assert_eq!(catalog.known_gaps.len(), cases.len());
    for (id, _) in &cases {
        assert!(catalog.find(id).is_none(), "{id} became selectable");
        let gap = catalog.known_gaps.iter().find(|gap| gap.id == *id).unwrap();
        assert_eq!(gap.reason, GapReason::InvalidDigest, "{id}");
        assert!(gap.official_metadata_available, "{id}");
        assert_eq!(gap.kind, Some(VersionKind::Release), "{id}");
    }
}

#[test]
fn a_pin_digest_must_be_canonical_and_stay_inside_its_metadata_path() {
    let id = "1.20.4";
    let sha1 = "a".repeat(40);
    let path = format!("/v1/packages/{sha1}/{id}.json");
    let pin = pin_with_digest(id, &sha1);
    assert!(pin.valid());
    assert_eq!(pin.path(), path);
    assert!(valid_digest(&sha1));
    for digest in [
        "A".repeat(40),
        "a".repeat(39),
        "a".repeat(41),
        "g".repeat(40),
        String::new(),
        traversal_digest(),
    ] {
        assert!(!valid_digest(&digest), "{digest}");
        // Even a manifest URL that copies the traversing path verbatim is refused.
        let candidate = pin_with_digest(id, &digest);
        assert!(!candidate.valid(), "{}", candidate.sha1);
    }

    let escaping = pin_with_digest(id, &traversal_digest());
    assert!(escaping.path().contains(".."));
    assert!(!escaping.valid());

    for url in [
        format!("https://{LIST_HOST}{path}?query=1"),
        format!("https://{LIST_HOST}{path}#fragment"),
        format!("http://{LIST_HOST}{path}"),
        format!("https://example.org{path}"),
        format!("https://{LIST_HOST}/v1/packages/{sha1}/1.21.1.json"),
    ] {
        let mut candidate = pin_with_digest(id, &sha1);
        candidate.url = url.clone();
        assert!(!candidate.valid(), "{url}");
    }
    assert!(!pin_with_digest("", &sha1).valid());
}

#[test]
fn asset_index_and_client_descriptors_refuse_bad_digests_and_zero_sizes() {
    let profile = Uuid::new_v4();
    let cases: [(&str, DocumentEdit); 8] = [
        ("uppercase asset digest", |document| {
            document["assetIndex"]["sha1"] = json!(format!("A2{}", "0".repeat(38)));
        }),
        ("short asset digest", |document| {
            document["assetIndex"]["sha1"] = json!(format!("a2{}", "0".repeat(37)));
        }),
        ("long asset digest", |document| {
            document["assetIndex"]["sha1"] = json!(format!("a2{}", "0".repeat(39)));
        }),
        ("traversing asset digest", |document| {
            document["assetIndex"]["sha1"] = json!(format!("{}0123456789", "../".repeat(10)));
        }),
        ("zero asset bytes", |document| {
            document["assetIndex"]["size"] = json!(0);
        }),
        ("uppercase client digest", |document| {
            document["downloads"]["client"]["sha1"] = json!(format!("C1{}", "0".repeat(38)));
        }),
        ("zero client bytes", |document| {
            document["downloads"]["client"]["size"] = json!(0);
        }),
        ("zero java major", |document| {
            document["javaVersion"]["majorVersion"] = json!(0);
        }),
    ];
    for (label, edit) in cases {
        let raw = document_with(edit);
        let pin = pin_for("1.20.4", "release", &raw);
        let error = verified(&raw, &pin, profile, Origin::Network).unwrap_err();
        assert_eq!(
            error,
            "The verified version metadata contains inconsistent version or download information.",
            "{label}"
        );
    }
}

#[test]
fn a_version_document_outside_its_digest_and_size_bounds_is_refused() {
    let profile = Uuid::new_v4();
    let raw = version_document("1.20.4", "release");
    let pin = pin_for("1.20.4", "release", &raw);
    let prepared = verified(&raw, &pin, profile, Origin::Network).unwrap();
    assert_eq!(
        (
            prepared.version.as_str(),
            prepared.asset_index_bytes,
            prepared.client_bytes,
            prepared.library_count,
            prepared.origin,
        ),
        ("1.20.4", 512, 1024, 1, Origin::Network)
    );

    // A body that is one byte longer no longer matches the advertised SHA-1 and length.
    let mut appended = raw.clone();
    appended.push(b' ');
    assert!(verified(&appended, &pin, profile, Origin::Network).is_err());

    // A body over the bound is refused even when its digest matches the pin exactly.
    let oversized = vec![b' '; VERSION_LIMIT as usize + 1];
    let oversized_pin = pin_for("1.20.4", "release", &oversized);
    let error = verified(&oversized, &oversized_pin, profile, Origin::Network).unwrap_err();
    assert!(error.contains("SHA-1 check"), "{error}");
}

#[test]
fn oversized_cached_catalog_bodies_and_records_are_ignored_offline() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let raw = listing(&[entry(
        "1.20.4",
        "release",
        "a1",
        Some("2023-12-07T12:00:00+00:00"),
    )]);
    version_catalog(root, false, |_, _, _| Ok(raw.clone())).unwrap();
    let dir = root.join("vanilla-metadata-v1/catalog");
    let body = dir.join("version_manifest_v2.json");
    let sidecar = dir.join("version_manifest_v2.meta.json");
    let offline = || version_catalog(root, true, |_, _, _| panic!("offline catalog request"));
    assert_eq!(offline().unwrap().source, CatalogSource::Cache);

    // A cached body past the manifest bound is not even read.
    fs::write(&body, vec![b' '; LIST_LIMIT as usize + 1]).unwrap();
    let fallback = offline().unwrap();
    assert_eq!(fallback.source, CatalogSource::Fixture);
    assert!(fallback.find("1.20.4").is_none());

    // A record past its own bound is ignored without trusting the body beside it.
    fs::write(&body, &raw).unwrap();
    fs::write(&sidecar, vec![b' '; META_LIMIT as usize + 1]).unwrap();
    assert_eq!(offline().unwrap().source, CatalogSource::Fixture);

    // Restoring both rewinds to the verified cache.
    let record = serde_json::to_vec(&json!({
        "sha256": hex::encode(Sha256::digest(&raw)),
        "fetchedAt": "2024-01-01T00:00:00Z",
        "source": "network",
        "bytes": raw.len(),
    }))
    .unwrap();
    fs::write(&sidecar, record).unwrap();
    assert_eq!(offline().unwrap().source, CatalogSource::Cache);
}

#[test]
fn offline_cached_installs_refuse_traversing_pins_and_unbounded_objects() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let profile = create_profile(root);
    let body = version_document("1.20.4", "release");
    let sha1 = sha1_hex(&body);
    let listing_raw = listing(&[json!({
        "id": "1.20.4", "type": "release", "sha1": sha1,
        "url": format!("https://{LIST_HOST}/v1/packages/{sha1}/1.20.4.json"),
    })]);
    prepare_with(root, profile, false, |_, path, _| {
        Ok(if path == LIST_PATH {
            listing_raw.clone()
        } else {
            body.clone()
        })
    })
    .unwrap();
    let offline = || {
        prepare_with(root, profile, true, |_, _, _| {
            panic!("offline install request")
        })
    };
    assert_eq!(offline().unwrap().origin, Origin::Cache);

    let object = root.join("vanilla-metadata-v1/objects").join(&sha1);
    let pointer = root.join("vanilla-metadata-v1/versions/1.20.4.json");
    let stored = fs::read(&object).unwrap();

    // Past the version body bound the cached object is treated as missing.
    fs::write(&object, vec![b' '; VERSION_LIMIT as usize + 1]).unwrap();
    assert!(offline().is_err());

    // Inside the bound, a body that no longer matches the pin is refused.
    let mut damaged = stored.clone();
    damaged[0] ^= 1;
    fs::write(&object, damaged).unwrap();
    assert!(offline().is_err());

    fs::write(&object, &stored).unwrap();
    assert_eq!(offline().unwrap().origin, Origin::Cache);

    // A cached pin whose digest would traverse the object directory is never trusted.
    let record: Value = serde_json::from_slice(&fs::read(&pointer).unwrap()).unwrap();
    let mut escaping = record.clone();
    escaping["sha1"] = json!(traversal_digest());
    fs::write(&pointer, serde_json::to_vec(&escaping).unwrap()).unwrap();
    assert!(cache::Cache::open(root)
        .unwrap()
        .pin("1.20.4", "release")
        .unwrap()
        .is_none());
    assert!(offline().is_err());

    fs::write(&pointer, serde_json::to_vec(&record).unwrap()).unwrap();
    assert_eq!(offline().unwrap().origin, Origin::Cache);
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
