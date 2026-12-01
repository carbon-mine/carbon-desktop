// SPDX-License-Identifier: MPL-2.0
#[path = "../build/landscapes.rs"]
mod catalog;
use serde_json::{Value, json};
use std::{fs, path::Path};

/// Synthetic catalog root. `poster.jpg` exists so tests only fail for the
/// invariant under test, never for a missing default asset.
fn fixture_root() -> (tempfile::TempDir, std::path::PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("landscapes");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("poster.jpg"), b"fixture").unwrap();
    (temp, root)
}

fn write_catalog(root: &Path, value: &Value) {
    fs::write(root.join("manifest.json"), value.to_string()).unwrap();
}

fn generate(root: &Path) -> Result<(), String> {
    catalog::generate(root, root.join("generated.rs"), None)
}

/// A refused catalog must report an error and must not leave a partially
/// generated Rust source behind.
fn rejected(root: &Path) -> String {
    let error = generate(root).unwrap_err();
    assert!(
        !root.join("generated.rs").exists(),
        "refused catalog wrote output"
    );
    error
}

fn assert_manifest_rejected(manifest: &Value, needle: &str) {
    let (_temp, root) = fixture_root();
    write_catalog(&root, manifest);
    let error = rejected(&root);
    assert!(error.contains(needle), "{manifest}: {error}");
}

fn assert_view_rejected(view: &Value, needle: &str) {
    let (_temp, root) = fixture_root();
    fs::write(root.join("scene.frames"), b"frames").unwrap();
    write_catalog(&root, &json!({"version": 1, "views": [view]}));
    let error = rejected(&root);
    assert!(error.contains(needle), "{view}: {error}");
}

fn generated_entries(view: &Value) -> String {
    let (_temp, root) = fixture_root();
    fs::write(root.join("scene.frames"), b"frames").unwrap();
    write_catalog(&root, &json!({"version": 1, "views": [view]}));
    generate(&root).unwrap();
    fs::read_to_string(root.join("generated.rs")).unwrap()
}

fn still(id: &str) -> Value {
    json!({
        "id": id,
        "family": "valley",
        "name": "Valley",
        "attribution": "Carbon",
        "poster": "poster.jpg",
    })
}

fn animated(id: &str, fps: Value) -> Value {
    json!({
        "id": id,
        "family": "sky",
        "name": "Sky",
        "attribution": "Carbon",
        "poster": "poster.jpg",
        "frames": "scene.frames",
        "fps": fps,
    })
}

#[test]
fn authoring_references_are_explicit_and_finished_assets_need_no_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("design-system/landscapes");
    let tools = temp.path().join("tools/landscapes");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("poster.jpg"), b"fixture").unwrap();
    let build = |spec: Option<Value>| {
        let mut entry = json!({"id":"unrelated-name","family":"valley","name":"Valley","attribution":"Carbon","poster":"poster.jpg"});
        if let Some(source) = spec {
            entry["bake"] = source;
        }
        fs::write(
            root.join("manifest.json"),
            json!({"version":1,"views":[entry]}).to_string(),
        )
        .unwrap();
        catalog::generate(&root, temp.path().join("generated.rs"), None)
    };
    build(None).unwrap();
    fs::create_dir_all(&tools).unwrap();
    fs::write(
        tools.join("sources.json"),
        r#"{"farm":{"cameras":{"above":{}}}}"#,
    )
    .unwrap();

    build(Some(json!({"source":"farm","camera":"above"}))).unwrap();
    for (source, camera) in [("missing", "above"), ("farm", "absent")] {
        assert!(
            build(Some(json!({"source":source,"camera":camera})))
                .unwrap_err()
                .contains("Unknown authoring source or camera")
        );
    }
}

#[test]
fn sixty_hz_packs_are_supported_and_the_rate_is_bounded() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("poster.jpg"), b"fixture").unwrap();
    fs::write(root.join("scene.frames"), b"fixture").unwrap();
    for (fps, valid) in [
        (0, false),
        (24, true),
        (30, true),
        (48, true),
        (60, true),
        (61, false),
    ] {
        let view = json!({"id":"sky","family":"sky","name":"Sky","attribution":"Fixture","poster":"poster.jpg","frames":"scene.frames","fps":fps,"playback":"loop"});
        fs::write(
            root.join("manifest.json"),
            json!({"version":1,"views":[view]}).to_string(),
        )
        .unwrap();
        assert_eq!(
            catalog::generate(root, root.join("generated.rs"), None).is_ok(),
            valid,
            "{fps}"
        );
    }
}

#[test]
fn corrupt_manifest_documents_are_refused_without_output() {
    // Invalid or truncated JSON, wrong top-level shapes, trailing content.
    for (raw, needle) in [
        ("", "EOF while parsing"),
        ("{", "EOF while parsing"),
        ("[]", "invalid length"),
        ("null", "invalid type"),
        (r#"{"version":1,"views":[}"#, "expected"),
        (
            r#"{"version":1,"views":[]} trailing"#,
            "trailing characters",
        ),
        (r#"{"version":1,"views":{}}"#, "invalid type"),
        (r#"{"version":1,"views":null}"#, "invalid type"),
    ] {
        let (_temp, root) = fixture_root();
        fs::write(root.join("manifest.json"), raw).unwrap();
        let error = rejected(&root);
        assert!(error.contains(needle), "{raw:?}: {error}");
    }

    // Non-UTF-8 bytes inside an otherwise shaped document.
    let (_temp, root) = fixture_root();
    fs::write(
        root.join("manifest.json"),
        b"{\"version\":1,\"views\":[\"\xff\"]}",
    )
    .unwrap();
    assert!(!rejected(&root).is_empty());

    // Missing manifest file and a manifest path that is a directory.
    let (_temp, root) = fixture_root();
    assert!(!rejected(&root).is_empty());
    let (_temp, root) = fixture_root();
    fs::create_dir(root.join("manifest.json")).unwrap();
    assert!(!rejected(&root).is_empty());
}

#[test]
fn manifest_schema_bounds_are_exact() {
    // `deny_unknown_fields` on the catalog, view and authoring records.
    for manifest in [
        json!({"version": 1, "views": [still("sky")], "extra": true}),
        json!({"version": 1, "views": [{
            "id": "sky", "family": "sky", "name": "Sky",
            "attribution": "Carbon", "poster": "poster.jpg", "extra": true
        }]}),
        json!({"version": 1, "views": [{
            "id": "sky", "family": "sky", "name": "Sky",
            "attribution": "Carbon", "poster": "poster.jpg",
            "bake": {"source": "farm", "camera": "above", "extra": true}
        }]}),
    ] {
        assert_manifest_rejected(&manifest, "unknown field");
    }

    // Missing required catalog or view fields.
    for manifest in [
        json!({"views": [still("sky")]}),
        json!({"version": 1}),
        json!({"version": 1, "views": [{"id": "sky", "family": "sky"}]}),
        json!({"version": 1, "views": [{
            "id": "sky", "family": "sky", "name": "Sky", "attribution": "Carbon"
        }]}),
    ] {
        assert_manifest_rejected(&manifest, "missing field");
    }

    // Version must be exactly the integer 1; empty catalogs are refused.
    for version in [json!(0), json!(2), json!(255), json!(65535)] {
        assert_manifest_rejected(
            &json!({"version": version, "views": [still("sky")]}),
            "Expected a populated version 1 landscape catalog",
        );
    }
    for version in [json!(65536), json!(-1), json!(1.0), json!("1")] {
        assert_manifest_rejected(&json!({"version": version, "views": [still("sky")]}), "");
    }
    assert_manifest_rejected(
        &json!({"version": 1, "views": []}),
        "Expected a populated version 1 landscape catalog",
    );
}

#[test]
fn identity_titles_and_attributions_are_validated() {
    for id in [
        "",
        "Sky",
        "sky_blue",
        "sky--blue",
        "-sky",
        "sky-",
        "sky blue",
        "sky.blue",
        "sky/blue",
        "sk\u{e9}y",
        "sky-41\u{0}",
    ] {
        assert_view_rejected(&still(id), "Invalid identity, title or attribution");
    }
    for family in ["", "Sky", "deep_sky", "-sky", "sky-"] {
        let mut view = still("sky-01");
        view["family"] = json!(family);
        assert_view_rejected(&view, "Invalid identity, title or attribution");
    }
    for (field, value) in [
        ("name", json!("")),
        ("name", json!("   \t\n")),
        ("attribution", json!("")),
        ("attribution", json!("  ")),
    ] {
        let mut view = still("sky-01");
        view[field] = value;
        assert_view_rejected(&view, "Invalid identity, title or attribution");
    }

    // Identifiers remain deterministic: repeated ids are refused even when
    // every individual field is well formed.
    let (_temp, root) = fixture_root();
    write_catalog(
        &root,
        &json!({"version": 1, "views": [still("sky-01"), still("sky-01")]}),
    );
    assert!(rejected(&root).contains("Invalid identity, title or attribution"));

    // Lowercase ascii ids and families with single dashes stay valid.
    for id in ["a", "a-0", "sky-01", "deep-sky-2"] {
        let mut view = still(id);
        view["family"] = json!("deep-sky-2");
        generated_entries(&view);
    }
}

#[test]
fn motion_and_playback_bounds_are_validated() {
    // Frames and fps must appear together, with fps in 1..=60.
    let mut frames_without_fps = animated("sky-01", Value::Null);
    frames_without_fps.as_object_mut().unwrap().remove("fps");
    assert_view_rejected(
        &frames_without_fps,
        "Expected motion frames with 1-60 fps, or a still poster",
    );

    let mut fps_without_frames = still("sky-01");
    fps_without_frames["fps"] = json!(30);
    assert_view_rejected(
        &fps_without_frames,
        "Expected motion frames with 1-60 fps, or a still poster",
    );

    for fps in [0, 61, 255] {
        assert_view_rejected(
            &animated("sky-01", json!(fps)),
            "Expected motion frames with 1-60 fps, or a still poster",
        );
    }
    for fps in [json!(256), json!(-1), json!(30.5), json!("30")] {
        assert_view_rejected(&animated("sky-01", fps), "");
    }
    for fps in [1, 24, 60] {
        generated_entries(&animated("sky-01", json!(fps)));
    }

    // Playback is either absent (forward playback of stills) or an explicit
    // loop over an animated pack.
    for playback in [json!("bounce"), json!("forward"), json!("")] {
        let mut view = animated("sky-01", json!(30));
        view["playback"] = playback;
        assert_view_rejected(&view, "Invalid playback mode");
    }
    assert_view_rejected(
        &{
            let mut view = animated("sky-01", json!(30));
            view["playback"] = json!(1);
            view
        },
        "invalid type",
    );
    let mut looped_still = still("sky-01");
    looped_still["playback"] = json!("loop");
    assert_view_rejected(&looped_still, "Invalid playback mode");

    let mut looped = animated("sky-01", json!(30));
    looped["playback"] = json!("loop");
    assert!(generated_entries(&looped).contains(", fps:30, forward:true"));
    assert!(generated_entries(&animated("sky-01", json!(30))).contains(", fps:30, forward:false"));
}

/// Why a backslash name is refused depends on the platform: `\` separates path
/// components on Windows, so the single bundled asset filename check rejects
/// the name outright. On Unix `\` is an ordinary filename byte, so the name is
/// still a single component and is refused later, as a missing regular file.
/// Both are refusals; only the reported reason differs.
const BACKSLASH_REFUSAL: &str = if cfg!(windows) {
    "Expected a local bundled asset name"
} else {
    "Missing regular bundled asset"
};

#[test]
fn asset_references_must_be_single_bundled_local_files() {
    let traversal = [
        "",
        ".",
        "..",
        "../escape.jpg",
        "../poster.jpg",
        "nested/poster.jpg",
        "nested/../poster.jpg",
        "/tmp/poster.jpg",
    ];
    for name in traversal {
        let mut view = still("sky-01");
        view["poster"] = json!(name);
        assert_view_rejected(&view, "Expected a local bundled asset name");

        let mut animated_view = animated("sky-01", json!(30));
        animated_view["frames"] = json!(name);
        assert_view_rejected(&animated_view, "Expected a local bundled asset name");
    }

    // Backslash names are refused on every platform, for the platform's reason.
    for name in ["..\\escape.jpg", "nested\\poster.jpg"] {
        let mut view = still("sky-01");
        view["poster"] = json!(name);
        assert_view_rejected(&view, BACKSLASH_REFUSAL);

        let mut animated_view = animated("sky-01", json!(30));
        animated_view["frames"] = json!(name);
        assert_view_rejected(&animated_view, BACKSLASH_REFUSAL);
    }

    // An escape target that really exists one level above the catalog root is
    // still refused: only names, not resolved paths, are trusted.
    let (_temp, root) = fixture_root();
    fs::write(root.parent().unwrap().join("escape.jpg"), b"outside").unwrap();
    let mut view = still("sky-01");
    view["poster"] = json!("../escape.jpg");
    write_catalog(&root, &json!({"version": 1, "views": [view]}));
    assert!(rejected(&root).contains("Expected a local bundled asset name"));

    // Non-bundled names that resolve inside the root but are not regular
    // files are refused.
    for name in ["missing.jpg", "folder"] {
        let (_temp, root) = fixture_root();
        fs::write(root.join("scene.frames"), b"frames").unwrap();
        if name == "folder" {
            fs::create_dir(root.join("folder")).unwrap();
        }
        let mut view = still("sky-01");
        view["poster"] = json!(name);
        write_catalog(&root, &json!({"version": 1, "views": [view]}));
        assert!(
            rejected(&root).contains("Missing regular bundled asset"),
            "{name}"
        );
    }

    // A symlink inside the root pointing at a real outside file is not a
    // regular bundled asset. Creation can require privileges, so skip the
    // assertion when the platform refuses to make the link.
    let (_temp, root) = fixture_root();
    let outside = root.parent().unwrap().join("escape.jpg");
    fs::write(&outside, b"outside").unwrap();
    if make_file_symlink(&outside, &root.join("linked.jpg")).is_ok() {
        let mut view = still("sky-01");
        view["poster"] = json!("linked.jpg");
        write_catalog(&root, &json!({"version": 1, "views": [view]}));
        assert!(rejected(&root).contains("Missing regular bundled asset"));
    }

    // Dotted but single-component names remain valid bundled assets.
    let (_temp, root) = fixture_root();
    fs::write(root.join("poster.v2.jpg"), b"fixture").unwrap();
    let mut view = still("sky-01");
    view["poster"] = json!("poster.v2.jpg");
    write_catalog(&root, &json!({"version": 1, "views": [view]}));
    generate(&root).unwrap();
}

#[cfg(unix)]
fn make_file_symlink(source: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(source, link)
}

#[cfg(windows)]
fn make_file_symlink(source: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(source, link)
}

#[test]
fn valid_catalogs_generate_deterministic_bundled_entries() {
    let (_temp, root) = fixture_root();
    fs::write(root.join("scene.frames"), b"frames").unwrap();
    let manifest = json!({"version": 1, "views": [
        still("dusk-valley"),
        {
            "id": "sky-loop",
            "family": "sky",
            "name": "Sky",
            "attribution": "Carbon",
            "poster": "poster.jpg",
            "frames": "scene.frames",
            "fps": 60,
            "playback": "loop"
        },
        {
            "id": "stars-30",
            "family": "stars",
            "name": "Stars",
            "attribution": "Carbon",
            "poster": "poster.jpg",
            "frames": "scene.frames",
            "fps": 30
        }
    ]});
    write_catalog(&root, &manifest);
    generate(&root).unwrap();
    let first = fs::read(root.join("generated.rs")).unwrap();
    let generated = std::str::from_utf8(&first).unwrap();

    assert!(generated.starts_with('['));
    assert!(generated.ends_with(']'));
    assert_eq!(generated.matches("Landscape(&Scene").count(), 3);

    let bundled = |name: &str| {
        format!(
            "include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../design-system/landscapes/\", {name:?}))"
        )
    };
    assert!(generated.contains(&format!(
        "id:\"dusk-valley\", family:\"valley\", name:\"Valley\", attribution:\"Carbon\", poster:{}, motion:None, fps:0, forward:false",
        bundled("poster.jpg")
    )));
    assert!(generated.contains(&format!(
        "id:\"sky-loop\", family:\"sky\", name:\"Sky\", attribution:\"Carbon\", poster:{}, motion:Some({}), fps:60, forward:true",
        bundled("poster.jpg"),
        bundled("scene.frames")
    )));
    assert!(generated.contains(&format!(
        "id:\"stars-30\", family:\"stars\", name:\"Stars\", attribution:\"Carbon\", poster:{}, motion:Some({}), fps:30, forward:false",
        bundled("poster.jpg"),
        bundled("scene.frames")
    )));

    // Manifest order is preserved in the generated slice.
    let order: Vec<usize> = ["dusk-valley", "sky-loop", "stars-30"]
        .iter()
        .map(|id| generated.find(&format!("id:{id:?}")).unwrap())
        .collect();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]));

    // Regeneration from identical inputs is byte-for-byte stable.
    generate(&root).unwrap();
    assert_eq!(first, fs::read(root.join("generated.rs")).unwrap());
}

#[test]
fn oversized_manifests_fail_closed() {
    // A valid multi-megabyte catalog whose final entry escapes the root is
    // parsed in full and then refused without writing output.
    let (_temp, root) = fixture_root();
    fs::write(root.join("scene.frames"), b"frames").unwrap();
    let mut views: Vec<Value> = (0..40_000)
        .map(|index| {
            let mut view = animated(&format!("sky-{index}"), json!(30));
            view["family"] = json!("sky");
            view
        })
        .collect();
    views.push(json!({
        "id": "escapee",
        "family": "sky",
        "name": "Escapee",
        "attribution": "Carbon",
        "poster": "../escape.jpg"
    }));
    let document = json!({"version": 1, "views": views});
    let serialized = document.to_string();
    assert!(serialized.len() > 4 * 1024 * 1024);
    fs::write(root.join("manifest.json"), serialized).unwrap();
    assert!(rejected(&root).contains("Expected a local bundled asset name"));

    // An oversized but structurally corrupt document is refused as well.
    let (_temp, root) = fixture_root();
    let mut raw = String::from(r#"{"version":1,"views":["#);
    raw.push_str(&"x".repeat(8 * 1024 * 1024));
    fs::write(root.join("manifest.json"), raw).unwrap();
    assert!(!rejected(&root).is_empty());
}
