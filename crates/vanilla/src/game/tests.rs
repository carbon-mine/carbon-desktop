use super::report::{
    game_file_store_summary, GameFileStoreState, GameFileStoreSummary, PLAN_PATH_LIMIT,
};
use super::*;
use carbon_profiles::{ProfileAction, VanillaVersion};
use serde_json::{json, Value};
use std::path::Path;
#[cfg(any(windows, target_os = "linux"))]
use std::{collections::HashMap, fs, io::Cursor};
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
use std::{
    io,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Name the phase the witness is in, so a Linux lock failure reports where it happened.
#[cfg(target_os = "linux")]
fn lock_phase(phase: &'static str) -> &'static str {
    super::lock_diagnostics::set_phase(phase);
    phase
}

/// Name the phase the witness is in, so a Linux lock failure reports where it happened.
#[cfg(target_os = "windows")]
fn lock_phase(phase: &'static str) -> &'static str {
    phase
}

/// The phase and outcome of the most recent preparation lock attempt.
#[cfg(target_os = "linux")]
fn lock_context(_phase: &str) -> String {
    super::lock_diagnostics::last()
}

/// The phase and outcome of the most recent preparation lock attempt.
#[cfg(target_os = "windows")]
fn lock_context(phase: &str) -> String {
    format!("phase={phase} lock=not-instrumented")
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha1::digest(bytes))
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn tree_snapshot(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, snapshot: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let relative = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                snapshot.insert(format!("{relative}/"), Vec::new());
                walk(base, &path, snapshot);
            } else {
                assert!(meta.is_file(), "unexpected entry {}", path.display());
                snapshot.insert(relative, fs::read(&path).unwrap());
            }
        }
    }
    let mut snapshot = std::collections::BTreeMap::new();
    walk(root, root, &mut snapshot);
    snapshot
}

/// Every leftover staged-object scratch file below `root`.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn part_entries(root: &Path) -> Vec<String> {
    tree_snapshot(root)
        .into_keys()
        .filter(|path| path.ends_with(".game-part"))
        .collect()
}

/// Sorted file names of the shared game-file activation receipts.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn active_entries(root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(root.join("game-files-v1/active")) else {
        return Vec::new();
    };
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn file(bytes: &[u8], name: &str, kind: &str) -> Value {
    let hash = digest(bytes);
    let url = match kind {
        "library" => format!("https://libraries.minecraft.net/{name}"),
        "index" => format!("https://piston-meta.mojang.com/v1/packages/{hash}/{name}.json"),
        _ => format!("https://piston-data.mojang.com/v1/objects/{hash}/{name}"),
    };
    json!({"id":name,"path":name,"size":bytes.len(),"sha1":hash,"url":url})
}
struct Fixture {
    #[cfg(any(windows, target_os = "linux"))]
    temp: tempfile::TempDir,
    #[cfg(any(windows, target_os = "linux"))]
    profile: Uuid,
    info: PreparedVersion,
    doc: Value,
    index: Vec<u8>,
    #[cfg(any(windows, target_os = "linux"))]
    bytes: HashMap<String, Vec<u8>>,
}
impl Fixture {
    fn new() -> Self {
        Self::with_legacy_natives(true)
    }
    fn with_legacy_natives(legacy: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let profile = create(root, VanillaVersion::Release1_20_4);
        let platform = fixture_platform();
        let os = platform.label().split('-').next().unwrap().to_owned();
        let asset = b"shared asset".to_vec();
        let index=serde_json::to_vec(&json!({"objects":{"first":{"hash":digest(&asset),"size":asset.len()},"alias":{"hash":digest(&asset),"size":asset.len()}}})).unwrap();
        let client = b"test client".to_vec();
        let lib = b"selected library".to_vec();
        let native = b"native classifier".to_vec();
        let log = b"logging".to_vec();
        let mut doc = json!({"id":"1.20.4","type":"release","javaVersion":{"majorVersion":17},"downloads":{"client":file(&client,"client.jar","data")},
            "assetIndex":file(&index,"12","index"),"logging":{"client":{"file":file(&log,"logging.xml","data")}},
            "libraries":[{"downloads":{"artifact":file(&lib,"a/base.jar","library")}},{"rules":[{"action":"allow","os":{"name":os}}],
                "downloads":{"artifact":file(&lib,"b/alias.jar","library"),"classifiers":{"native-64":file(&native,"c/native.jar","library"), "native-32":file(&native,"c/native.jar","library")}},
                "natives":{os:"native-${arch}"}},{"rules":[{"action":"allow","os":{"name":"osx"}}],"downloads":{"artifact":file(b"other","osx/apple.jar","library")}}]});
        if !legacy {
            doc["libraries"][1]
                .as_object_mut()
                .unwrap()
                .remove("natives");
            doc["libraries"][2] =
                json!({"downloads":{"artifact":file(&native,"c/native.jar","library")}});
        }
        let raw = serde_json::to_vec(&doc).unwrap();
        let sha = digest(&raw);
        let listing=serde_json::to_vec(&json!({"versions":[{"id":"1.20.4","type":"release","sha1":sha,"url":format!("https://piston-meta.mojang.com/v1/packages/{sha}/1.20.4.json")}]})).unwrap();
        let info = crate::prepare_with(root, profile, false, |_, p, _| {
            Ok(if p == crate::LIST_PATH {
                listing.clone()
            } else {
                raw.clone()
            })
        })
        .unwrap();
        #[cfg(any(windows, target_os = "linux"))]
        let bytes = [client, lib, native, log, asset, index.clone()]
            .into_iter()
            .map(|b| (digest(&b), b))
            .collect();
        Self {
            #[cfg(any(windows, target_os = "linux"))]
            temp,
            #[cfg(any(windows, target_os = "linux"))]
            profile,
            info,
            doc,
            index,
            #[cfg(any(windows, target_os = "linux"))]
            bytes,
        }
    }
    #[cfg(any(windows, target_os = "linux"))]
    fn store_plan(&self) -> (Store, Plan) {
        let root = self.temp.path();
        let cache = cache::Cache::open(root).unwrap();
        let store = Store::open(root, cache.client_dir().unwrap()).unwrap();
        drop(cache);
        let plan = Plan::version(
            &self.info,
            &serde_json::to_vec(&self.doc).unwrap(),
            Platform::current().unwrap(),
        )
        .unwrap();
        cache::publish(
            &store.object(&plan.index, &plan.client_sha1).unwrap(),
            &self.index,
        )
        .unwrap();
        resolve(root, self.profile, true, Platform::current().unwrap()).unwrap()
    }
    #[cfg(any(windows, target_os = "linux"))]
    fn fetch(&self, o: &Object) -> Result<Box<dyn Read + Send>, String> {
        Ok(Box::new(Cursor::new(self.bytes[&o.sha1].clone())))
    }
}

fn report_fixture() -> (tempfile::TempDir, Uuid, String, String) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let base = root.join("game-files-v1");
    std::fs::create_dir_all(base.join("generations")).unwrap();
    std::fs::create_dir_all(base.join("active")).unwrap();
    std::fs::create_dir_all(base.join("objects")).unwrap();

    let platform = "linux-x86_64".to_owned();
    let pin = digest(b"report manifest");
    let client = digest(b"report client");
    let payload = digest(b"report payload");
    let index = digest(b"report index");
    let manifest = json!({
        "format": 1,
        "version": "1.20.4",
        "metadataSha1": &pin,
        "platform": &platform,
        "clientSha1": &client,
        "classpath": ["libraries/report.jar"],
        "nativeArchives": [],
        "paths": {
            "versions/1.20.4/1.20.4.jar": &client,
            "libraries/report.jar": &payload,
            "assets/indexes/12.json": &index
        }
    });
    std::fs::write(
        base.join("generations")
            .join(format!("{platform}-{pin}.json")),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::create_dir_all(base.join("objects").join(&payload[..2])).unwrap();
    std::fs::write(
        base.join("objects").join(&payload[..2]).join(&payload),
        b"report payload",
    )
    .unwrap();

    let profile = Uuid::new_v4();
    let receipt = json!({
        "format": 1,
        "profileId": &profile,
        "version": "1.20.4",
        "metadataSha1": &pin,
        "platform": &platform
    });
    std::fs::write(
        base.join("active").join(format!("{profile}.json")),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();

    (temp, profile, pin, platform)
}

fn summary(root: &Path) -> GameFileStoreSummary {
    game_file_store_summary(root, || false).expect("a non-cancelled snapshot completes")
}

#[test]
fn game_file_store_summary_distinguishes_absent_malformed_and_missing_entries() {
    let absent = tempfile::tempdir().unwrap();
    let report = summary(absent.path());
    assert_eq!(report.state, GameFileStoreState::NotPrepared);
    assert!(!absent.path().join("game-files-v1").exists());
    assert_eq!(report.generations.scanned, 0);
    assert_eq!(report.receipts.scanned, 0);
    assert_eq!(report.objects.referenced, 0);

    let (fixture, profile, pin, platform) = report_fixture();
    let root = fixture.path();
    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Readable);
    assert_eq!(report.generations.scanned, 1);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.receipts.scanned, 1);
    assert_eq!(report.receipts.present_unverified, 1);
    assert_eq!(report.objects.referenced, 2);
    assert_eq!(report.objects.unique, 2);
    assert_eq!(report.objects.present_unverified, 1);
    assert_eq!(report.objects.missing, 1);
    assert_eq!(report.objects.deferred, 1);

    let mismatched = Uuid::new_v4();
    let mismatched_path = root.join(format!("game-files-v1/active/{mismatched}.json"));
    std::fs::write(
        &mismatched_path,
        serde_json::to_vec(&json!({
            "format": 1,
            "profileId": mismatched,
            "version": "1.20.3",
            "metadataSha1": &pin,
            "platform": &platform
        }))
        .unwrap(),
    )
    .unwrap();
    let report = summary(root);
    assert_eq!(report.receipts.malformed_generation, 1);
    assert_eq!(report.state, GameFileStoreState::Readable);
    std::fs::remove_file(mismatched_path).unwrap();

    let no_client = digest(b"generation without canonical client");
    let no_client_path = root.join(format!(
        "game-files-v1/generations/{platform}-{no_client}.json"
    ));
    std::fs::write(
        &no_client_path,
        serde_json::to_vec(&json!({
            "format": 1,
            "version": "1.20.4",
            "metadataSha1": &no_client,
            "platform": &platform,
            "clientSha1": digest(b"unreferenced client"),
            "classpath": [],
            "nativeArchives": [],
            "paths": {"libraries/report.jar": digest(b"report payload")}
        }))
        .unwrap(),
    )
    .unwrap();
    let report = summary(root);
    assert_eq!(report.generations.malformed, 1);
    std::fs::remove_file(no_client_path).unwrap();

    std::fs::write(
        root.join("game-files-v1/generations/not-a-manifest.json"),
        b"not json",
    )
    .unwrap();
    std::fs::write(
        root.join(format!("game-files-v1/active/{}.json", Uuid::new_v4())),
        b"not json",
    )
    .unwrap();
    let report = summary(root);
    assert_eq!(report.generations.malformed, 1);
    assert_eq!(report.receipts.malformed, 1);
    assert_eq!(report.state, GameFileStoreState::Readable);

    let missing = Uuid::new_v4();
    std::fs::write(
        root.join(format!("game-files-v1/active/{missing}.json")),
        serde_json::to_vec(&json!({
            "format": 1,
            "profileId": missing,
            "version": "1.20.4",
            "metadataSha1": digest(b"absent generation"),
            "platform": platform
        }))
        .unwrap(),
    )
    .unwrap();
    let report = summary(root);
    assert_eq!(report.receipts.missing_generation, 1);

    let generation_dir = root.join("game-files-v1/generations");
    std::fs::remove_dir_all(&generation_dir).unwrap();
    std::fs::write(&generation_dir, b"not a directory").unwrap();
    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Unavailable);

    let json = serde_json::to_string(&summary(root)).unwrap();
    assert!(!json.contains(root.to_str().unwrap()));
    assert!(!json.contains(&profile.to_string()));
    assert!(!json.contains(&pin));
}

#[cfg(unix)]
#[test]
fn game_file_store_summary_refuses_a_linked_game_root() {
    use std::os::unix::fs::symlink;

    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(outside.path().join("game-files-v1/generations")).unwrap();
    std::fs::write(
        outside
            .path()
            .join("game-files-v1/generations/private.json"),
        b"outside",
    )
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    symlink(
        outside.path().join("game-files-v1"),
        root.path().join("game-files-v1"),
    )
    .unwrap();

    let report = summary(root.path());
    assert_eq!(report.state, GameFileStoreState::Unavailable);
    assert_eq!(report.generations.scanned, 0);
}

#[test]
fn game_file_store_summary_accepts_repeated_paths_at_the_writer_limit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let base = root.join("game-files-v1");
    std::fs::create_dir_all(base.join("generations")).unwrap();
    std::fs::create_dir_all(base.join("active")).unwrap();
    std::fs::create_dir_all(base.join("objects")).unwrap();

    let platform = "linux-x86_64";
    let pin = digest(b"repeated path manifest");
    let client = digest(b"repeated path client");
    let payload = digest(b"repeated path payload");
    let mut paths = std::collections::BTreeMap::new();
    paths.insert("versions/1.20.4/1.20.4.jar".to_owned(), client.clone());
    let mut index = 0;
    while paths.len() < PLAN_PATH_LIMIT {
        paths.insert(
            format!("assets/objects/repeated/{index}.jar"),
            payload.clone(),
        );
        index += 1;
    }
    let manifest = json!({
        "format": 1,
        "version": "1.20.4",
        "metadataSha1": &pin,
        "platform": platform,
        "clientSha1": &client,
        "classpath": [],
        "nativeArchives": [],
        "paths": paths
    });
    std::fs::write(
        base.join("generations")
            .join(format!("{platform}-{pin}.json")),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Readable);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 0);
    assert_eq!(report.objects.unique, 1);
    assert_eq!(report.objects.referenced, PLAN_PATH_LIMIT - 1);
    assert!(!report.objects.truncated);
}

#[test]
fn game_file_store_summary_accepts_writer_length_library_suffix() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let base = root.join("game-files-v1");
    std::fs::create_dir_all(base.join("generations")).unwrap();
    std::fs::create_dir_all(base.join("active")).unwrap();
    std::fs::create_dir_all(base.join("objects")).unwrap();

    let platform = "linux-x86_64";
    let client = digest(b"long suffix client");
    let write_generation = |pin: &str, library: &str| {
        let mut paths = std::collections::BTreeMap::new();
        paths.insert("versions/1.20.4/1.20.4.jar".to_owned(), client.clone());
        paths.insert(library.to_owned(), digest(b"long suffix payload"));
        let manifest = json!({
            "format": 1,
            "version": "1.20.4",
            "metadataSha1": pin,
            "platform": platform,
            "clientSha1": &client,
            "classpath": [library],
            "nativeArchives": [],
            "paths": paths
        });
        std::fs::write(
            base.join("generations")
                .join(format!("{platform}-{pin}.json")),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    };

    let pin = digest(b"long suffix manifest");
    let library = format!("libraries/{}", "a".repeat(512));
    write_generation(&pin, &library);
    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Readable);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 0);

    let overlong_pin = digest(b"overlong suffix manifest");
    write_generation(&overlong_pin, &format!("libraries/{}", "a".repeat(513)));
    let report = summary(root);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 1);

    let traversal_pin = digest(b"traversal suffix manifest");
    write_generation(&traversal_pin, "libraries/../escape.jar");
    let report = summary(root);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 2);
}

#[test]
fn game_file_store_summary_accepts_writer_length_index_and_log_names() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let base = root.join("game-files-v1");
    std::fs::create_dir_all(base.join("generations")).unwrap();
    std::fs::create_dir_all(base.join("active")).unwrap();
    std::fs::create_dir_all(base.join("objects")).unwrap();

    let platform = "linux-x86_64";
    let client = digest(b"long named client");
    let write_generation = |pin: &str, index_id: &str, log_id: &str| {
        let mut paths = std::collections::BTreeMap::new();
        paths.insert("versions/1.20.4/1.20.4.jar".to_owned(), client.clone());
        paths.insert(
            format!("assets/indexes/{index_id}.json"),
            digest(b"long index payload"),
        );
        paths.insert(
            format!("assets/log_configs/{log_id}"),
            digest(b"long log payload"),
        );
        let manifest = json!({
            "format": 1,
            "version": "1.20.4",
            "metadataSha1": pin,
            "platform": platform,
            "clientSha1": &client,
            "classpath": [],
            "nativeArchives": [],
            "paths": paths
        });
        std::fs::write(
            base.join("generations")
                .join(format!("{platform}-{pin}.json")),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    };

    let pin = digest(b"long named manifest");
    write_generation(&pin, &"i".repeat(512), &"l".repeat(512));
    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Readable);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 0);

    let overlong_index_pin = digest(b"overlong index manifest");
    write_generation(&overlong_index_pin, &"i".repeat(513), &"l".repeat(512));
    let report = summary(root);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 1);

    let overlong_log_pin = digest(b"overlong log manifest");
    write_generation(&overlong_log_pin, &"i".repeat(512), &"l".repeat(513));
    let report = summary(root);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 2);

    let slash_pin = digest(b"slash named manifest");
    write_generation(&slash_pin, "group/index", "group/client.xml");
    let report = summary(root);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.generations.malformed, 3);
}

#[test]
fn game_file_store_summary_counts_past_the_old_detail_cap() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let base = root.join("game-files-v1");
    std::fs::create_dir_all(base.join("generations")).unwrap();
    std::fs::create_dir_all(base.join("active")).unwrap();
    std::fs::create_dir_all(base.join("objects")).unwrap();

    let platform = "linux-x86_64";
    let client = digest(b"capped generation client");
    for index in 0..129 {
        let pin = digest(format!("capped generation {index}").as_bytes());
        let manifest = json!({
            "format": 1,
            "version": "1.20.4",
            "metadataSha1": &pin,
            "platform": platform,
            "clientSha1": &client,
            "classpath": [],
            "nativeArchives": [],
            "paths": {"versions/1.20.4/1.20.4.jar": &client}
        });
        std::fs::write(
            base.join("generations")
                .join(format!("{platform}-{pin}.json")),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    }

    let profile = Uuid::new_v4();
    let missing = digest(b"absent generation past the old detail cap");
    let receipt = json!({
        "format": 1,
        "profileId": &profile,
        "version": "1.20.4",
        "metadataSha1": &missing,
        "platform": platform
    });
    std::fs::write(
        base.join("active").join(format!("{profile}.json")),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();

    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Readable);
    assert_eq!(report.generations.present_unverified, 129);
    assert_eq!(report.generations.scanned, 129);
    assert!(!report.generations.truncated);
    assert_eq!(report.receipts.missing_generation, 1);
    assert_eq!(report.receipts.limit_reached, 0);
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains(root.to_str().unwrap()));
    assert!(!json.contains(&profile.to_string()));
}

#[cfg(unix)]
#[test]
fn game_file_store_summary_refuses_stable_nested_links() {
    use std::os::unix::fs::symlink;

    let (fixture, _, _, platform) = report_fixture();
    let root = fixture.path();
    let outside = tempfile::tempdir().unwrap();
    let linked_pin = digest(b"linked generation");
    let linked_client = digest(b"linked client");
    let outside_manifest = outside.path().join("manifest.json");
    let manifest = json!({
        "format": 1,
        "version": "1.20.4",
        "metadataSha1": &linked_pin,
        "platform": &platform,
        "clientSha1": &linked_client,
        "classpath": [],
        "nativeArchives": [],
        "paths": {"versions/1.20.4/1.20.4.jar": &linked_client}
    });
    std::fs::write(&outside_manifest, serde_json::to_vec(&manifest).unwrap()).unwrap();
    symlink(
        &outside_manifest,
        root.join("game-files-v1/generations")
            .join(format!("{platform}-{linked_pin}.json")),
    )
    .unwrap();
    let report = summary(root);
    assert_eq!(report.generations.unavailable, 1);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.state, GameFileStoreState::Unavailable);

    let (fixture, _, _, _) = report_fixture();
    let root = fixture.path();
    let payload = digest(b"report payload");
    let shard = root.join("game-files-v1/objects").join(&payload[..2]);
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join(&payload), b"outside payload").unwrap();
    std::fs::remove_dir_all(&shard).unwrap();
    symlink(outside.path(), &shard).unwrap();
    let report = summary(root);
    assert_eq!(report.objects.unavailable, 1);
    assert_eq!(report.state, GameFileStoreState::Unavailable);

    let (fixture, _, _, _) = report_fixture();
    let root = fixture.path();
    let shard = root.join("game-files-v1/objects").join(&payload[..2]);
    std::fs::remove_file(shard.join(&payload)).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let outside_file = outside.path().join("payload");
    std::fs::write(&outside_file, b"outside payload").unwrap();
    symlink(&outside_file, shard.join(&payload)).unwrap();
    let report = summary(root);
    assert_eq!(report.objects.unavailable, 1);
    assert_eq!(report.state, GameFileStoreState::Unavailable);
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn game_file_store_summary_is_read_only_and_local() {
    fn tree(root: &Path) -> Vec<(std::path::PathBuf, Option<Vec<u8>>)> {
        fn walk(path: &Path, entries: &mut Vec<(std::path::PathBuf, Option<Vec<u8>>)>) {
            for entry in std::fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                if std::fs::symlink_metadata(&path).unwrap().is_dir() {
                    entries.push((path.clone(), None));
                    walk(&path, entries);
                } else {
                    entries.push((path.clone(), Some(std::fs::read(&path).unwrap())));
                }
            }
        }
        let mut entries = Vec::new();
        walk(root, &mut entries);
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    let f = Fixture::new();
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();

    let before = tree(root);
    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Readable);
    assert_eq!(report.generations.present_unverified, 1);
    assert_eq!(report.receipts.present_unverified, 1);
    assert_eq!(report.objects.missing, 0);
    assert_eq!(report.objects.unavailable, 0);
    assert_eq!(report.objects.deferred, 1);
    assert!(report.objects.present_unverified > 0);
    assert_eq!(tree(root), before);

    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains(root.to_str().unwrap()));
    assert!(!json.contains(&f.profile.to_string()));
}

#[test]
fn game_file_store_summary_omits_identifiers_and_digests() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let base = root.join("game-files-v1");
    std::fs::create_dir_all(base.join("generations")).unwrap();
    std::fs::create_dir_all(base.join("active")).unwrap();
    std::fs::create_dir_all(base.join("objects")).unwrap();

    let platform = "linux-x86_64";
    let pin = digest(b"envelope manifest");
    let client = digest(b"envelope client");
    let mut paths = std::collections::BTreeMap::new();
    paths.insert("versions/1.20.4/1.20.4.jar".to_owned(), client.clone());
    for index in 0..130 {
        paths.insert(
            format!("assets/secret/{index}.jar"),
            digest(format!("envelope object {index}").as_bytes()),
        );
    }
    std::fs::write(
        base.join("generations")
            .join(format!("{platform}-{pin}.json")),
        serde_json::to_vec(&json!({
            "format": 1,
            "version": "1.20.4",
            "metadataSha1": &pin,
            "platform": platform,
            "clientSha1": &client,
            "classpath": [],
            "nativeArchives": [],
            "paths": paths
        }))
        .unwrap(),
    )
    .unwrap();

    let mut profiles = Vec::new();
    for _ in 0..130 {
        let profile = Uuid::new_v4();
        profiles.push(profile);
        std::fs::write(
            base.join("active").join(format!("{profile}.json")),
            serde_json::to_vec(&json!({
                "format": 1,
                "profileId": profile,
                "version": "1.20.4",
                "metadataSha1": &pin,
                "platform": platform
            }))
            .unwrap(),
        )
        .unwrap();
    }

    let report = summary(root);
    assert_eq!(report.state, GameFileStoreState::Readable);
    assert_eq!(report.objects.referenced, 130);
    assert_eq!(report.objects.unique, 130);
    assert!(!report.objects.truncated);
    assert_eq!(report.receipts.scanned, 130);
    assert_eq!(report.receipts.present_unverified, 130);
    assert!(!report.receipts.truncated);

    let json = serde_json::to_string(&report).unwrap();
    assert!(json.len() < 64 * 1024);
    assert!(!json.contains(root.to_str().unwrap()));
    assert!(!json.contains("1.20.4"));
    assert!(!json.contains("assets/secret"));
    assert!(!json.contains(&pin));
    assert!(!json.contains(&client));
    for profile in profiles {
        assert!(!json.contains(&profile.to_string()));
    }
}

#[test]
fn game_file_store_summary_stops_when_cancelled() {
    let (fixture, ..) = report_fixture();
    assert!(game_file_store_summary(fixture.path(), || true).is_none());
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn resolves_os_rules_aliases_classifiers_and_activation_map() {
    let f = Fixture::new();
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let s = &plan.summary;
    assert_eq!(
        (
            s.library_files,
            s.asset_objects,
            s.asset_names,
            s.logging_files,
            s.unique_files
        ),
        (3, 1, 2, 1, 6)
    );
    assert_eq!(
        plan.classpath,
        ["libraries/a/base.jar", "libraries/b/alias.jar"]
    );
    assert_eq!(plan.native_archives, ["libraries/c/native.jar"]);
    assert!(!plan.paths.contains_key("libraries/osx/apple.jar"));
    assert!(!has_game_install(root, f.profile).unwrap());
    assert!(
        prepare_reviewed_game_files(root, f.profile, false, &digest(b"old plan"), |_| panic!(
            "stale pin reached a payload operation"
        ))
        .unwrap_err()
        .contains("reviewed")
    );
    let prepared = prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    assert_eq!(
        prepared.fetched_bytes + prepared.reused_bytes,
        s.total_bytes
    );
    assert_eq!(prepared.reused_bytes, plan.index.size);
    assert!(has_game_install(root, f.profile).unwrap());
    let repeat = prepare_with(
        root,
        &store,
        &plan,
        true,
        |_| true,
        |_| panic!("offline contacted source"),
    )
    .unwrap();
    assert_eq!(
        (repeat.fetched_bytes, repeat.reused_bytes),
        (0, s.total_bytes)
    );
    let clone = carbon_profiles::change(
        root,
        ProfileAction::Clone {
            id: f.profile,
            name: "Independent".into(),
        },
    )
    .unwrap()
    .last()
    .unwrap()
    .id;
    assert!(!has_game_install(root, clone).unwrap());
    let clone_result = prepare_game_files(root, clone, true, |_| true).unwrap();
    assert_eq!(
        (clone_result.fetched_bytes, clone_result.reused_bytes),
        (0, s.total_bytes)
    );
    assert!(has_game_install(root, clone).unwrap());
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn cancellation_source_failure_or_changed_version_cannot_publish_the_profile() {
    let f = Fixture::new();
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let mut phase = lock_phase("missing-metadata");
    let error = prepare_with(root, &store, &plan, true, |_| true, |_| panic!()).unwrap_err();
    assert!(
        error.contains("online"),
        "err={error}, {}",
        lock_context(phase)
    );
    phase = lock_phase("cancelled");
    let error = prepare_with(
        root,
        &store,
        &plan,
        false,
        |p| p.completed_files < 2,
        |o| f.fetch(o),
    )
    .unwrap_err();
    assert!(
        error.contains("cancelled"),
        "err={error}, {}",
        lock_context(phase)
    );
    assert!(!has_game_install(root, f.profile).unwrap());
    let selected = plan
        .objects
        .values()
        .find(|o| o.sha1 == plan.client_sha1)
        .unwrap();
    let object = store.object(selected, &plan.client_sha1).unwrap();
    // Ensure the next acquisition exercises the bad response, even if cancellation got this far.
    fs::write(&object, b"damaged").unwrap();
    phase = lock_phase("damaged-object");
    let error = prepare_with(
        root,
        &store,
        &plan,
        false,
        |_| true,
        |o| {
            if o.sha1 == plan.client_sha1 {
                Ok(Box::new(Cursor::new(vec![b'!'; o.size as usize])))
            } else {
                f.fetch(o)
            }
        },
    )
    .unwrap_err();
    assert!(
        error.contains("SHA-1"),
        "err={error}, {}",
        lock_context(phase)
    );
    assert_eq!(fs::read(&object).unwrap(), b"damaged");
    assert!(!has_game_install(root, f.profile).unwrap());
    let interrupted = object.with_file_name(format!(".{}.game-part", selected.sha1));
    fs::write(&interrupted, b"interrupted download").unwrap();
    let phase = lock_phase("reuse");
    let prepared = prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o))
        .unwrap_or_else(|error| panic!("err={error}, {}", lock_context(phase)));
    assert!(!interrupted.exists());
    assert!(prepared.reused_bytes > 0);
    let saved = fs::read(store.receipt(f.profile)).unwrap();
    fs::write(&object, vec![b'!'; selected.size as usize]).unwrap();
    lock_phase("damaged-activation");
    assert!(prepare_with(root, &store, &plan, true, |_| true, |_| panic!()).is_err());
    assert_eq!(fs::read(store.receipt(f.profile)).unwrap(), saved);
    let phase = lock_phase("repair");
    let repaired = prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o))
        .unwrap_or_else(|error| panic!("err={error}, {}", lock_context(phase)));
    assert_eq!(repaired.fetched_bytes, selected.size);
    let phase = lock_phase("changed-version");
    let err = prepare_with(
        root,
        &store,
        &plan,
        true,
        |p| {
            if p.phase == "activating" {
                let mut profile = carbon_profiles::list(root).unwrap().remove(0);
                profile.version = VanillaVersion::Snapshot24w14a;
                carbon_profiles::change(root, ProfileAction::Edit(profile)).unwrap();
            }
            true
        },
        |_| panic!(),
    )
    .unwrap_err();
    assert!(
        err.contains("changed"),
        "err={err}, {}",
        lock_context(phase)
    );
    assert!(!has_game_install(root, f.profile).unwrap());
    assert_eq!(fs::read(store.receipt(f.profile)).unwrap(), saved);
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn cancelled_game_file_preparation_publishes_nothing_and_retry_reuses_content() {
    let f = Fixture::new();
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let total = plan.summary.total_bytes;
    // Fill the object store once, then cancel a clone's public preparation. The clone has no
    // activation of its own and every object it needs is already verified in the cache.
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let clone = carbon_profiles::change(
        root,
        ProfileAction::Clone {
            id: f.profile,
            name: "Cancelled".into(),
        },
    )
    .unwrap()
    .last()
    .unwrap()
    .id;
    assert!(!has_game_install(root, clone).unwrap());
    assert!(!has_instance_view(root, clone).unwrap());

    let mut calls = 0;
    let error = prepare_game_files(root, clone, true, |_| {
        calls += 1;
        false
    })
    .unwrap_err();
    assert_eq!(calls, 1);
    assert_eq!(
        error,
        "Game file preparation was cancelled. Verified content can be reused on retry."
    );
    assert!(error.contains("cancelled"), "{error}");
    assert!(!has_game_install(root, clone).unwrap());
    assert!(!has_instance_view(root, clone).unwrap());

    let retried = prepare_game_files(root, clone, true, |_| true).unwrap();
    assert_eq!((retried.fetched_bytes, retried.reused_bytes), (0, total));
    assert!(has_game_install(root, clone).unwrap());
}

// Resolver fixtures remain independent of native installation support.
fn fixture_platform() -> Platform {
    Platform::current().unwrap_or(Platform::fixture())
}

#[cfg(target_os = "macos")]
#[test]
fn native_game_file_preparation_stays_unavailable_on_macos() {
    assert!(Platform::current().is_err());
}

#[cfg(all(target_arch = "aarch64", any(windows, target_os = "linux")))]
#[test]
fn arm64_file_plans_do_not_enable_private_game_views() {
    let fixture = Fixture::with_legacy_natives(false);
    let (_, plan) = fixture.store_plan();
    assert!(view::supports_layout(&plan).is_err());
}

fn modern_doc(id: &str, kind: &str) -> Value {
    let client = b"modern client".to_vec();
    let index = serde_json::to_vec(&json!({"objects":{}})).unwrap();
    let library = b"modern library".to_vec();
    json!({
        "id": id, "type": kind, "javaVersion": {"majorVersion": 17},
        "downloads": {"client": file(&client, "client.jar", "data")},
        "assetIndex": file(&index, "1", "index"),
        "libraries": [{"downloads": {"artifact": file(&library, "a/base.jar", "library")}}]
    })
}

fn fixture_info(id: &str, kind: &str) -> PreparedVersion {
    PreparedVersion {
        profile_id: Uuid::nil(),
        version: id.into(),
        release_type: kind.into(),
        java_major: 17,
        client_bytes: 0,
        client_sha1: String::new(),
        asset_index_bytes: 0,
        library_count: 0,
        metadata_sha1: String::new(),
        origin: crate::Origin::Cache,
    }
}

fn plan_for(doc: &Value, id: &str, kind: &str) -> Result<Plan, String> {
    Plan::version(
        &fixture_info(id, kind),
        &serde_json::to_vec(doc).unwrap(),
        Platform::fixture(),
    )
}

#[test]
fn support_reasons_are_typed_and_messages_are_stable() {
    for (reason, message) in [
        (
            UnsupportedReason::KindNotPreparable,
            "This Minecraft version type cannot be prepared. Only releases and snapshots are supported.",
        ),
        (
            UnsupportedReason::LegacyAssetLayout,
            "Unsupported legacy asset layout or asset count.",
        ),
        (
            UnsupportedReason::MissingNativeClassifier,
            "This Minecraft version declares its native libraries only as classifiers. Game file preparation is unavailable for this metadata.",
        ),
        (
            UnsupportedReason::LegacyNativeArchives,
            "This Minecraft version requires legacy native archive extraction. Private launch preparation is unavailable for this plan.",
        ),
        (
            UnsupportedReason::Platform,
            "Private vanilla game preparation supports Windows and Linux x86-64.",
        ),
    ] {
        assert_eq!(reason.message(), message);
    }
    for kind in ["release", "snapshot"] {
        assert_eq!(kind_support(kind), Ok(()));
    }
    for kind in ["old_alpha", "old_beta", "unknown", ""] {
        assert_eq!(
            kind_support(kind),
            Err(UnsupportedReason::KindNotPreparable),
            "{kind}"
        );
    }
}

#[test]
fn modern_metadata_is_supported_for_all_five_versions() {
    for version in VanillaVersion::ALL {
        let kind = if version == VanillaVersion::Snapshot24w14a {
            "snapshot"
        } else {
            "release"
        };
        let doc = modern_doc(version.id(), kind);
        let plan = plan_for(&doc, version.id(), kind).unwrap();
        assert!(plan.native_archives.is_empty(), "{kind}");
        assert!(view::supports_layout(&plan).is_ok(), "{kind}");
    }
}

#[test]
fn classifier_only_metadata_is_refused() {
    let mut doc = modern_doc("1.20.4", "release");
    let native = b"classifier".to_vec();
    let key = format!(
        "natives-{}-64",
        Platform::fixture().label().split('-').next().unwrap()
    );
    doc["libraries"] = json!([{"downloads":{"classifiers":{}}}]);
    doc["libraries"][0]["downloads"]["classifiers"][key.as_str()] =
        file(&native, "c/native.jar", "library");
    assert_eq!(
        plan_for(&doc, "1.20.4", "release").unwrap_err(),
        UnsupportedReason::MissingNativeClassifier.message()
    );
}

#[test]
fn javadoc_and_sources_classifiers_are_ignored() {
    let mut doc = modern_doc("1.20.4", "release");
    let jar = b"documentation".to_vec();
    doc["libraries"] = json!([{"downloads":{"classifiers":{}}}]);
    for key in ["javadoc", "sources"] {
        doc["libraries"][0]["downloads"]["classifiers"][key] =
            file(&jar, "a/source.jar", "library");
    }
    plan_for(&doc, "1.20.4", "release").unwrap();
}

#[test]
fn declared_but_absent_classifier_keeps_its_own_error() {
    let mut doc = modern_doc("1.20.4", "release");
    let library = b"base".to_vec();
    let os = Platform::fixture()
        .label()
        .split('-')
        .next()
        .unwrap()
        .to_owned();
    doc["libraries"] = json!([{"downloads":{"artifact":file(&library,"a/base.jar","library"),"classifiers":{}},"natives":{}}]);
    doc["libraries"][0]["natives"][os.as_str()] = json!("native");
    assert_eq!(
        plan_for(&doc, "1.20.4", "release").unwrap_err(),
        "Mojang metadata is missing a required native library classifier."
    );
}

#[test]
fn platform_rules_apply_the_last_matching_action_in_metadata_order() {
    let f = Fixture::new();
    let platform = fixture_platform();
    let label = platform.label();
    let (os, arch) = label.split_once('-').unwrap();
    let mut document = f.doc.clone();
    document["libraries"][0]["rules"] = json!([
        {"action":"allow"},
        {"action":"disallow","os":{"name":os,"arch":arch}},
        {"action":"allow","os":{"name":"osx"}},
    ]);
    document["libraries"][1]["rules"] = json!([
        {"action":"disallow"},
        {"action":"allow","os":{"name":os,"arch":arch}},
    ]);
    let plan = Plan::version(&f.info, &serde_json::to_vec(&document).unwrap(), platform).unwrap();
    assert_eq!(plan.classpath, ["libraries/b/alias.jar"]);
    assert_eq!(plan.native_archives, ["libraries/c/native.jar"]);
}

#[test]
fn malformed_source_rules_paths_aliases_and_oversize_are_refused() {
    let f = Fixture::new();
    for (pointer, value) in [
        (
            "/downloads/client/url",
            json!("https://example.org/client.jar"),
        ),
        (
            "/logging/client/file/url",
            json!("https://example.org/log.xml"),
        ),
        (
            "/libraries/0/downloads/artifact/path",
            json!("../local.jar"),
        ),
        (
            "/libraries/0/downloads/artifact/url",
            json!("https://other.example/foreign.jar"),
        ),
        (
            "/libraries/1/rules",
            json!([{"action":"allow","features":{"unimplemented":true}}]),
        ),
        ("/assetIndex/size", json!(INDEX_LIMIT + 1)),
    ] {
        let mut doc = f.doc.clone();
        *doc.pointer_mut(pointer).unwrap() = value;
        assert!(
            Plan::version(
                &f.info,
                &serde_json::to_vec(&doc).unwrap(),
                fixture_platform()
            )
            .is_err(),
            "{pointer}"
        );
    }
    let raw = serde_json::to_vec(&f.doc).unwrap();
    let mut plan = Plan::version(&f.info, &raw, fixture_platform()).unwrap();
    let mut wrong: Value = serde_json::from_slice(&f.index).unwrap();
    wrong["objects"]["alias"]["size"] = json!(500);
    assert!(plan
        .add_assets(&serde_json::to_vec(&wrong).unwrap())
        .is_err());
    let mut plan = Plan::version(&f.info, &raw, fixture_platform()).unwrap();
    let dup = format!(
        r#"{{"objects":{{"a":{{"hash":"{0}","size":1}},"a":{{"hash":"{0}","size":1}}}}}}"#,
        digest(b"a")
    );
    assert!(plan.add_assets(dup.as_bytes()).is_err());
}

// Synthetic only: exercises Plan::version/add_assets contract shapes. These fixtures
// do not validate real Mojang manifests, versions, or production downloads.
#[test]
fn synthetic_supported_version_plan_contract_and_negative_cases() {
    let platform = fixture_platform();
    let platform_label = platform.label();
    let (os, _arch) = platform_label.split_once('-').unwrap();
    for version in VanillaVersion::ALL {
        let version_id = version.id();
        let release_type = if version == VanillaVersion::Snapshot24w14a {
            "snapshot"
        } else {
            "release"
        };
        let client = format!("client-{version_id}").into_bytes();
        let library = format!("lib-{version_id}").into_bytes();
        let native = format!("native-{version_id}").into_bytes();
        let log = format!("log-{version_id}").into_bytes();
        let asset = format!("asset-{version_id}").into_bytes();
        let index = serde_json::to_vec(&json!({
            "objects": {
                "a/one": {"hash": digest(&asset), "size": asset.len()},
                "b/two": {"hash": digest(&asset), "size": asset.len()}
            }
        }))
        .unwrap();
        let doc = json!({
            "id": version_id,
            "type": release_type,
            "javaVersion": {"majorVersion": 17},
            "downloads": {"client": file(&client, "client.jar", "data")},
            "assetIndex": file(&index, "index", "index"),
            "logging": {"client": {"file": file(&log, "client.xml", "data")}},
            "libraries": [
                {"downloads": {"artifact": file(&library, "com/example/lib/1/lib-1.jar", "library")}},
                {
                    "rules": [{"action": "allow", "os": {"name": os}}],
                    "downloads": {
                        "artifact": file(&library, "com/example/base/1/base-1.jar", "library"),
                        "classifiers": {
                            "native-64": file(&native, "com/example/native/1/native-1-native.jar", "library"),
                            "native-32": file(&native, "com/example/native/1/native-1-native.jar", "library")
                        }
                    },
                    "natives": {os: "native-${arch}"}
                },
                {
                    "rules": [{"action": "allow", "os": {"name": "osx"}}],
                    "downloads": {"artifact": file(b"mac-only", "com/example/mac/1/mac-1.jar", "library")}
                }
            ]
        });
        let raw = serde_json::to_vec(&doc).unwrap();
        let info = PreparedVersion {
            profile_id: Uuid::nil(),
            version: version_id.to_owned(),
            release_type: release_type.to_owned(),
            java_major: 17,
            client_bytes: client.len() as u64,
            client_sha1: digest(&client),
            asset_index_bytes: index.len() as u64,
            library_count: 3,
            metadata_sha1: digest(&raw),
            origin: crate::Origin::Cache,
        };

        let mut plan = Plan::version(&info, &raw, platform).unwrap();
        plan.add_assets(&index).unwrap();

        let client_path = format!("versions/{version_id}/{version_id}.jar");
        let lib_path = "libraries/com/example/lib/1/lib-1.jar";
        let base_path = "libraries/com/example/base/1/base-1.jar";
        let native_path = "libraries/com/example/native/1/native-1-native.jar";
        let log_path = "assets/log_configs/client.xml";
        let index_path = "assets/indexes/index.json";
        let asset_hash = digest(&asset);
        let asset_path = format!("assets/objects/{}/{asset_hash}", &asset_hash[..2]);

        assert_eq!(plan.client_sha1, digest(&client), "{version_id}");
        assert_eq!(plan.asset_index_id, "index", "{version_id}");
        assert_eq!(plan.logging_path.as_deref(), Some(log_path), "{version_id}");
        assert_eq!(plan.classpath, [lib_path, base_path], "{version_id}");
        assert_eq!(plan.native_archives, [native_path], "{version_id}");
        assert_eq!(
            plan.paths.get(&client_path),
            Some(&digest(&client)),
            "{version_id}"
        );
        assert_eq!(
            plan.paths.get(index_path),
            Some(&digest(&index)),
            "{version_id}"
        );
        assert_eq!(
            plan.paths.get(log_path),
            Some(&digest(&log)),
            "{version_id}"
        );
        assert_eq!(
            plan.paths.get(lib_path),
            Some(&digest(&library)),
            "{version_id}"
        );
        assert_eq!(
            plan.paths.get(native_path),
            Some(&digest(&native)),
            "{version_id}"
        );
        assert_eq!(
            plan.paths.get(&asset_path),
            Some(&digest(&asset)),
            "{version_id}"
        );
        assert!(
            !plan
                .paths
                .contains_key("libraries/com/example/mac/1/mac-1.jar"),
            "{version_id}"
        );

        let s = &plan.summary;
        assert_eq!(s.version, version_id, "{version_id}");
        assert_eq!(s.library_files, 3, "{version_id}");
        assert_eq!(s.asset_objects, 1, "{version_id}");
        assert_eq!(s.asset_names, 2, "{version_id}");
        assert_eq!(s.logging_files, 1, "{version_id}");
        assert_eq!(s.unique_files, 6, "{version_id}");
        let expected_total = client.len() as u64
            + index.len() as u64
            + log.len() as u64
            + library.len() as u64
            + native.len() as u64
            + asset.len() as u64;
        assert_eq!(s.total_bytes, expected_total, "{version_id}");

        // Negative cases per artifact class (synthetic, plan-level).
        let mut bad_digest = doc.clone();
        bad_digest["downloads"]["client"]["sha1"] = json!("not-a-sha1");
        let err =
            Plan::version(&info, &serde_json::to_vec(&bad_digest).unwrap(), platform).unwrap_err();
        assert!(
            err.contains("Unsupported Mojang object origin, size or digest."),
            "{version_id} bad digest: {err}"
        );

        let mut conflicting_size_index: Value = serde_json::from_slice(&index).unwrap();
        conflicting_size_index["objects"]["a/one"]["size"] = json!(asset.len() as u64 + 1);
        let mut conflicting_size_plan = Plan::version(&info, &raw, platform).unwrap();
        let err = conflicting_size_plan
            .add_assets(&serde_json::to_vec(&conflicting_size_index).unwrap())
            .unwrap_err();
        assert!(
            err.contains("Conflicting sizes for the same Mojang object digest."),
            "{version_id} size mismatch/conflict: {err}"
        );

        let mut wrong_host = doc.clone();
        wrong_host["assetIndex"]["url"] = json!(format!(
            "https://example.invalid/v1/packages/{}/index.json",
            digest(&index)
        ));
        let err =
            Plan::version(&info, &serde_json::to_vec(&wrong_host).unwrap(), platform).unwrap_err();
        assert!(
            err.contains("Unsupported Mojang asset index or library count."),
            "{version_id} wrong host: {err}"
        );

        let mut missing_classifier = doc.clone();
        missing_classifier["libraries"][1]["downloads"]["classifiers"]
            .as_object_mut()
            .unwrap()
            .remove("native-64");
        missing_classifier["libraries"][1]["downloads"]["classifiers"]
            .as_object_mut()
            .unwrap()
            .remove("native-32");
        let err = Plan::version(
            &info,
            &serde_json::to_vec(&missing_classifier).unwrap(),
            platform,
        )
        .unwrap_err();
        assert!(
            err.contains("missing a required native library classifier"),
            "{version_id}: {err}"
        );

        let mut legacy_layout = Plan::version(&info, &raw, platform).unwrap();
        let legacy_index = json!({
            "objects": {"a/one": {"hash": digest(&asset), "size": asset.len()}},
            "virtual": true
        });
        let err = legacy_layout
            .add_assets(&serde_json::to_vec(&legacy_index).unwrap())
            .unwrap_err();
        assert!(err.contains("legacy asset layout"), "{version_id}: {err}");
    }
}

fn create(root: &Path, version: VanillaVersion) -> Uuid {
    carbon_profiles::change(
        root,
        ProfileAction::Create {
            name: "Official-source game preparation review".into(),
            version,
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

#[cfg(any(windows, target_os = "linux"))]
#[test]
#[ignore = "live Mojang version and asset-index JSON only"]
fn live_public_game_plans() {
    let temp = tempfile::tempdir().unwrap();
    for version in VanillaVersion::ALL {
        let id = create(temp.path(), version);
        let (_, plan) = resolve(temp.path(), id, false, Platform::current().unwrap()).unwrap();
        let summary = &plan.summary;
        println!("{}", serde_json::to_string(summary).unwrap());
        assert!(
            summary.library_files > 20
                && summary.asset_objects > 1000
                && summary.logging_files == 1
        );
        if std::env::consts::ARCH == "x86_64" {
            view::supports_layout(&plan).unwrap();
        }
        assert_eq!(
            game_file_plan(temp.path(), id, true).unwrap().total_bytes,
            summary.total_bytes
        );
    }
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
#[ignore = "opt-in full official Mojang download and retained review cache"]
fn live_full_official_game_files_and_offline_repeat() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let evidence = if cfg!(target_os = "windows") {
        "game-files-review-26-3"
    } else {
        "game-files-review-26-3-linux"
    };
    let root = checkout.join(".artifacts").join(evidence);
    let version = VanillaVersion::Release26_3;
    let id = carbon_profiles::list(&root)
        .unwrap()
        .into_iter()
        .find(|p| p.version == version && p.name == "Official-source game preparation review")
        .map(|p| p.id)
        .unwrap_or_else(|| create(&root, version));
    println!("Dedicated review root {} profile {}", root.display(), id);
    let plan = game_file_plan(&root, id, false).unwrap();
    println!("Plan {}", serde_json::to_string(&plan).unwrap());
    let mut milestone = 0;
    let acquired = prepare_reviewed_game_files(&root, id, false, &plan.metadata_sha1, |p| {
        if p.completed_files >= milestone + 500 {
            println!("Verified {} / {} objects", p.completed_files, p.total_files);
            milestone = p.completed_files;
        }
        true
    })
    .unwrap();
    println!("Prepared {}", serde_json::to_string(&acquired).unwrap());
    assert!(has_game_install(&root, id).unwrap());
    let offline =
        prepare_reviewed_game_files(&root, id, true, &plan.metadata_sha1, |_| true).unwrap();
    println!("Offline {}", serde_json::to_string(&offline).unwrap());
    assert_eq!(
        (offline.fetched_bytes, offline.reused_bytes),
        (0, plan.total_bytes)
    );

    let profiles = carbon_profiles::list(&root).unwrap();
    let original = profiles.iter().find(|p| p.id == id).unwrap().clone();
    let clone_name = "Independent game file reuse review";
    let mut second = match profiles.into_iter().find(|p| p.name == clone_name) {
        Some(profile) => profile,
        None => carbon_profiles::change(
            &root,
            ProfileAction::Clone {
                id,
                name: clone_name.into(),
            },
        )
        .unwrap()
        .pop()
        .unwrap(),
    };
    assert_ne!(second.id, id);
    second.memory_mib = 3072;
    carbon_profiles::change(&root, ProfileAction::Edit(second.clone())).unwrap();
    let reuse =
        prepare_reviewed_game_files(&root, second.id, true, &plan.metadata_sha1, |_| true).unwrap();
    println!(
        "Independent profile {}",
        serde_json::to_string(&reuse).unwrap()
    );
    assert_eq!(
        (reuse.fetched_bytes, reuse.reused_bytes),
        (0, plan.total_bytes)
    );
    assert!(has_game_install(&root, second.id).unwrap());
    assert!(has_game_install(&root, original.id).unwrap());
    assert!(carbon_profiles::list(&root).unwrap().contains(&original));
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn installed_view_rejects_late_activation_pin_and_profile_changes() {
    let fixture = Fixture::with_legacy_natives(false);
    let root = fixture.temp.path();
    let (store, plan) = fixture.store_plan();
    prepare_with(root, &store, &plan, false, |_| true, |o| fixture.fetch(o)).unwrap();
    drop(
        prepare_instance_view(root, fixture.profile, &plan.summary.metadata_sha1, |_| true)
            .unwrap(),
    );

    let profile = carbon_profiles::existing_profile(root, fixture.profile)
        .unwrap()
        .unwrap();
    let view = lease_installed_view(root, &profile).unwrap();
    view.verify_current_binding(&profile).unwrap();

    let receipt = store.receipt(fixture.profile);
    let raw_receipt = fs::read(&receipt).unwrap();
    let mut changed: Receipt = serde_json::from_slice(&raw_receipt).unwrap();
    changed.metadata_sha1 = digest(b"another manifest");
    fs::write(&receipt, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(view.verify_current_binding(&profile).is_err());
    fs::write(&receipt, raw_receipt).unwrap();

    let pin = root
        .join("vanilla-metadata-v1/versions")
        .join(format!("{}.json", profile.version.id()));
    let raw_pin = fs::read(&pin).unwrap();
    let mut changed: crate::Pin = serde_json::from_slice(&raw_pin).unwrap();
    changed.sha1 = digest(b"another manifest");
    changed.url = format!("https://piston-meta.mojang.com{}", changed.path());
    assert!(changed.valid_for(&changed.id, &changed.kind));
    fs::write(&pin, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(view.verify_current_binding(&profile).is_err());
    fs::write(pin, raw_pin).unwrap();
    view.verify_current_binding(&profile).unwrap();

    let mut changed = profile.clone();
    changed.memory_mib += 512;
    carbon_profiles::change(root, ProfileAction::Edit(changed.clone())).unwrap();
    assert!(view.verify_current_binding(&profile).is_err());
    view.verify_current_binding(&changed).unwrap();
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn private_view_repairs_copied_content_and_preserves_user_state() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    let open = || prepare_instance_view(root, f.profile, pin, |_| true);

    assert!(open().unwrap_err().contains("Prepare or verify"));
    assert!(!root.join("instances-v1").exists());
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    assert!(
        prepare_instance_view(root, f.profile, &digest(b"stale"), |_| panic!())
            .unwrap_err()
            .contains("changed")
    );
    let cancel = prepare_instance_view(root, f.profile, pin, |p| {
        p.phase != "copyingView" || p.completed_files < 2
    });
    assert!(cancel.unwrap_err().contains("cancelled"));
    let owner = root.join("instances-v1").join(f.profile.to_string());
    assert!(!owner.join(".content-stage").exists());
    assert!(!owner.join("content").exists());

    let view = open().unwrap();
    view.verify_for_launch().unwrap();
    let profile = carbon_profiles::existing_profile(root, f.profile)
        .unwrap()
        .unwrap();
    assert!(lease_installed_view(root, &profile).is_err());
    assert_eq!(view.summary().files, plan.paths.len() + 2);
    assert_eq!(view.summary().copied_bytes, view.summary().total_bytes);
    assert_eq!(view.summary().reused_bytes, 0);
    let paths = view.paths();
    let content = paths.content_dir().to_owned();
    let game = paths.game_dir().to_owned();
    let client = paths.client_jar().to_owned();
    assert_eq!(paths.asset_index_id(), "12");
    assert!(paths.assets_dir().join("indexes/12.json").is_file());
    assert_eq!(fs::read(paths.version_metadata()).unwrap(), plan.metadata);
    assert_eq!(
        fs::read(paths.logging_config().unwrap()).unwrap(),
        b"logging"
    );
    assert_eq!(
        paths.class_path(),
        [
            paths.libraries_dir().join("a/base.jar"),
            paths.libraries_dir().join("b/alias.jar"),
            paths.libraries_dir().join("c/native.jar"),
            client.clone(),
        ]
    );
    assert!(paths.natives_dir().read_dir().unwrap().next().is_none());
    fs::remove_dir(paths.natives_dir()).unwrap();
    assert!(view.verify_for_launch().is_err());
    assert!(!paths.natives_dir().exists());
    fs::create_dir(paths.natives_dir()).unwrap();
    assert!(open().unwrap_err().contains("in use"));
    let settings = game.join("options.txt");
    let save = game.join("saves/Private seed/level.dat");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&settings, b"renderDistance:12").unwrap();
    fs::write(&save, b"player data").unwrap();
    drop(view);

    let held = lease_installed_view(root, &profile).unwrap();
    assert_eq!(held.summary().copied_bytes, 0);
    assert_eq!(fs::read(&save).unwrap(), b"player data");
    assert!(open().unwrap_err().contains("in use"));
    drop(held);

    let reused = open().unwrap();
    assert_eq!(reused.summary().copied_bytes, 0);
    assert_eq!(reused.summary().reused_bytes, reused.summary().total_bytes);
    let obj = &plan.objects[&plan.client_sha1];
    let shared = store.object(obj, &plan.client_sha1).unwrap();
    let tampered = vec![b'!'; obj.size as usize];
    fs::write(&client, &tampered).unwrap();
    assert!(reused.verify_for_launch().is_err());
    assert_eq!(fs::read(&client).unwrap(), tampered);
    assert_eq!(fs::read(&save).unwrap(), b"player data");
    drop(reused);
    assert!(lease_installed_view(root, &profile).is_err());
    assert_eq!(fs::read(&client).unwrap(), tampered);
    assert_eq!(fs::read(&save).unwrap(), b"player data");
    assert_eq!(
        fs::read(&shared).unwrap(),
        b"test client",
        "must not hard-link shared cache"
    );
    fs::write(&shared, &tampered).unwrap();
    assert!(open().unwrap_err().contains("Prepare game files online"));
    assert_eq!(fs::read(&client).unwrap(), tampered);
    assert!(!owner.join(".content-stage").exists());

    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let repaired = open().unwrap();
    assert_eq!(
        repaired.summary().copied_bytes,
        repaired.summary().total_bytes
    );
    assert_eq!(fs::read(&client).unwrap(), b"test client");
    drop(repaired);

    // Crash between renames: the last complete tree is restored, not the partial stage.
    fs::rename(&content, owner.join(".content-previous")).unwrap();
    fs::create_dir(owner.join(".content-stage")).unwrap();
    fs::write(owner.join(".content-stage/torn"), b"partial").unwrap();
    let recovered = open().unwrap();
    assert_eq!(
        recovered.summary().reused_bytes,
        recovered.summary().total_bytes
    );
    assert!(!owner.join(".content-previous").exists());
    assert!(!owner.join(".content-stage").exists());
    assert_eq!(fs::read(&settings).unwrap(), b"renderDistance:12");
    assert_eq!(fs::read(&save).unwrap(), b"player data");
    drop(recovered);

    // A profile switched after its copy is rejected instead of publishing an old plan.
    fs::write(&client, &tampered).unwrap();
    let changed = prepare_instance_view(root, f.profile, pin, |p| {
        if p.phase == "activatingView" {
            let mut profile = carbon_profiles::list(root).unwrap().remove(0);
            profile.version = VanillaVersion::Snapshot24w14a;
            carbon_profiles::change(root, ProfileAction::Edit(profile)).unwrap();
        }
        true
    });
    assert!(changed.unwrap_err().contains("changed"));
    assert_eq!(fs::read(&client).unwrap(), tampered);
    assert_eq!(fs::read(&save).unwrap(), b"player data");
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn interrupted_copy_and_publish_restore_previous_view_and_user_state() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let first = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    let owner = root.join("instances-v1").join(f.profile.to_string());
    let content = first.paths().content_dir().to_owned();
    let game = first.paths().game_dir().to_owned();
    drop(first);

    let options = game.join("options.txt");
    let save = game.join("saves/Private seed/level.dat");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&options, b"renderDistance:12").unwrap();
    fs::write(&save, b"player data").unwrap();

    // Keep every published file complete and force the staged rebuild path.
    let stray = content.join("stray.txt");
    fs::write(&stray, b"unexpected entry").unwrap();
    let published_content = tree_snapshot(&content);
    let published_game = tree_snapshot(&game);
    let previous_intact = || {
        assert_eq!(tree_snapshot(&content), published_content);
        assert_eq!(tree_snapshot(&game), published_game);
    };
    let stage = owner.join(".content-stage");
    let previous = owner.join(".content-previous");

    // Simulated stop after the first committed stage file, not a real ENOSPC. The partial stage
    // is removed and the published generation is untouched.
    {
        let _stop = view::interrupt_at("copy");
        let error = prepare_instance_view(root, f.profile, pin, |_| true).unwrap_err();
        assert!(error.contains("free disk space"), "{error}");
    }
    previous_intact();
    assert!(!stage.exists());
    assert!(!previous.exists());
    assert!(has_instance_view(root, f.profile).unwrap());

    // Simulated stop immediately before the set-aside rename, not a failed rename. The completed
    // stage intentionally remains for the next attempt's recover step, and the published
    // generation is untouched.
    {
        let _stop = view::interrupt_at("publishSetAside");
        let error = prepare_instance_view(root, f.profile, pin, |_| true).unwrap_err();
        assert!(error.contains("set aside"), "{error}");
    }
    previous_intact();
    assert!(stage.exists());
    assert!(!previous.exists());

    // Simulated stop after the set-aside rename. recover restores the previous complete
    // generation, removes the stage, and clears the stage left by the set-aside stop.
    {
        let _stop = view::interrupt_at("publishActivate");
        let error = prepare_instance_view(root, f.profile, pin, |_| true).unwrap_err();
        assert!(error.contains("Could not publish"), "{error}");
    }
    previous_intact();
    assert!(!stage.exists());
    assert!(!previous.exists());

    // A later attempt converges on a fresh complete generation without touching user state.
    let view = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    assert_eq!(view.summary().copied_bytes, view.summary().total_bytes);
    assert!(!stray.exists());
    view.verify_for_launch().unwrap();
    drop(view);
    assert!(!stage.exists());
    assert!(!previous.exists());
    assert_eq!(tree_snapshot(&game), published_game);
    assert_eq!(fs::read(&options).unwrap(), b"renderDistance:12");
    assert_eq!(fs::read(&save).unwrap(), b"player data");

    // Both generations present: the next attempt removes the stale previous tree.
    fs::create_dir(&previous).unwrap();
    fs::write(previous.join("stale.txt"), b"stale generation").unwrap();
    let view = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    view.verify_for_launch().unwrap();
    drop(view);
    assert!(!previous.exists());
    assert!(!stage.exists());
    assert!(has_instance_view(root, f.profile).unwrap());
    assert_eq!(tree_snapshot(&game), published_game);
}

/// Re-executed child for `abrupt_view_crashes_leave_one_complete_generation_and_preserve_user_state`.
/// Runs one preparation against the parent's fixture and must terminate at the armed point.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn view_crash_helper() {
    let Ok(root) = std::env::var("CARBON_VIEW_CRASH_ROOT") else {
        return;
    };
    let profile = Uuid::parse_str(&std::env::var("CARBON_VIEW_CRASH_PROFILE").unwrap()).unwrap();
    let pin = std::env::var("CARBON_VIEW_CRASH_PIN").unwrap();
    let point = match std::env::var("CARBON_VIEW_CRASH").unwrap().as_str() {
        "stageSynced" => "stageSynced",
        "setAsideDone" => "setAsideDone",
        "activateDone" => "activateDone",
        "ownerSynced" => "ownerSynced",
        "previousRemoved" => "previousRemoved",
        other => panic!("unexpected private view crash point: {other}"),
    };
    view::exit_at(point);
    let result = prepare_instance_view(Path::new(&root), profile, &pin, |_| true).map(|_| ());
    panic!("private view returned {result:?} instead of stopping at {point}");
}

/// Abrupt stop at every publication boundary leaves one complete private generation, preserves
/// the player's `game/` bytes, and converges on retry without a second copy as the only survivor.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn abrupt_view_crashes_leave_one_complete_generation_and_preserve_user_state() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = plan.summary.metadata_sha1.clone();
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let first = prepare_instance_view(root, f.profile, &pin, |_| true).unwrap();
    let owner = root.join("instances-v1").join(f.profile.to_string());
    let content = first.paths().content_dir().to_owned();
    let game = first.paths().game_dir().to_owned();
    let fresh = tree_snapshot(&content);
    drop(first);

    let options = game.join("options.txt");
    let save = game.join("saves/Abrupt crash/level.dat");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&options, b"renderDistance:12").unwrap();
    fs::write(&save, b"player data").unwrap();
    let published_game = tree_snapshot(&game);

    let stage = owner.join(".content-stage");
    let previous = owner.join(".content-previous");
    let stray = content.join("stray.txt");
    let tree_is = |path: &Path, expected: &std::collections::BTreeMap<String, Vec<u8>>| {
        path.is_dir() && &tree_snapshot(path) == expected
    };

    for point in [
        "stageSynced",
        "setAsideDone",
        "activateDone",
        "ownerSynced",
        "previousRemoved",
    ] {
        // Publish stays current but needs a rebuild, so every point exercises a rename.
        fs::write(&stray, b"unexpected entry").unwrap();
        let stale = tree_snapshot(&content);
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "game::tests::view_crash_helper"])
            .env("CARBON_VIEW_CRASH", point)
            .env("CARBON_VIEW_CRASH_ROOT", root)
            .env("CARBON_VIEW_CRASH_PROFILE", f.profile.to_string())
            .env("CARBON_VIEW_CRASH_PIN", &pin)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(23),
            "{point} did not stop: {}",
            String::from_utf8_lossy(&result.stderr)
        );

        match point {
            "stageSynced" => {
                assert!(tree_is(&stage, &fresh), "{point}: complete stage");
                assert!(tree_is(&content, &stale), "{point}: published tree intact");
                assert!(!previous.exists(), "{point}: no set-aside tree");
            }
            "setAsideDone" => {
                assert!(!content.exists(), "{point}: content was set aside");
                assert!(tree_is(&stage, &fresh), "{point}: complete stage");
                assert!(tree_is(&previous, &stale), "{point}: previous tree intact");
            }
            "activateDone" | "ownerSynced" => {
                assert!(tree_is(&content, &fresh), "{point}: complete activation");
                assert!(
                    tree_is(&previous, &stale),
                    "{point}: previous tree retained"
                );
                assert!(!stage.exists(), "{point}: stage was activated");
            }
            _ => {
                assert!(tree_is(&content, &fresh), "{point}: complete activation");
                assert!(!previous.exists(), "{point}: previous tree removed");
                assert!(!stage.exists(), "{point}: no stage");
            }
        }
        // Exactly one complete new generation is observable, and any second tree above is the
        // stale generation, never the only copy.
        let complete = [&content, &stage, &previous]
            .into_iter()
            .filter(|path| tree_is(path.as_path(), &fresh))
            .count();
        assert_eq!(complete, 1, "{point}: complete generations");
        assert_eq!(tree_snapshot(&game), published_game, "{point}: user state");
        assert_eq!(fs::read(&options).unwrap(), b"renderDistance:12");
        assert_eq!(fs::read(&save).unwrap(), b"player data");

        // A later process converges: stage/previous are cleared, content is complete, and the
        // recovery never rewrites the player directory.
        let retried = prepare_instance_view(root, f.profile, &pin, |_| true).unwrap();
        let summary = retried.summary().clone();
        retried.verify_for_launch().unwrap();
        drop(retried);
        let reused = matches!(point, "activateDone" | "ownerSynced" | "previousRemoved");
        assert_eq!(
            summary.reused_bytes,
            if reused { summary.total_bytes } else { 0 },
            "{point}: retry reuse"
        );
        assert_eq!(
            summary.copied_bytes,
            if reused { 0 } else { summary.total_bytes },
            "{point}: retry copy"
        );
        assert!(tree_is(&content, &fresh), "{point}: retry content");
        assert!(!stage.exists(), "{point}: retry stage cleared");
        assert!(!previous.exists(), "{point}: retry previous cleared");
        assert!(has_instance_view(root, f.profile).unwrap());
        assert_eq!(
            tree_snapshot(&game),
            published_game,
            "{point}: retry user state"
        );
    }
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn private_view_refuses_legacy_native_archives() {
    let f = Fixture::new();
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    assert!(
        prepare_instance_view(root, f.profile, &plan.summary.metadata_sha1, |_| panic!())
            .unwrap_err()
            .contains("legacy native archive extraction")
    );
    assert!(!root.join("instances-v1").exists());
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn reviewed_prepare_and_verify_include_a_private_view_receipt() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    assert!(has_game_install(root, f.profile).unwrap());
    assert!(!has_instance_view(root, f.profile).unwrap());

    let mut phases = Vec::new();
    let result = prepare_reviewed_instance(root, f.profile, true, pin, |p| {
        if phases.last() != Some(&p.phase) {
            phases.push(p.phase);
        }
        true
    })
    .unwrap();
    assert_eq!(
        phases,
        [
            "verifying",
            "activating",
            "verifyingView",
            "copyingView",
            "activatingView"
        ]
    );
    assert_eq!(result.fetched_bytes, 0);
    assert_eq!(result.reused_bytes, plan.summary.total_bytes);
    let json = serde_json::to_value(&result).unwrap();
    let reply = json["instanceView"].as_object().unwrap();
    assert_eq!(reply.len(), 8);
    assert_eq!(reply["version"], "1.20.4");
    assert!(has_instance_view(root, f.profile).unwrap());
    let result = prepare_reviewed_instance(root, f.profile, true, pin, |_| true).unwrap();
    let private = result.instance_view.unwrap();
    assert_eq!(private.reused_bytes, private.total_bytes);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn private_view_refuses_links_in_managed_content() {
    use std::os::unix::fs::symlink;
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let open = || prepare_instance_view(root, f.profile, &plan.summary.metadata_sha1, |_| true);
    let prepared = open().unwrap();
    let client = prepared.paths().client_jar().to_owned();
    let sentinel = root.join("outside.txt");
    fs::write(&sentinel, b"outside content").unwrap();
    fs::remove_file(&client).unwrap();
    symlink(&sentinel, &client).unwrap();
    drop(prepared);
    assert!(open().unwrap_err().contains("link or reparse point"));
    assert_eq!(fs::read(&sentinel).unwrap(), b"outside content");
    assert!(fs::symlink_metadata(&client).unwrap().is_symlink());
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
#[ignore = "opt-in offline materialization from retained verified public 26.3 test cache"]
fn live_private_26_3_view_from_public_cache() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let evidence = if cfg!(target_os = "windows") {
        "game-files-review-26-3"
    } else {
        "game-files-review-26-3-linux"
    };
    let root = checkout.join(".artifacts").join(evidence);
    let profile_id = carbon_profiles::list(&root)
        .unwrap()
        .into_iter()
        .find(|p| p.name == "Official-source game preparation review")
        .expect("Run live_full_official_game_files_and_offline_repeat first")
        .id;
    let plan = game_file_plan(&root, profile_id, true).unwrap();
    assert_eq!(
        plan.metadata_sha1,
        "8696584e8d2da5726487597e6c5777480387ec22"
    );
    let start = std::time::Instant::now();
    let open = || prepare_instance_view(&root, profile_id, &plan.metadata_sha1, |_| true).unwrap();
    let view = open();
    let paths = view.paths();
    assert_eq!(paths.asset_index_id(), "34");
    assert_eq!(paths.class_path().last().unwrap(), paths.client_jar());
    assert_eq!(paths.class_path().len(), plan.library_files + 1);
    assert!(paths.class_path().iter().any(|path| {
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .contains(if cfg!(windows) {
                "-natives-windows.jar"
            } else {
                "-natives-linux.jar"
            })
    }));
    assert!(paths.assets_dir().join("indexes/34.json").is_file());
    assert!(paths.logging_config().unwrap().is_file());
    assert!(paths.version_metadata().is_file());
    assert_eq!(view.summary().files, plan.unique_files + 2);
    let sample = paths.game_dir().join("carbon-private-view-review-sentinel");
    if !sample.exists() {
        fs::write(&sample, b"isolated test state").unwrap();
    }
    println!(
        "First private view {} ({:?})",
        serde_json::to_string(view.summary()).unwrap(),
        start.elapsed()
    );
    drop(view);
    let start = std::time::Instant::now();
    let repeated = open();
    assert_eq!(fs::read(sample).unwrap(), b"isolated test state");
    assert_eq!(
        repeated.summary().reused_bytes,
        repeated.summary().total_bytes
    );
    println!(
        "Offline reuse {} ({:?})",
        serde_json::to_string(repeated.summary()).unwrap(),
        start.elapsed()
    );
}

/// A simulated full disk at every staged-object boundary discards the scratch object, publishes
/// no activation, leaves metadata and user-owned state unchanged, and succeeds on retry.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn simulated_disk_full_during_object_transfer_discards_stage_and_retries() {
    for point in ["transferTempWrite", "transferTempSync", "transferPersist"] {
        let f = Fixture::with_legacy_natives(false);
        let root = f.temp.path();
        let (store, plan) = f.store_plan();
        let metadata = tree_snapshot(&root.join("vanilla-metadata-v1"));
        {
            let _fault = crate::fault::fail_at(point, io::ErrorKind::StorageFull);
            let error =
                prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap_err();
            if point == "transferTempWrite" {
                assert!(error.contains("free disk space"), "{point}: {error}");
            } else {
                assert!(error.contains("storage"), "{point}: {error}");
            }
            assert!(error.contains("retry"), "{point}: {error}");
        }
        assert!(
            part_entries(root).is_empty(),
            "{point}: {:?}",
            part_entries(root)
        );
        assert!(active_entries(root).is_empty(), "{point}");
        assert!(!store
            .generation(&plan.summary.platform, &plan.summary.metadata_sha1)
            .exists());
        assert!(!has_game_install(root, f.profile).unwrap(), "{point}");
        assert_eq!(
            tree_snapshot(&root.join("vanilla-metadata-v1")),
            metadata,
            "{point}"
        );

        prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
        assert!(has_game_install(root, f.profile).unwrap(), "{point}");
        assert_eq!(active_entries(root).len(), 1, "{point}");
        assert!(part_entries(root).is_empty(), "{point}");
    }
}

/// A simulated full disk while publishing the generation or receipt keeps the previous complete
/// activation byte-for-byte and converges on retry without a torn record.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn simulated_disk_full_during_store_publication_keeps_previous_activation() {
    for point in ["storeGeneration", "storeReceipt"] {
        let f = Fixture::with_legacy_natives(false);
        let root = f.temp.path();
        let (store, plan) = f.store_plan();
        prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
        let generation = store.generation(&plan.summary.platform, &plan.summary.metadata_sha1);
        let receipt = store.receipt(f.profile);
        let generation_bytes = fs::read(&generation).unwrap();
        let receipt_bytes = fs::read(&receipt).unwrap();
        let metadata = tree_snapshot(&root.join("vanilla-metadata-v1"));
        {
            let _fault = crate::fault::fail_at(point, io::ErrorKind::StorageFull);
            let error =
                prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap_err();
            assert!(error.contains("free disk space"), "{point}: {error}");
        }
        assert_eq!(fs::read(&generation).unwrap(), generation_bytes, "{point}");
        assert_eq!(fs::read(&receipt).unwrap(), receipt_bytes, "{point}");
        assert_eq!(
            tree_snapshot(generation.parent().unwrap()).len(),
            1,
            "{point}: no temporary generation"
        );
        assert_eq!(
            tree_snapshot(receipt.parent().unwrap()).len(),
            1,
            "{point}: no temporary receipt"
        );
        assert_eq!(tree_snapshot(&root.join("vanilla-metadata-v1")), metadata);
        assert!(has_game_install(root, f.profile).unwrap(), "{point}");

        prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
        assert_eq!(fs::read(&generation).unwrap(), generation_bytes, "{point}");
        assert_eq!(fs::read(&receipt).unwrap(), receipt_bytes, "{point}");
        assert!(has_game_install(root, f.profile).unwrap(), "{point}");
    }
}

/// A simulated full disk while publishing a metadata object or its pointer leaves no pointer,
/// no scratch file, and no readable pin; a clean retry publishes both.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn simulated_disk_full_during_metadata_cache_publish_leaves_no_pointer_and_retries() {
    for point in [
        "cacheObject",
        "cachePin",
        "cacheWrite",
        "cacheSync",
        "cachePersist",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cache = cache::Cache::open(root).unwrap();
        let raw = b"verified version metadata";
        let sha = digest(raw);
        let pin = crate::Pin {
            id: "1.20.4".into(),
            kind: "release".into(),
            url: format!("https://piston-meta.mojang.com/v1/packages/{sha}/1.20.4.json"),
            sha1: sha.clone(),
        };
        {
            let _fault = crate::fault::fail_at(point, io::ErrorKind::StorageFull);
            let error = cache.publish(&pin, raw).unwrap_err();
            assert!(error.contains("retry"), "{point}: {error}");
        }
        assert!(cache.pin_any("1.20.4").unwrap().is_none(), "{point}");
        assert_eq!(
            fs::read_dir(root.join("vanilla-metadata-v1/versions"))
                .unwrap()
                .count(),
            0,
            "{point}: no pointer scratch"
        );
        let mut objects: Vec<_> = fs::read_dir(root.join("vanilla-metadata-v1/objects"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        objects.sort();
        let expected: Vec<String> = if point == "cachePin" {
            vec![sha.clone()]
        } else {
            Vec::new()
        };
        assert_eq!(objects, expected, "{point}");

        cache.publish(&pin, raw).unwrap();
        let published = cache.pin_any("1.20.4").unwrap().unwrap();
        assert_eq!(published.sha1, sha, "{point}");
        assert_eq!(
            fs::read(root.join("vanilla-metadata-v1/objects").join(&sha)).unwrap(),
            raw.to_vec(),
            "{point}"
        );
    }
}

/// A simulated full disk while creating, writing, syncing or syncing directories in the private
/// view removes only the stage and preserves the previous generation plus `game/` saves/settings.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn simulated_disk_full_during_view_build_preserves_previous_generation_and_user_state() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let first = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    let owner = root.join("instances-v1").join(f.profile.to_string());
    let content = first.paths().content_dir().to_owned();
    let game = first.paths().game_dir().to_owned();
    drop(first);

    let options = game.join("options.txt");
    let save = game.join("saves/Private seed/level.dat");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&options, b"renderDistance:12").unwrap();
    fs::write(&save, b"player data").unwrap();
    let published_game = tree_snapshot(&game);
    let stage = owner.join(".content-stage");
    let previous = owner.join(".content-previous");

    for point in ["viewCreate", "viewWrite", "viewSync", "viewDirSync"] {
        // A complete published tree with one unexpected entry forces the staged rebuild path.
        let stray = content.join("stray.txt");
        fs::write(&stray, b"unexpected entry").unwrap();
        let published_content = tree_snapshot(&content);
        {
            let _fault = crate::fault::fail_at(point, io::ErrorKind::StorageFull);
            let error = prepare_instance_view(root, f.profile, pin, |_| true).unwrap_err();
            let expected = if matches!(point, "viewCreate" | "viewWrite") {
                "free disk space"
            } else {
                "storage"
            };
            assert!(error.contains(expected), "{point}: {error}");
        }
        assert!(!stage.exists(), "{point}");
        assert!(!previous.exists(), "{point}");
        assert_eq!(tree_snapshot(&content), published_content, "{point}");
        assert_eq!(tree_snapshot(&game), published_game, "{point}");
        assert_eq!(fs::read(&options).unwrap(), b"renderDistance:12", "{point}");
        assert_eq!(fs::read(&save).unwrap(), b"player data", "{point}");
        assert!(has_instance_view(root, f.profile).unwrap(), "{point}");

        let view = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
        assert_eq!(view.summary().copied_bytes, view.summary().total_bytes);
        view.verify_for_launch().unwrap();
        drop(view);
        assert!(!stray.exists(), "{point}");
        assert_eq!(tree_snapshot(&game), published_game, "{point}");
        assert_eq!(fs::read(&save).unwrap(), b"player data", "{point}");
    }
}

/// A short, oversized or failed object response publishes no object, activation or scratch file.
/// The retry fetches exactly once more, verifies the pinned digest and completes the install.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn truncated_oversized_and_failed_downloads_leave_no_object_and_retry() {
    for case in ["short", "long", "error"] {
        let f = Fixture::with_legacy_natives(false);
        let root = f.temp.path();
        let (store, plan) = f.store_plan();
        let target = plan.client_sha1.clone();
        let object = &plan.objects[&target];
        let path = store.object(object, &plan.client_sha1).unwrap();
        let calls = AtomicUsize::new(0);
        let fetch = |o: &Object| -> Result<Box<dyn Read + Send>, String> {
            if o.sha1 != target {
                return f.fetch(o);
            }
            if calls.fetch_add(1, Ordering::SeqCst) > 0 {
                return f.fetch(o);
            }
            let exact = f.bytes[&o.sha1].clone();
            match case {
                "short" => Ok(Box::new(Cursor::new(exact[..exact.len() - 1].to_vec()))),
                "long" => {
                    let mut extra = exact;
                    extra.push(0);
                    Ok(Box::new(Cursor::new(extra)))
                }
                _ => Err(format!(
                    "Official game download returned HTTP 503 for {}. Check access and retry.",
                    o.sha1
                )),
            }
        };

        let error = prepare_with(root, &store, &plan, false, |_| true, fetch).unwrap_err();
        if case == "error" {
            assert!(error.contains("HTTP 503"), "{case}: {error}");
        } else {
            assert!(
                error.contains("failed its pinned size or SHA-1"),
                "{case}: {error}"
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "{case}");
        assert!(!path.exists(), "{case}: partial object published");
        assert!(part_entries(root).is_empty(), "{case}");
        assert!(active_entries(root).is_empty(), "{case}");
        assert!(!has_game_install(root, f.profile).unwrap(), "{case}");

        prepare_with(root, &store, &plan, false, |_| true, fetch).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "{case}");
        assert_eq!(fs::read(&path).unwrap(), f.bytes[&target], "{case}");
        assert!(has_game_install(root, f.profile).unwrap(), "{case}");
        assert!(part_entries(root).is_empty(), "{case}");
    }
}

/// A truncated repair of one missing shared object keeps the previous activation records
/// byte-for-byte, publishes no partial object and fetches exactly once more on retry.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn truncated_repair_keeps_previous_activation_and_retries_once() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let generation = store.generation(&plan.summary.platform, &plan.summary.metadata_sha1);
    let receipt = store.receipt(f.profile);
    let generation_bytes = fs::read(&generation).unwrap();
    let receipt_bytes = fs::read(&receipt).unwrap();
    let target = plan.client_sha1.clone();
    let object = &plan.objects[&target];
    let path = store.object(object, &plan.client_sha1).unwrap();
    fs::remove_file(&path).unwrap();

    let calls = AtomicUsize::new(0);
    let fetch = |o: &Object| -> Result<Box<dyn Read + Send>, String> {
        if o.sha1 == target && calls.fetch_add(1, Ordering::SeqCst) == 0 {
            let exact = f.bytes[&o.sha1].clone();
            return Ok(Box::new(Cursor::new(exact[..exact.len() - 1].to_vec())));
        }
        f.fetch(o)
    };
    let error = prepare_with(root, &store, &plan, false, |_| true, fetch).unwrap_err();
    assert!(error.contains("failed its pinned size or SHA-1"), "{error}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(!path.exists());
    assert!(part_entries(root).is_empty());
    assert_eq!(fs::read(&generation).unwrap(), generation_bytes);
    assert_eq!(fs::read(&receipt).unwrap(), receipt_bytes);
    assert!(has_game_install(root, f.profile).unwrap());

    prepare_with(root, &store, &plan, false, |_| true, fetch).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(fs::read(&path).unwrap(), f.bytes[&target]);
    assert_eq!(fs::read(&generation).unwrap(), generation_bytes);
    assert_eq!(fs::read(&receipt).unwrap(), receipt_bytes);
    assert!(part_entries(root).is_empty());
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn private_view_canaries(root: &Path, profile: Uuid) -> (PathBuf, PathBuf, PathBuf) {
    let owner = root.join("instances-v1").join(profile.to_string());
    let game = owner.join("game");
    let settings = game.join("options.txt");
    let save = game.join("saves/Private World/level.dat");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&settings, b"renderDistance:10\nfov:80").unwrap();
    fs::write(&save, b"synthetic private save").unwrap();
    fs::write(game.join("session-sentinel"), b"untouched").unwrap();
    (owner, settings, save)
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn assert_private_view_canaries(settings: &Path, save: &Path) {
    assert_eq!(fs::read(settings).unwrap(), b"renderDistance:10\nfov:80");
    assert_eq!(fs::read(save).unwrap(), b"synthetic private save");
    assert_eq!(
        fs::read(settings.parent().unwrap().join("session-sentinel")).unwrap(),
        b"untouched"
    );
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn shared_view_leases_coexist_and_block_every_replacement() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    drop(prepare_instance_view(root, f.profile, pin, |_| true).unwrap());

    let profile = carbon_profiles::existing_profile(root, f.profile)
        .unwrap()
        .unwrap();
    let (owner, settings, save) = private_view_canaries(root, f.profile);
    let content = owner.join("content");
    let client = content.join("versions/1.20.4/1.20.4.jar");
    let client_bytes = fs::read(&client).unwrap();
    assert!(content.join(".carbon-view.json").is_file());
    assert!(owner.join("view.lock").is_file());

    // Two readers may share the private tree; both see the same binding.
    let first = lease_installed_view(root, &profile).unwrap();
    let second = lease_installed_view(root, &profile).unwrap();
    first.verify_for_launch().unwrap();
    second.verify_for_launch().unwrap();
    assert_eq!(
        serde_json::to_value(first.summary()).unwrap(),
        serde_json::to_value(second.summary()).unwrap()
    );

    // No writer may replace the tree while either shared lease is alive.
    let err = prepare_instance_view(root, f.profile, pin, |_| true).unwrap_err();
    assert!(err.contains("in use"), "{err}");
    let probe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(owner.join("view.lock"))
        .unwrap();
    assert!(
        probe.try_lock().is_err(),
        "exclusive lease must be refused while shared readers exist"
    );
    drop(probe);

    // Dropping one reader keeps the other's protection in force.
    drop(second);
    first.verify_for_launch().unwrap();
    assert!(prepare_instance_view(root, f.profile, pin, |_| true)
        .unwrap_err()
        .contains("in use"));
    drop(first);

    let replaced = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    assert_eq!(
        replaced.summary().reused_bytes,
        replaced.summary().total_bytes
    );
    assert_eq!(fs::read(&client).unwrap(), client_bytes);
    assert_private_view_canaries(&settings, &save);
}

/// Release an advisory lock for the whole open file description.
///
/// An flock belongs to the description, not this handle: a child forked by a concurrent test
/// keeps the description alive until it execs. Unlock first, as `PreparationGuard` does, so the
/// release does not wait for that inherited descriptor to close.
#[cfg(target_os = "linux")]
fn release_lock(file: std::fs::File) {
    file.unlock().unwrap();
    drop(file);
}

/// Release a prepared view's lease for the whole open file description.
///
/// The view owns its lease, so unlock through it before the handle closes. A child forked by a
/// concurrent test keeps the description alive until it execs; unlocking first, as
/// `PreparationGuard` does, releases the lease without waiting for that inherited descriptor.
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
fn release_view(view: PreparedInstanceView) {
    view.lease().unlock().unwrap();
    drop(view);
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn exclusive_view_lock_refusal_leaves_player_files_and_tree_untouched() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let setup = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    // Release the setup lease explicitly: a child forked by a concurrent test can keep the
    // open file description alive after this handle closes, and the probe below must observe
    // a released lock. Unlock acts on the description, so it does not wait for that child.
    #[cfg(target_os = "linux")]
    release_view(setup);
    #[cfg(not(target_os = "linux"))]
    drop(setup);

    let profile = carbon_profiles::existing_profile(root, f.profile)
        .unwrap()
        .unwrap();
    let (owner, settings, save) = private_view_canaries(root, f.profile);
    let client = owner.join("content/versions/1.20.4/1.20.4.jar");
    let before = fs::read(&client).unwrap();

    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(owner.join("view.lock"))
        .unwrap();
    held.try_lock().unwrap();

    assert!(lease_installed_view(root, &profile)
        .unwrap_err()
        .contains("in use"));
    assert!(prepare_instance_view(root, f.profile, pin, |_| true)
        .unwrap_err()
        .contains("in use"));
    assert!(!owner.join(".content-stage").exists());
    assert!(!owner.join(".content-previous").exists());
    assert_eq!(fs::read(&client).unwrap(), before);
    assert_private_view_canaries(&settings, &save);

    #[cfg(target_os = "linux")]
    release_lock(held);
    #[cfg(not(target_os = "linux"))]
    drop(held);
    let phase = lock_phase("private-view-shared-after-drop");
    let view = lease_installed_view(root, &profile)
        .unwrap_or_else(|error| panic!("err={error}, {}", lock_context(phase)));
    view.verify_for_launch().unwrap();
    assert_eq!(fs::read(&client).unwrap(), before);
    assert_private_view_canaries(&settings, &save);
}

/// A duplicated descriptor keeps an flock alive after the original handle closes, the way a
/// forked child does before exec. Releasing the lock must not depend on that descriptor closing.
#[cfg(target_os = "linux")]
#[test]
fn release_lock_releases_a_shared_description() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("view.lock");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .unwrap();
    held.try_lock().unwrap();
    let inherited = held.try_clone().unwrap();

    let probe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    assert!(probe.try_lock_shared().is_err());
    release_lock(held);
    probe.try_lock_shared().unwrap();
    drop(inherited);
}

/// A duplicated descriptor keeps the view lease alive after the view is released, the way a
/// forked child does before exec. Releasing the view must not depend on that descriptor closing.
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[test]
fn releasing_a_view_releases_a_shared_description() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let view = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    let owner = root.join("instances-v1").join(f.profile.to_string());
    let inherited = view.lease().try_clone().unwrap();

    let probe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(owner.join("view.lock"))
        .unwrap();
    assert!(probe.try_lock().is_err());
    release_view(view);
    probe.try_lock().unwrap();
    drop(inherited);
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn shared_cache_preparation_lock_refuses_private_activation_before_writing() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();

    let held = store.lock().unwrap();
    let err =
        prepare_instance_view(root, f.profile, &plan.summary.metadata_sha1, |_| true).unwrap_err();
    assert!(
        err.contains("Another game file operation is running"),
        "{err}"
    );
    assert!(!root.join("instances-v1").exists());
    drop(held);

    let view =
        prepare_instance_view(root, f.profile, &plan.summary.metadata_sha1, |_| true).unwrap();
    assert_eq!(view.summary().copied_bytes, view.summary().total_bytes);
}

#[cfg(target_os = "linux")]
#[test]
fn preparation_guard_releases_lock_even_if_the_open_description_is_still_referenced() {
    let f = Fixture::with_legacy_natives(false);
    let (store, _) = f.store_plan();
    let guard = store.lock().unwrap();
    // A forked child can retain a reference to this same open description until exec.
    let inherited = guard.0.try_clone().unwrap();
    assert!(store
        .lock()
        .err()
        .is_some_and(|error| error.contains("Another game file operation is running")));
    drop(guard);

    let reacquired = store.lock().unwrap();
    drop(inherited);
    drop(reacquired);
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn launch_admission_rechecks_selection_and_activation_before_any_runtime_use() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    let view = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    let profile = carbon_profiles::existing_profile(root, f.profile)
        .unwrap()
        .unwrap();
    let review = || {
        launch::preview_launch_inputs(&profile, &view, launch::LaunchMode::OfflineSinglePlayer)
            .err()
    };

    // The synthetic fixture reuses 1.20.4, which is now corpus-listed, but its manifest bytes are
    // synthetic, so admission stops at the hash review instead of consuming a runtime lease.
    assert_eq!(review(), Some(launch::PlanError::UnreviewedManifest));

    let mut other_version = profile.clone();
    other_version.version = VanillaVersion::Snapshot24w14a;
    assert_eq!(
        launch::preview_launch_inputs(
            &other_version,
            &view,
            launch::LaunchMode::OfflineSinglePlayer
        )
        .err(),
        Some(launch::PlanError::InvalidProfile)
    );
    let mut imported = profile.clone();
    imported.imported_pack = Some(carbon_profiles::ImportedPack {
        name: "imported".into(),
        loader: None,
        pending_files: 0,
    });
    assert_eq!(
        launch::preview_launch_inputs(&imported, &view, launch::LaunchMode::OnlineMultiplayer)
            .err(),
        Some(launch::PlanError::InvalidProfile)
    );
    let mut unnormalized = profile.clone();
    unnormalized.name = "bad\nname".into();
    assert_eq!(
        launch::preview_launch_inputs(
            &unnormalized,
            &view,
            launch::LaunchMode::OfflineSinglePlayer
        )
        .err(),
        Some(launch::PlanError::InvalidProfile)
    );

    // Selection admission fails closed before any activation or runtime observation, even when
    // the activation record is damaged at the same moment.
    let receipt = root
        .join("game-files-v1/active")
        .join(format!("{}.json", f.profile));
    let raw_receipt = fs::read(&receipt).unwrap();
    let mut changed: Receipt = serde_json::from_slice(&raw_receipt).unwrap();
    changed.metadata_sha1 = digest(b"another manifest");
    fs::write(&receipt, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert_eq!(review(), Some(launch::PlanError::UnreviewedManifest));
    // The same damaged activation is still independently denied at the binding recheck.
    assert!(view.verify_current_binding(&profile).is_err());
    fs::write(&receipt, raw_receipt).unwrap();
    view.verify_current_binding(&profile).unwrap();
    assert_eq!(review(), Some(launch::PlanError::UnreviewedManifest));

    let mut edited = profile.clone();
    edited.memory_mib += 512;
    carbon_profiles::change(root, ProfileAction::Edit(edited)).unwrap();
    assert!(view.verify_current_binding(&profile).is_err());
    carbon_profiles::change(root, ProfileAction::Edit(profile.clone())).unwrap();
    view.verify_current_binding(&profile).unwrap();
    assert_eq!(review(), Some(launch::PlanError::UnreviewedManifest));
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn failed_or_cancelled_repair_never_reaches_player_saves_and_settings() {
    let f = Fixture::with_legacy_natives(false);
    let root = f.temp.path();
    let (store, plan) = f.store_plan();
    let pin = &plan.summary.metadata_sha1;
    prepare_with(root, &store, &plan, false, |_| true, |o| f.fetch(o)).unwrap();
    drop(prepare_instance_view(root, f.profile, pin, |_| true).unwrap());

    let (owner, settings, save) = private_view_canaries(root, f.profile);
    let content = owner.join("content");
    let game = owner.join("game");
    assert_eq!(game.parent(), Some(owner.as_path()));
    assert!(!content.join("game").exists());
    let client = content.join("versions/1.20.4/1.20.4.jar");
    let tampered = vec![b'!'; fs::read(&client).unwrap().len()];
    fs::write(&client, &tampered).unwrap();

    let selected = &plan.objects[&plan.client_sha1];
    let shared = store.object(selected, &plan.client_sha1).unwrap();
    let healthy = fs::read(&shared).unwrap();
    fs::write(&shared, &tampered).unwrap();

    // Damaged private bytes plus a damaged cache object must not publish or delete either tree.
    let err = prepare_instance_view(root, f.profile, pin, |_| true).unwrap_err();
    assert!(err.contains("Prepare game files online"), "{err}");
    assert_eq!(fs::read(&client).unwrap(), tampered);
    assert_eq!(fs::read(&shared).unwrap(), tampered);
    assert!(!owner.join(".content-stage").exists());
    assert!(!owner.join(".content-previous").exists());
    assert_private_view_canaries(&settings, &save);

    fs::write(&shared, &healthy).unwrap();

    // Cancellation during the copy leaves the old private tree and player state in place.
    let err = prepare_instance_view(root, f.profile, pin, |p| {
        p.phase != "copyingView" || p.completed_files < 2
    })
    .unwrap_err();
    assert!(err.contains("cancelled"), "{err}");
    assert_eq!(fs::read(&client).unwrap(), tampered);
    assert!(!owner.join(".content-stage").exists());
    assert!(!owner.join(".content-previous").exists());
    assert_private_view_canaries(&settings, &save);

    let repaired = prepare_instance_view(root, f.profile, pin, |_| true).unwrap();
    assert_eq!(
        repaired.summary().copied_bytes,
        repaired.summary().total_bytes
    );
    assert_eq!(fs::read(&client).unwrap(), b"test client");
    assert_private_view_canaries(&settings, &save);
}
