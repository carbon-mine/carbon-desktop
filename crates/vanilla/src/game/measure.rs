//! Synthetic measurement of the real vanilla storage tree.
//!
//! The harness drives the production `prepare_with` fetch seam and `view::materialize` over
//! disposable roots filled with synthetic objects. Only deterministic counters are asserted.
//! Elapsed time is reported as an observation and is never a threshold.
//!
//! Scope: the copy-and-verify fallback only. No hardlink, reflink or dedup reuse is measured,
//! claimed or assumed anywhere in this module. Keeping the harness in its own file keeps the
//! workload disjoint from the fault-injection tests in `game::tests`.
//!
//! Every test prints one `CARBON_VANILLA_MEASURE=<json>` line so a run can be archived without
//! the pretty debug block. The JSON is `camelCase`: `objectCount` and `totalBytes` from the plan,
//! then `phases` with `phase`, `elapsedMs`, `fetchedBytes`, `reusedBytes`, `copiedBytes`,
//! `totalBytes`, `objectCount`, `allocatedObjectBytes` and `allocatedViewBytes`. The two
//! `allocated*` fields are `null` when the filesystem cannot report physical allocation; absence
//! is never reported as zero.
//!
//! `CARBON_VANILLA_MEASURE_KIB` scales every synthetic object (default 8 KiB, clamped to
//! 1..=4096) so an evidence run can reach a declared total without changing the default suite.

use super::{
    cache, prepare_with, resolve, view, GameFilesPrepared, InstanceViewSummary, Object, Plan,
    Platform, Store,
};
use carbon_profiles::{ProfileAction, VanillaVersion};
use serde::{Serialize, Serializer};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

const KIB: usize = 1024;
/// Default object scale in KiB: one unit is 8 KiB, so the default client jar is 64 KiB.
const MEASURE_KIB_DEFAULT: usize = 8;
/// Upper bound for the object scale; 4096 KiB per unit puts the client jar at 32 MiB.
const MEASURE_KIB_MAX: usize = 4096;

/// Opt-in object scale. Unset or unparseable values select the default; values outside the
/// documented range are clamped rather than rejected so a typo still measures something.
fn measure_kib() -> usize {
    env::var("CARBON_VANILLA_MEASURE_KIB")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(MEASURE_KIB_DEFAULT)
        .clamp(1, MEASURE_KIB_MAX)
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha1::digest(bytes))
}

/// Deterministic bytes with a tag, so every run serves identical sizes and SHA-1 digests.
fn payload(tag: u8, size: usize) -> Vec<u8> {
    (0..size)
        .map(|offset| tag.wrapping_add((offset as u8).wrapping_mul(37)))
        .collect()
}

fn file(bytes: &[u8], name: &str, kind: &str) -> Value {
    let hash = digest(bytes);
    let url = match kind {
        "library" => format!("https://libraries.minecraft.net/{name}"),
        "index" => format!("https://piston-meta.mojang.com/v1/packages/{hash}/{name}.json"),
        _ => format!("https://piston-data.mojang.com/v1/objects/{hash}/{name}"),
    };
    json!({"id": name, "path": name, "size": bytes.len(), "sha1": hash, "url": url})
}

fn asset_index(assets: &[(&str, &[u8])]) -> Vec<u8> {
    let objects: BTreeMap<&str, Value> = assets
        .iter()
        .map(|(name, bytes)| (*name, json!({"hash": digest(bytes), "size": bytes.len()})))
        .collect();
    serde_json::to_vec(&json!({"objects": objects})).unwrap()
}

fn version_doc(
    id: &str,
    kind: &str,
    client: &[u8],
    library: &[u8],
    logging: &[u8],
    index: &[u8],
    index_id: &str,
) -> Value {
    json!({
        "id": id,
        "type": kind,
        "javaVersion": {"majorVersion": 17},
        "downloads": {"client": file(client, "client.jar", "data")},
        "assetIndex": file(index, index_id, "index"),
        "logging": {"client": {"file": file(logging, "logging.xml", "data")}},
        "libraries": [{"downloads": {"artifact": file(library, "a/base.jar", "library")}}],
    })
}

fn create_profile(root: &Path, version: VanillaVersion, name: &str) -> Uuid {
    carbon_profiles::change(
        root,
        ProfileAction::Create {
            name: name.into(),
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

/// Serve both synthetic version documents through the offline-capable metadata seam.
fn publish_metadata(root: &Path, versions: &[(Uuid, &str, &str, &Value)]) {
    let entries: Vec<Value> = versions
        .iter()
        .map(|(_, id, kind, doc)| {
            let sha1 = digest(&serde_json::to_vec(doc).unwrap());
            json!({
                "id": id,
                "type": kind,
                "sha1": sha1,
                "url": format!("https://piston-meta.mojang.com/v1/packages/{sha1}/{id}.json"),
            })
        })
        .collect();
    let listing = serde_json::to_vec(&json!({"versions": entries})).unwrap();
    for (profile, _, _, doc) in versions {
        let raw = serde_json::to_vec(doc).unwrap();
        crate::prepare_with(root, *profile, false, |_, path, _| {
            Ok(if path == crate::LIST_PATH {
                listing.clone()
            } else {
                raw.clone()
            })
        })
        .unwrap();
    }
}

/// Two profiles whose plans share part of their object set, so the overlap phase can reuse a
/// digest subset instead of every object or none.
struct Synthetic {
    temp: tempfile::TempDir,
    profile_a: Uuid,
    profile_b: Uuid,
    doc_a: Value,
    doc_b: Value,
    index_a: Vec<u8>,
    index_b: Vec<u8>,
    bytes: BTreeMap<String, Vec<u8>>,
}

impl Synthetic {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let profile_a = create_profile(root, VanillaVersion::Release1_20_4, "Measurement cold");
        let profile_b = create_profile(root, VanillaVersion::Release1_21_1, "Measurement overlap");

        let unit = measure_kib() * KIB;
        let client_a = payload(0x11, 8 * unit);
        let client_b = payload(0x12, 8 * unit);
        let library = payload(0x21, 4 * unit);
        let logging = payload(0x22, unit);
        let shared = payload(0x31, 4 * unit);
        let asset_a = payload(0x32, 2 * unit);
        let asset_b = payload(0x33, 2 * unit);
        let index_a = asset_index(&[("shared", &shared), ("a-only", &asset_a)]);
        let index_b = asset_index(&[("shared", &shared), ("b-only", &asset_b)]);
        let doc_a = version_doc(
            "1.20.4", "release", &client_a, &library, &logging, &index_a, "12",
        );
        let doc_b = version_doc(
            "1.21.1", "release", &client_b, &library, &logging, &index_b, "13",
        );
        publish_metadata(
            root,
            &[
                (profile_a, "1.20.4", "release", &doc_a),
                (profile_b, "1.21.1", "release", &doc_b),
            ],
        );

        let bytes = [
            client_a,
            client_b,
            library,
            logging,
            shared,
            asset_a,
            asset_b,
            index_a.clone(),
            index_b.clone(),
        ]
        .into_iter()
        .map(|bytes| (digest(&bytes), bytes))
        .collect();
        Self {
            temp,
            profile_a,
            profile_b,
            doc_a,
            doc_b,
            index_a,
            index_b,
            bytes,
        }
    }

    /// In-memory supplier for the existing `prepare_with` seam: no client, no listener, no network.
    fn fetch(&self, object: &Object) -> Result<Box<dyn Read + Send>, String> {
        Ok(Box::new(Cursor::new(self.bytes[&object.sha1].clone())))
    }

    fn plan_a(&self) -> (Store, Plan) {
        self.plan(self.profile_a, &self.doc_a, &self.index_a)
    }

    fn plan_b(&self) -> (Store, Plan) {
        self.plan(self.profile_b, &self.doc_b, &self.index_b)
    }

    fn plan(&self, profile: Uuid, doc: &Value, index: &[u8]) -> (Store, Plan) {
        let root = self.temp.path();
        let platform = Platform::current().unwrap();
        let cache = cache::Cache::open(root).unwrap();
        let store = Store::open(root, cache.client_dir().unwrap()).unwrap();
        drop(cache);
        let info = crate::prepare(root, profile, true).unwrap();
        let plan = Plan::version(&info, &serde_json::to_vec(doc).unwrap(), platform).unwrap();
        cache::publish(
            &store.object(&plan.index, &plan.client_sha1).unwrap(),
            index,
        )
        .unwrap();
        resolve(root, profile, true, platform).unwrap()
    }

    fn content(&self, profile: Uuid) -> PathBuf {
        self.temp
            .path()
            .join("instances-v1")
            .join(profile.to_string())
            .join("content")
    }
}

/// Physical allocation of a file tree, refusing links by construction (`symlink_metadata`).
fn tree_allocation(root: &Path) -> Option<u64> {
    let mut total = 0;
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        for entry in entries {
            let path = entry.ok()?.path();
            let meta = fs::symlink_metadata(&path).ok()?;
            if meta.is_dir() {
                pending.push(path);
            } else if meta.is_file() {
                total += carbon_store::allocation(&path, &meta)?;
            }
        }
    }
    Some(total)
}

/// The two directories that hold prepared cache objects. The client jar lives beside the
/// metadata cache, not under `game-files-v1/objects`.
fn cache_roots(store: &Store) -> [PathBuf; 2] {
    [store.dir.join("objects"), store.clients.clone()]
}

fn cache_allocation(store: &Store, plans: &[&Plan]) -> Option<u64> {
    let mut seen = BTreeSet::new();
    let mut total = 0;
    for plan in plans {
        for object in plan.objects.values() {
            let path = store.object(object, &plan.client_sha1).ok()?;
            if seen.insert(path.clone()) {
                let meta = fs::symlink_metadata(&path).ok()?;
                total += carbon_store::allocation(&path, &meta)?;
            }
        }
    }
    Some(total)
}

/// Serialize a `Duration` as whole milliseconds.
fn duration_millis<S>(elapsed: &Duration, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_u64(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Counts {
    fetched_bytes: u64,
    reused_bytes: u64,
    copied_bytes: u64,
    total_bytes: u64,
    object_count: u32,
}

impl From<&GameFilesPrepared> for Counts {
    fn from(prepared: &GameFilesPrepared) -> Self {
        Self {
            fetched_bytes: prepared.fetched_bytes,
            reused_bytes: prepared.reused_bytes,
            total_bytes: prepared.total_bytes,
            object_count: u32::try_from(prepared.unique_files).unwrap_or(u32::MAX),
            copied_bytes: 0,
        }
    }
}

impl From<&InstanceViewSummary> for Counts {
    fn from(summary: &InstanceViewSummary) -> Self {
        Self {
            fetched_bytes: 0,
            reused_bytes: summary.reused_bytes,
            copied_bytes: summary.copied_bytes,
            total_bytes: summary.total_bytes,
            object_count: u32::try_from(summary.files).unwrap_or(u32::MAX),
        }
    }
}

/// One measured phase. Counter names follow the production reports: `fetched_bytes` and
/// `reused_bytes` from `GameFilesPrepared`, `copied_bytes` and `reused_bytes` from
/// `InstanceViewSummary`, and `object_count` / `allocated_object_bytes` from `Metrics`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PhaseMeasurement {
    phase: &'static str,
    #[serde(rename = "elapsedMs", serialize_with = "duration_millis")]
    elapsed: Duration,
    #[serde(flatten)]
    counts: Counts,
    allocated_object_bytes: Option<u64>,
    allocated_view_bytes: Option<u64>,
}

impl PhaseMeasurement {
    fn measure(
        phase: &'static str,
        elapsed: Duration,
        counts: Counts,
        allocated_object_bytes: Option<u64>,
        allocated_view_bytes: Option<u64>,
    ) -> Self {
        Self {
            phase,
            elapsed,
            counts,
            allocated_object_bytes,
            allocated_view_bytes,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReuseReport {
    object_count: u32,
    total_bytes: u64,
    phases: Vec<PhaseMeasurement>,
}

impl ReuseReport {
    fn new(plan: &Plan) -> Self {
        Self {
            object_count: u32::try_from(plan.objects.len()).unwrap_or(u32::MAX),
            total_bytes: plan.summary.total_bytes,
            phases: Vec::new(),
        }
    }

    fn record(&mut self, phase: PhaseMeasurement) {
        self.phases.push(phase);
    }

    fn last(&self) -> &PhaseMeasurement {
        self.phases.last().expect("a recorded measurement phase")
    }
}

/// Print the machine-readable record for one test. A single `CARBON_VANILLA_MEASURE=` line keeps
/// the archive grep-friendly while the debug block above stays readable.
fn emit(report: &ReuseReport) {
    println!(
        "CARBON_VANILLA_MEASURE={}",
        serde_json::to_string(report).expect("a serializable reuse report")
    );
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn vanilla_reuse_benchmark_reports_cold_repeat_and_overlap() {
    let bench = Synthetic::new();
    let root = bench.temp.path();
    let (store, plan_a) = bench.plan_a();
    let cache_roots = cache_roots(&store);
    let mut report = ReuseReport::new(&plan_a);
    let total_a = plan_a.summary.total_bytes;
    let index_bytes = plan_a.index.size;

    let started = Instant::now();
    let cold = prepare_with(root, &store, &plan_a, false, |_| true, |o| bench.fetch(o)).unwrap();
    report.record(PhaseMeasurement::measure(
        "cold",
        started.elapsed(),
        (&cold).into(),
        cache_allocation(&store, &[&plan_a]),
        None,
    ));

    // Plan resolution verifies and caches the reviewed asset index before any object transfer,
    // so a cold root reuses exactly that one object and fetches every other object.
    assert!(cold.fetched_bytes > 0);
    assert_eq!(cold.reused_bytes, index_bytes);
    assert_eq!(cold.fetched_bytes, total_a - index_bytes);
    assert_eq!(cold.fetched_bytes + cold.reused_bytes, total_a);

    let cold_phase = report.last();
    assert_eq!(cold_phase.phase, "cold");
    assert_eq!(cold_phase.counts.fetched_bytes, total_a - index_bytes);
    assert_eq!(cold_phase.counts.reused_bytes, index_bytes);
    assert_eq!(cold_phase.counts.total_bytes, total_a);
    assert_eq!(cold_phase.counts.copied_bytes, 0);
    assert_eq!(
        cold_phase.counts.object_count,
        u32::try_from(cold.unique_files).unwrap()
    );
    assert_eq!(cold_phase.allocated_view_bytes, None);
    println!("cold phase completed in {:?}", cold_phase.elapsed);

    let started = Instant::now();
    let repeat = prepare_with(
        root,
        &store,
        &plan_a,
        true,
        |_| true,
        |_| panic!("an exact repeat must not contact the object source"),
    )
    .unwrap();
    report.record(PhaseMeasurement::measure(
        "repeat",
        started.elapsed(),
        (&repeat).into(),
        cache_allocation(&store, &[&plan_a]),
        None,
    ));
    assert_eq!((repeat.fetched_bytes, repeat.reused_bytes), (0, total_a));

    let (store_b, plan_b) = bench.plan_b();
    let shared: u64 = plan_b
        .objects
        .iter()
        .filter(|(object, _)| plan_a.objects.contains_key(*object))
        .map(|(_, object)| object.size)
        .sum();
    assert!(shared > 0, "the overlap fixture must share a digest subset");
    assert!(shared < plan_b.summary.total_bytes);

    let started = Instant::now();
    let overlap =
        prepare_with(root, &store_b, &plan_b, false, |_| true, |o| bench.fetch(o)).unwrap();
    report.record(PhaseMeasurement::measure(
        "overlap",
        started.elapsed(),
        (&overlap).into(),
        cache_allocation(&store, &[&plan_a, &plan_b]),
        None,
    ));

    // The second profile reuses the shared digest subset from the first profile's cache and
    // fetches only its own objects. Its reviewed asset index is resolved and cached before the
    // transfer, so it is reused too. Nothing is hard-linked, so both plans report real reuse.
    let expected_reuse = shared + plan_b.index.size;
    assert!(expected_reuse < plan_b.summary.total_bytes);
    assert_eq!(overlap.reused_bytes, expected_reuse);
    assert_eq!(
        overlap.fetched_bytes,
        plan_b.summary.total_bytes - expected_reuse
    );

    assert_eq!(
        report.object_count,
        u32::try_from(plan_a.objects.len()).unwrap()
    );
    assert_eq!(report.total_bytes, total_a);

    // Allocation is monotonic and agrees with a direct walk of both cache roots.
    let (cold_alloc, repeat_alloc) = (
        report.phases[0].allocated_object_bytes,
        report.phases[1].allocated_object_bytes,
    );
    if let (Some(cold_alloc), Some(repeat_alloc)) = (cold_alloc, repeat_alloc) {
        assert_eq!(
            cold_alloc, repeat_alloc,
            "an exact repeat reallocates nothing"
        );
    }
    if let (Some(repeat_alloc), Some(overlap_alloc)) =
        (repeat_alloc, report.phases[2].allocated_object_bytes)
    {
        assert!(
            overlap_alloc >= repeat_alloc,
            "overlap may only add allocated bytes: {repeat_alloc} -> {overlap_alloc}"
        );
    }
    if let (Some(reported), Some(walked)) = (
        report.last().allocated_object_bytes,
        cache_roots
            .iter()
            .map(|dir| tree_allocation(dir))
            .collect::<Option<Vec<u64>>>()
            .map(|bytes| bytes.iter().copied().sum::<u64>()),
    ) {
        assert_eq!(
            reported, walked,
            "reported allocation must equal the sum of per-object allocated bytes"
        );
    }

    println!("{report:#?}");
    emit(&report);
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn private_copy_fallback_copies_then_reuses_all_bytes() {
    let bench = Synthetic::new();
    let root = bench.temp.path();
    let (store, plan) = bench.plan_a();
    let profile = bench.profile_a;
    let pin = plan.summary.metadata_sha1.clone();
    prepare_with(root, &store, &plan, false, |_| true, |o| bench.fetch(o)).unwrap();

    let cache_roots = cache_roots(&store);
    let content = bench.content(profile);
    let cached_before = cache_roots
        .iter()
        .map(|dir| tree_allocation(dir))
        .collect::<Option<Vec<u64>>>();
    assert_eq!(tree_allocation(&content), Some(0));

    let mut report = ReuseReport::new(&plan);
    let started = Instant::now();
    let first = view::materialize(root, &store, &plan, &pin, |_| true).unwrap();
    report.record(PhaseMeasurement::measure(
        "copy",
        started.elapsed(),
        first.summary().into(),
        cache_allocation(&store, &[&plan]),
        tree_allocation(&content),
    ));
    assert_eq!(first.summary().files, plan.paths.len() + 2);
    assert_eq!(first.summary().copied_bytes, first.summary().total_bytes);
    assert_eq!(first.summary().reused_bytes, 0);
    let copied = first.summary().total_bytes;
    let copy_allocation = tree_allocation(&content).unwrap();
    assert!(
        copy_allocation >= copied,
        "physical allocation {copy_allocation} must cover the copied {copied} logical bytes"
    );
    let copy_phase = report.last();
    assert_eq!(copy_phase.phase, "copy");
    assert_eq!(copy_phase.counts.copied_bytes, copied);
    assert_eq!(copy_phase.allocated_view_bytes, Some(copy_allocation));
    println!("copy phase completed in {:?}", copy_phase.elapsed);
    drop(first);

    let started = Instant::now();
    let second = view::materialize(root, &store, &plan, &pin, |_| true).unwrap();
    report.record(PhaseMeasurement::measure(
        "reuse",
        started.elapsed(),
        second.summary().into(),
        cache_allocation(&store, &[&plan]),
        tree_allocation(&content),
    ));
    assert_eq!(second.summary().copied_bytes, 0);
    assert_eq!(second.summary().reused_bytes, copied);
    assert_eq!(second.summary().total_bytes, copied);
    let reuse_phase = report.last();
    assert_eq!(reuse_phase.phase, "reuse");
    assert_eq!(reuse_phase.counts.copied_bytes, 0);
    assert_eq!(reuse_phase.counts.reused_bytes, copied);
    assert_eq!(reuse_phase.allocated_view_bytes, Some(copy_allocation));
    println!("reuse phase completed in {:?}", reuse_phase.elapsed);

    // A second view grows nothing and the shared cache never shrinks to fund a private copy.
    assert_eq!(tree_allocation(&content), Some(copy_allocation));
    let cached_after = cache_roots
        .iter()
        .map(|dir| tree_allocation(dir))
        .collect::<Option<Vec<u64>>>();
    assert_eq!(cached_after, cached_before);

    // A second profile reuses the same verified cache objects and still needs its own private
    // copy, so the two `instances-v1/<id>/content` roots allocate independently.
    let (store_b, plan_b) = bench.plan_b();
    prepare_with(root, &store_b, &plan_b, false, |_| true, |o| bench.fetch(o)).unwrap();
    let content_b = bench.content(bench.profile_b);
    let started = Instant::now();
    let other = view::materialize(
        root,
        &store_b,
        &plan_b,
        &plan_b.summary.metadata_sha1,
        |_| true,
    )
    .unwrap();
    report.record(PhaseMeasurement::measure(
        "overlap-copy",
        started.elapsed(),
        other.summary().into(),
        cache_allocation(&store_b, &[&plan, &plan_b]),
        tree_allocation(&content_b),
    ));
    assert_eq!(other.summary().copied_bytes, other.summary().total_bytes);
    assert!(other.summary().copied_bytes > 0);
    assert_eq!(tree_allocation(&content), Some(copy_allocation));
    assert_eq!(report.phases.len(), 3);
    println!("{report:#?}");
    emit(&report);
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn corrupt_private_view_recopies_only_from_the_verified_cache() {
    let bench = Synthetic::new();
    let root = bench.temp.path();
    let (store, plan) = bench.plan_a();
    let pin = plan.summary.metadata_sha1.clone();
    prepare_with(root, &store, &plan, false, |_| true, |o| bench.fetch(o)).unwrap();

    let client_object = &plan.objects[&plan.client_sha1];
    let shared = store.object(client_object, &plan.client_sha1).unwrap();
    let content = bench.content(bench.profile_a);
    let first = view::materialize(root, &store, &plan, &pin, |_| true).unwrap();
    let client = first.paths().client_jar().to_owned();
    let original = fs::read(&client).unwrap();
    assert_eq!(fs::read(&shared).unwrap(), original);
    drop(first);

    // Damage one private file. The private copy and the cache object are independent files, so
    // the cache still holds the verified bytes.
    fs::write(&client, vec![b'!'; original.len()]).unwrap();
    assert_eq!(fs::read(&shared).unwrap(), original);

    let started = Instant::now();
    let repaired = view::materialize(root, &store, &plan, &pin, |_| true).unwrap();
    let mut report = ReuseReport::new(&plan);
    report.record(PhaseMeasurement::measure(
        "recopy",
        started.elapsed(),
        repaired.summary().into(),
        cache_allocation(&store, &[&plan]),
        tree_allocation(&content),
    ));

    // The view rebuilds its content as one staged tree from the verified cache, so a single
    // damaged file costs a full private recopy and never a network transfer. This is the
    // measured fallback cost; per-file repair is not a behaviour of the current design.
    assert_eq!(
        repaired.summary().copied_bytes,
        repaired.summary().total_bytes
    );
    assert_eq!(repaired.summary().reused_bytes, 0);
    assert!(repaired.summary().copied_bytes > client_object.size);
    assert_eq!(fs::read(&client).unwrap(), original);
    assert_eq!(fs::read(&shared).unwrap(), original);
    let recopy = report.last();
    assert_eq!(recopy.phase, "recopy");
    assert_eq!(recopy.counts.copied_bytes, repaired.summary().total_bytes);
    assert!(recopy
        .allocated_view_bytes
        .is_some_and(|bytes| bytes >= repaired.summary().total_bytes));
    println!("recopy phase completed in {:?}", recopy.elapsed);
    println!("{report:#?}");
    emit(&report);
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
fn no_hardlink_guard_holds_after_measurement() {
    let bench = Synthetic::new();
    let root = bench.temp.path();
    let (store, plan) = bench.plan_a();
    let pin = plan.summary.metadata_sha1.clone();
    prepare_with(root, &store, &plan, false, |_| true, |o| bench.fetch(o)).unwrap();

    let shared = store
        .object(&plan.objects[&plan.client_sha1], &plan.client_sha1)
        .unwrap();
    let content = bench.content(bench.profile_a);
    let first = view::materialize(root, &store, &plan, &pin, |_| true).unwrap();
    let client = first.paths().client_jar().to_owned();
    let original = fs::read(&client).unwrap();
    drop(first);

    // An edit to the private view must not reach the shared cache object.
    fs::write(&client, b"edited private content").unwrap();
    assert_eq!(fs::read(&shared).unwrap(), original);
    assert_ne!(fs::read(&client).unwrap(), original);

    // Repairing the view restores the copy and still leaves the cache untouched.
    let mut report = ReuseReport::new(&plan);
    let started = Instant::now();
    let repaired = view::materialize(root, &store, &plan, &pin, |_| true).unwrap();
    report.record(PhaseMeasurement::measure(
        "guard-recopy",
        started.elapsed(),
        repaired.summary().into(),
        cache_allocation(&store, &[&plan]),
        tree_allocation(&content),
    ));
    assert_eq!(fs::read(&client).unwrap(), original);
    assert_eq!(fs::read(&shared).unwrap(), original);
    assert_eq!(
        repaired.summary().copied_bytes,
        repaired.summary().total_bytes
    );

    // Allocation is doubled by design: the cache object and the private copy are separate
    // files. A hardlink or reflink would show a single allocation here.
    let cached = tree_allocation(&store.dir.join("objects")).unwrap();
    let private = tree_allocation(&content).unwrap();
    assert!(private >= repaired.summary().total_bytes);
    assert!(cached >= plan.index.size);
    emit(&report);
}
