use super::*;
use carbon_profiles::{ImportedPack, VanillaVersion};
use std::{io::Cursor, path::PathBuf};
use uuid::Uuid;
use zip::ZipArchive;

fn profile() -> Profile {
    Profile {
        icon_id: None,
        imported_pack: Some(ImportedPack {
            name: "Fixture".into(),
            loader: Some(LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10").unwrap()),
            pending_files: 0,
        }),
        server_address: None,
        id: Uuid::new_v4(),
        name: "Fixture".into(),
        version: VanillaVersion::Release1_21_1,
        memory_mib: 2048,
        window_width: 1280,
        window_height: 720,
    }
}

fn write(root: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

fn instance() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "game/mods/alpha.jar", b"alpha");
    write(&root, "game/mods/Beta.jar", b"beta");
    write(&root, "game/shaderpacks/pack.zip", b"shader");
    write(&root, "game/config/settings.json", b"config");
    write(&root, "game/options.txt", b"options");
    write(&root, "game/saves/world/level.dat", b"world");
    write(&root, "game/screenshots/shot.png", b"shot");
    write(&root, "game/resourcepacks/pack.zip", b"rp");
    write(&root, "game/logs/latest.log", b"CANARY-LOG-SECRET");
    write(&root, "game/launcher_accounts.json", b"CANARY-ACCOUNT");
    write(&root, "game/assets/objects/blob", b"runtime");
    write(&root, "pack.sha256", b"receipt");
    write(&root, "modrinth.index.json", b"index");
    write(&root, "game/unknown.dat", b"unknown");
    temp
}

fn included(plan: &ExportPlan) -> Vec<String> {
    plan.included().map(|entry| entry.path.clone()).collect()
}

#[test]
fn classification_is_deterministic_and_explains_every_decision() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let first = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let second = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert_eq!(first.digest, second.digest);
    assert_eq!(first.manifest, second.manifest);
    assert_eq!(first.entries, second.entries);
    assert!(first.problems.is_empty(), "{:?}", first.problems);

    // Portable content only, sorted by relative path.
    assert_eq!(
        included(&first),
        vec![
            "game/mods/Beta.jar".to_owned(),
            "game/mods/alpha.jar".to_owned(),
            "game/shaderpacks/pack.zip".to_owned(),
        ]
    );
    let reason = |path: &str| {
        first
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .unwrap()
            .reason
    };
    assert_eq!(
        reason("game/config/settings.json"),
        Reason::PersonalDataNotSelected(PersonalKind::Config)
    );
    assert_eq!(
        reason("game/saves/world/level.dat"),
        Reason::PersonalDataNotSelected(PersonalKind::Saves)
    );
    assert_eq!(reason("game/logs/latest.log"), Reason::Diagnostics);
    assert_eq!(reason("game/assets/objects/blob"), Reason::LauncherRuntime);
    assert_eq!(reason("pack.sha256"), Reason::ImportReceipt);
    assert_eq!(reason("game/unknown.dat"), Reason::UnknownContent);
    // Personal omissions are explicit, never silent.
    assert!(first
        .entries
        .iter()
        .all(|entry| entry.decision == Decision::Included || !entry.reason.message().is_empty()));
}

#[test]
fn personal_data_is_opt_in_category_by_category() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let selected = PersonalData {
        saves: true,
        ..PersonalData::default()
    };
    let plan = plan_export(&root, &profile, selected).unwrap();
    let files = included(&plan);
    assert!(files.contains(&"game/saves/world/level.dat".to_owned()));
    assert!(!files.iter().any(|path| path.contains("screenshots")));
    assert!(!files.iter().any(|path| path.contains("config/")));
    assert!(plan.personal_data.saves);
    assert!(!plan.personal_data.config);
}

#[test]
fn preview_equals_write_and_round_trips() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let destination = temp.path().join("export.zip");
    let outcome = write_export(&plan, &profile, &root, &destination, false).unwrap();
    assert_eq!(outcome.entries, plan.included().count() + 1);
    assert_eq!(outcome.digest, plan.digest);

    let bytes = fs::read(&destination).unwrap();
    let review = review_export(&bytes).unwrap();
    let mut expected = included(&plan);
    expected.sort();
    assert_eq!(review.files, expected);
    assert_eq!(review.name, "Fixture");
    assert_eq!(review.minecraft, "1.21.1");
    assert_eq!(review.loader.as_deref(), Some("fabric-loader 0.16.10"));
    assert_eq!(review.excluded, plan.excluded().count());
    assert_eq!(review.omitted, plan.omitted().count());

    // Every archive member equals the previewed bytes.
    let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    for entry in plan.included() {
        let mut member = zip.by_name(&entry.path).unwrap();
        let mut data = Vec::new();
        member.read_to_end(&mut data).unwrap();
        assert_eq!(
            hex::encode(Sha256::digest(&data)),
            entry.sha256.clone().unwrap()
        );
        assert_eq!(data.len() as u64, entry.size);
    }

    // Two runs of the same fixture produce byte-identical archives.
    let second = temp.path().join("export-again.zip");
    write_export(&plan, &profile, &root, &second, false).unwrap();
    assert_eq!(bytes, fs::read(&second).unwrap());
}

#[test]
fn archive_never_carries_secrets_or_local_paths() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let destination = temp.path().join("export.zip");
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    let bytes = fs::read(&destination).unwrap();
    let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut text = String::new();
    for index in 0..zip.len() {
        let mut member = zip.by_index(index).unwrap();
        let mut data = Vec::new();
        member.read_to_end(&mut data).unwrap();
        text.push_str(&String::from_utf8_lossy(&data));
    }
    assert!(!text.contains("CANARY-LOG-SECRET"));
    assert!(!text.contains("CANARY-ACCOUNT"));
    assert!(!text.contains("launcher_accounts"));
    assert!(!text.contains("latest.log"));
    let root_text = root.to_string_lossy();
    assert!(!text.contains(root_text.as_ref()));
    assert!(!String::from_utf8_lossy(&plan.manifest).contains(root_text.as_ref()));
    let preview: String = plan.entries.iter().map(ExportEntry::summary).collect();
    assert!(!preview.contains("CANARY"));
}

#[test]
fn writer_refuses_a_source_changed_after_the_preview() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    write(&root, "game/mods/alpha.jar", b"alpha-changed");
    let destination = temp.path().join("export.zip");
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("Preview again"), "{error}");
    assert!(!destination.exists());
    assert!(fs::read_dir(temp.path()).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains("tmp")));
}

#[test]
fn destination_is_never_replaced_without_confirmation() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let destination = temp.path().join("export.zip");
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    let original = fs::read(&destination).unwrap();
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(fs::read(&destination).unwrap(), original);
    write_export(&plan, &profile, &root, &destination, true).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), original);
}

#[test]
fn writer_refuses_a_profile_changed_after_the_preview() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let mut changed = profile.clone();
    changed.imported_pack.as_mut().unwrap().loader =
        Some(LoaderSpec::from_pack_dependency("quilt-loader", "0.1").unwrap());
    let destination = temp.path().join("export.zip");
    let error = write_export(&plan, &changed, &root, &destination, false).unwrap_err();
    assert!(error.contains("profile changed"), "{error}");
    assert!(!destination.exists());
}

#[test]
fn writer_refuses_a_tampered_plan() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let mut plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    plan.entries
        .push(omitted("../outside".into(), Reason::PortableContent));
    let destination = temp.path().join("export.zip");
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("Preview again"), "{error}");
    assert!(!destination.exists());
}

fn plan_profile() -> PlanProfile {
    PlanProfile {
        name: "Fixture".into(),
        minecraft: "1.21.1".into(),
        loader: None,
    }
}

#[test]
fn writer_refuses_unsafe_paths_even_in_a_self_consistent_plan() {
    let profile = Profile {
        imported_pack: None,
        ..profile()
    };
    let entries = vec![ExportEntry {
        path: "../outside".into(),
        decision: Decision::Included,
        reason: Reason::PortableContent,
        size: 1,
        sha256: Some(hex::encode(Sha256::digest(b"x"))),
    }];
    let personal = PersonalData::default();
    let manifest = b"{}".to_vec();
    let projected = project(&profile);
    let temp = tempfile::tempdir().unwrap();
    let instance = temp.path().join("instance");
    fs::create_dir(&instance).unwrap();
    let root = SourceDir::open_root(&instance).unwrap().identity().unwrap();
    let plan = ExportPlan {
        profile: projected.clone(),
        personal_data: personal,
        digest: compute_digest(&projected, personal, root, &entries, &manifest, &[]),
        entries,
        manifest,
        included_bytes: 1,
        problems: Vec::new(),
        root,
    };
    let error = write_export(
        &plan,
        &profile,
        &instance,
        &temp.path().join("export.zip"),
        false,
    )
    .unwrap_err();
    assert!(error.contains("unsafe"), "{error}");
}

#[test]
fn unsafe_paths_and_device_names_are_refused() {
    for path in [
        "../saves",
        "/absolute",
        "C:/config",
        "game/a//b",
        "game/a/./b",
        "game/a/../b",
        "game/mods/con.jar",
        "game/mods/LPT1.txt",
        "game/mods/trailing.",
        "game/mods/trailing ",
        "game\\mods\\x.jar",
        "game/mods/star*.jar",
        "game/mods/pipe|.jar",
        "game/mods/bidi\u{202e}txt",
        "game/mods/ünïcode (1).jar",
    ] {
        assert!(!crate::valid_path(path), "{path}");
    }
    for path in [
        "game/mods/alpha.jar",
        "game/config/settings.json",
        "game/mods/Alpha (1) [x].jar",
    ] {
        assert!(crate::valid_path(path), "{path}");
    }
}

#[test]
fn exported_names_always_satisfy_the_import_policy() {
    let temp = instance();
    let root = temp.path().join("instance");
    write(&root, "game/mods/ünïcode.jar", b"unicode");
    write(&root, "game/mods/Büxi (1).jar", b"unicode");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    // Names the importer rejects are omitted with an explicit reason, never written.
    for path in ["game/mods/ünïcode.jar", "game/mods/Büxi (1).jar"] {
        let entry = plan
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .unwrap();
        assert_eq!(entry.decision, Decision::Omitted);
        assert_eq!(entry.reason, Reason::UnsafeName);
    }
    let destination = temp.path().join("export.zip");
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    let bytes = fs::read(&destination).unwrap();
    let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    assert!(!zip.is_empty());
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).unwrap();
        let raw = std::str::from_utf8(entry.name_raw()).unwrap();
        let name = raw.strip_suffix('/').unwrap_or(raw);
        assert!(crate::valid_path(name), "member {name} is not importable");
    }
    for entry in plan.included() {
        assert!(
            crate::valid_path(&entry.path),
            "planned {} is not importable",
            entry.path
        );
    }
}

#[test]
fn collisions_are_omitted_not_silently_written() {
    let mut entries = vec![
        ExportEntry {
            path: "game/mods/Alpha.jar".into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 1,
            sha256: Some("a".into()),
        },
        ExportEntry {
            path: "game/mods/alpha.jar".into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 1,
            sha256: Some("b".into()),
        },
        ExportEntry {
            path: "game/config/alpha.jar".into(),
            decision: Decision::Excluded,
            reason: Reason::PersonalDataNotSelected(PersonalKind::Config),
            size: 0,
            sha256: None,
        },
    ];
    resolve_collisions(&mut entries);
    assert_eq!(entries[0].decision, Decision::Omitted);
    assert_eq!(entries[1].decision, Decision::Omitted);
    assert_eq!(entries[0].reason, Reason::CaseCollision);
    assert_eq!(entries[1].reason, Reason::CaseCollision);
    // An excluded entry cannot collide inside the archive.
    assert_eq!(entries[2].decision, Decision::Excluded);
}

#[test]
fn file_and_directory_prefix_collisions_are_omitted() {
    let mut entries = vec![
        ExportEntry {
            path: "game/mods/tree".into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 1,
            sha256: Some("a".into()),
        },
        ExportEntry {
            path: "game/mods/TREE/nested.jar".into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 1,
            sha256: Some("b".into()),
        },
    ];
    resolve_collisions(&mut entries);
    assert_eq!(entries[0].decision, Decision::Omitted);
    assert_eq!(entries[1].decision, Decision::Omitted);
}

#[test]
fn bounds_are_rejected_before_publish() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "game/mods/alpha.jar", b"alpha");
    let big = root.join("game/mods/big.jar");
    File::create(&big)
        .unwrap()
        .set_len(MAX_ARCHIVE + 1)
        .unwrap();
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert!(plan
        .problems
        .iter()
        .any(|problem| problem.contains("16 MiB")));
    let destination = temp.path().join("export.zip");
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("16 MiB"), "{error}");
    assert!(!destination.exists());

    let entries: Vec<ExportEntry> = (0..=MAX_ENTRIES)
        .map(|index| ExportEntry {
            path: format!("game/mods/{index}.jar"),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 1,
            sha256: Some(hex::encode(Sha256::digest(b"a"))),
        })
        .collect();
    let manifest = b"{}".to_vec();
    let identity = SourceDir::open_root(&root).unwrap().identity().unwrap();
    let plan = ExportPlan {
        profile: plan_profile(),
        personal_data: PersonalData::default(),
        digest: compute_digest(
            &plan_profile(),
            PersonalData::default(),
            identity,
            &entries,
            &manifest,
            &[],
        ),
        entries,
        manifest,
        included_bytes: 1,
        problems: Vec::new(),
        root: identity,
    };
    let mut plain = profile.clone();
    plain.imported_pack = None;
    let error = write_export(&plan, &plain, &root, &destination, false).unwrap_err();
    assert!(error.contains("entries"), "{error}");
}

#[test]
fn unreadable_entries_are_reported_not_silently_skipped() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert!(plan.omitted().any(|entry| entry.path == "game/unknown.dat"));
    assert!(plan
        .excluded()
        .any(|entry| entry.path == "game/config/settings.json"));
    assert!(plan.included_bytes <= MAX_ARCHIVE);
    // Dropping a source after planning refuses the write instead of publishing a partial set.
    fs::remove_file(root.join("game/mods/alpha.jar")).unwrap();
    let error =
        write_export(&plan, &profile, &root, &temp.path().join("e.zip"), false).unwrap_err();
    assert!(error.contains("unavailable"), "{error}");
    assert!(!temp.path().join("e.zip").exists());
}

#[cfg(unix)]
#[test]
fn links_are_never_followed() {
    use std::os::unix::fs::symlink;
    let temp = instance();
    let root = temp.path().join("instance");
    let outside = temp.path().join("outside.jar");
    fs::write(&outside, b"CANARY-LINK").unwrap();
    symlink(&outside, root.join("game/mods/link.jar")).unwrap();
    symlink(temp.path(), root.join("game/mods/linkdir")).unwrap();
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let link = plan
        .entries
        .iter()
        .find(|entry| entry.path == "game/mods/link.jar")
        .unwrap();
    assert_eq!(link.decision, Decision::Omitted);
    assert_eq!(link.reason, Reason::LinkedEntry);
    assert!(plan
        .entries
        .iter()
        .any(|entry| entry.path == "game/mods/linkdir" && entry.reason == Reason::LinkedEntry));
    let destination = temp.path().join("export.zip");
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    let bytes = fs::read(&destination).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("CANARY-LINK"));
}

#[cfg(unix)]
#[test]
fn a_swapped_source_directory_is_not_followed() {
    use std::os::unix::fs::symlink;
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();

    // Replace a scanned directory with a link to a tree holding same-sized
    // files. Opening the planned path must fail rather than read outside.
    let mods = root.join("game/mods");
    fs::rename(&mods, root.join("game/mods-kept")).unwrap();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("alpha.jar"), b"other").unwrap();
    fs::write(outside.join("Beta.jar"), b"beta").unwrap();
    symlink(&outside, &mods).unwrap();

    assert!(open_source(&SourceDir::open_root(&root).unwrap(), "game/mods/alpha.jar").is_err());
    let destination = temp.path().join("export.zip");
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("Preview again"), "{error}");
    assert!(!destination.exists());
}

// The writer opens its own root after the preview, so the pathname could
// now answer to a different directory object. The plan carries the
// previewed root's identity, and a different object is refused even when
// every planned file exists with byte-identical content.
#[cfg(any(unix, windows))]
#[test]
fn writer_refuses_a_root_replaced_at_the_same_path() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();

    fs::rename(&root, temp.path().join("instance-moved")).unwrap();
    for (path, bytes) in [
        ("game/mods/Beta.jar", b"beta".as_slice()),
        ("game/mods/alpha.jar", b"alpha".as_slice()),
        ("game/shaderpacks/pack.zip", b"shader".as_slice()),
    ] {
        write(&root, path, bytes);
    }
    assert!(root.exists());

    let destination = temp.path().join("export.zip");
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("changed after the preview"), "{error}");
    assert!(!destination.exists());
}

#[test]
fn review_rejects_a_member_altered_at_the_same_size() {
    let manifest = Manifest {
        format: EXPORT_FORMAT.to_owned(),
        profile: plan_profile(),
        personal_data: PersonalData::default(),
        files: vec![ManifestFile {
            path: "game/mods/alpha.jar".into(),
            size: 5,
            sha256: hex::encode(Sha256::digest(b"alpha")),
        }],
        excluded: 0,
        omitted: 0,
    };
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let build = |content: &[u8]| {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(EXPORT_MANIFEST, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&manifest).unwrap();
        zip.start_file("game/mods/alpha.jar", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content).unwrap();
        zip.finish().unwrap().into_inner()
    };
    assert!(review_export(&build(b"alpha")).is_ok());
    // Same declared and stored size, different bytes.
    assert_eq!(b"alphb".len(), 5);
    let error = review_export(&build(b"alphb")).unwrap_err();
    assert!(error.contains("content"), "{error}");
}

fn review_bytes(files: &[(&str, &[u8])], personal: PersonalData) -> Vec<u8> {
    let manifest = Manifest {
        format: EXPORT_FORMAT.to_owned(),
        profile: plan_profile(),
        personal_data: personal,
        files: files
            .iter()
            .map(|(path, data)| ManifestFile {
                path: (*path).to_owned(),
                size: data.len() as u64,
                sha256: hex::encode(Sha256::digest(data)),
            })
            .collect(),
        excluded: 0,
        omitted: 0,
    };
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(EXPORT_MANIFEST, SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&manifest).unwrap();
    for (path, data) in files {
        zip.start_file(*path, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn review_rejects_a_local_header_name_that_differs_from_the_central_directory() {
    let bytes = review_bytes(
        &[("game/mods/alpha.jar", b"alpha".as_slice())],
        PersonalData::default(),
    );
    // A writer-produced archive is the control: both headers agree.
    review_export(&bytes).unwrap();

    let header = {
        let mut zip = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        let entry = zip.by_name("game/mods/alpha.jar").unwrap();
        assert_eq!(entry.name_raw(), b"game/mods/alpha.jar".as_slice());
        entry.header_start() as usize
    };
    // Local file header: 30 fixed bytes, then the member name.
    let name = header + 30;
    assert_eq!(&bytes[name..name + 19], &b"game/mods/alpha.jar"[..]);
    let mut edited = bytes.clone();
    // Same length and still ordinary: only the local spelling differs.
    edited[name..name + 19].copy_from_slice(b"game/mods/bravo.jar");
    assert_ne!(edited, bytes);
    let error = review_export(&edited).unwrap_err();
    assert!(error.contains("inconsistent"), "{error}");
}

#[test]
fn directory_scan_stops_at_the_remaining_allowance() {
    let temp = tempfile::tempdir().unwrap();
    for index in 0..10 {
        write(temp.path(), &format!("entry-{index}"), b"x");
    }
    let dir = SourceDir::open_root(temp.path()).unwrap();
    let (entries, exceeded) = dir.read_entries(3).unwrap();
    assert!(exceeded);
    assert_eq!(entries.len(), 3);
    let (entries, exceeded) = dir.read_entries(10).unwrap();
    assert!(!exceeded);
    assert_eq!(entries.len(), 10);
    let (entries, exceeded) = dir.read_entries(0).unwrap();
    assert!(exceeded);
    assert!(entries.is_empty());
}

// `readdir` reports a failure only through `errno`, so the slot is cleared
// before every call. A clean end therefore stays clean even after an earlier
// failed syscall left a value behind.
#[cfg(unix)]
#[test]
fn a_clean_end_of_a_listing_is_not_a_read_error() {
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir().unwrap();
    write(temp.path(), "kept.jar", b"kept");
    let missing = temp.path().join("missing");
    // Leave a failed syscall's errno behind, as any earlier call can.
    // SAFETY: the path is NUL-terminated below and opened read-only.
    let failed = unsafe {
        let name = std::ffi::CString::new(missing.as_os_str().as_bytes()).unwrap();
        libc::open(name.as_ptr(), libc::O_RDONLY)
    };
    assert!(failed < 0);
    let dir = SourceDir::open_root(temp.path()).unwrap();
    let (entries, exceeded) = dir.read_entries(10).unwrap();
    assert!(!exceeded);
    assert_eq!(entries.len(), 1);
}

// A name can be listed and then removed before its metadata is read, as a
// rotating log does. The enumeration still reports the name as vanished
// rather than dropping it; the walk decides what that means.
#[cfg(unix)]
#[test]
fn a_listed_entry_that_vanished_is_reported_not_dropped() {
    let temp = tempfile::tempdir().unwrap();
    write(temp.path(), "kept.jar", b"kept");
    let dir = SourceDir::open_root(temp.path()).unwrap();
    assert!(matches!(dir.child(OsStr::new("rotated.log")), Ok(None)));
    // Other inspection failures still surface instead of being skipped.
    assert_eq!(
        dir.child(OsStr::new("bad\0name")).unwrap_err(),
        Reason::UnreadableEntry
    );
    let (entries, exceeded) = dir.read_entries(10).unwrap();
    assert!(!exceeded);
    assert_eq!(entries.len(), 1);
}

// Only content the policy already excludes may disappear without a trace.
// Anything else could have been exported, so its disappearance is reported
// instead of silently shrinking the preview.
#[cfg(unix)]
#[test]
fn a_vanished_entry_is_reported_unless_policy_excludes_it() {
    let personal = PersonalData::default();
    assert!(vanished_entry("game/logs/latest.log".to_owned(), personal).is_none());
    assert!(vanished_entry("game/assets/objects/blob".to_owned(), personal).is_none());
    let omitted = vanished_entry("game/mods/alpha.jar".to_owned(), personal).unwrap();
    assert_eq!(omitted.decision, Decision::Omitted);
    assert_eq!(omitted.reason, Reason::UnreadableEntry);
    assert!(vanished_entry("game/unknown.dat".to_owned(), personal).is_some());
    let selected = PersonalData {
        saves: true,
        ..PersonalData::default()
    };
    assert!(vanished_entry("game/saves/world/level.dat".to_owned(), selected).is_some());
    let not_selected = PersonalData::default();
    assert!(vanished_entry("game/saves/world/level.dat".to_owned(), not_selected).is_none());
}

// One successful `GetFileInformationByHandleEx` call returns only the entries
// that fit its buffer, so a directory larger than one batch must be read to
// the end and the scan allowance must carry across batches.
#[cfg(windows)]
#[test]
fn windows_enumeration_continues_past_the_first_batch() {
    let temp = tempfile::tempdir().unwrap();
    // 600 names of 79 characters need roughly 136 KiB of directory records,
    // more than the first 64 KiB batch can hold.
    let name = |index: usize| format!("{index:04}-{}.jar", "e".repeat(70));
    for index in 0..600 {
        write(temp.path(), &name(index), b"x");
    }
    let dir = SourceDir::open_root(temp.path()).unwrap();
    let (entries, exceeded) = dir.read_entries(MAX_SCANNED).unwrap();
    assert!(!exceeded, "the whole directory fits the allowance");
    assert_eq!(entries.len(), 600);
    let (entries, exceeded) = dir.read_entries(300).unwrap();
    assert!(exceeded, "the allowance was exceeded in a later batch");
    assert_eq!(entries.len(), 300);
}

// `.` and `..` are removed from a batch before it is returned, so a batch
// that named only them is empty. Emptiness is not the end of the
// enumeration: only `ERROR_NO_MORE_FILES` is, so the next batch must still
// be requested and its name returned.
#[cfg(windows)]
#[test]
fn a_dot_only_batch_does_not_end_windows_enumeration() {
    use std::collections::VecDeque;

    // One `FILE_FULL_DIR_INFO` record: 68 header bytes plus the name.
    fn record(name: &str, next: u32) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let mut record = vec![0u8; 68 + units.len() * 2];
        record[0..4].copy_from_slice(&next.to_le_bytes());
        record[60..64].copy_from_slice(&(units.len() as u32 * 2).to_le_bytes());
        for (index, unit) in units.iter().enumerate() {
            record[68 + index * 2..70 + index * 2].copy_from_slice(&unit.to_le_bytes());
        }
        record
    }
    // A successful call: `done` stays false whatever the batch held.
    let parsed = |names: &[(&str, u32)]| {
        let mut buffer = Vec::new();
        for (name, next) in names {
            buffer.extend(record(name, *next));
        }
        let (entries, exceeded) = windows::entries(&buffer, 10).unwrap();
        windows::Listing::Batch(windows::Batch {
            entries,
            exceeded,
            done: false,
        })
    };

    let dot_only = parsed(&[(".", 70), ("..", 0)]);
    let real = parsed(&[("real.jar", 0)]);
    let end = windows::Listing::Batch(windows::Batch {
        entries: Vec::new(),
        exceeded: false,
        done: true,
    });
    let mut batches = VecDeque::from([dot_only, real, end]);

    let temp = tempfile::tempdir().unwrap();
    let dir = SourceDir::open_root(temp.path()).unwrap();
    let mut calls = 0;
    let (entries, exceeded) = dir
        .read_entries_with(10, |_, _, _| {
            calls += 1;
            Ok(batches.pop_front().expect("batches exhausted"))
        })
        .unwrap();
    assert_eq!(calls, 3, "the empty batch must not end the walk");
    assert!(!exceeded);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, OsString::from("real.jar"));
}

#[test]
fn entries_are_classified_from_the_directory_handle() {
    let temp = tempfile::tempdir().unwrap();
    write(temp.path(), "file.jar", b"abcde");
    fs::create_dir(temp.path().join("nested")).unwrap();
    let dir = SourceDir::open_root(temp.path()).unwrap();
    // The listing comes from the handle and carries every entry's kind and
    // size, so classification never resolves a pathname after a check.
    let (entries, exceeded) = dir.read_entries(10).unwrap();
    assert!(!exceeded);
    assert_eq!(entries.len(), 2, "{entries:?}");
    let kind = |name: &str| {
        entries
            .iter()
            .find(|(entry, _)| entry.to_str() == Some(name))
            .map(|(_, child)| child)
    };
    assert!(matches!(kind("file.jar"), Some(Child::File { len: 5 })));
    assert!(matches!(kind("nested"), Some(Child::Dir)));
    // Descending goes through the parent handle, not a joined pathname.
    let nested = dir.open_child(OsStr::new("nested")).unwrap();
    let (entries, exceeded) = nested.read_entries(10).unwrap();
    assert!(!exceeded);
    assert!(entries.is_empty());
}

/// Create a directory link. Unix uses `symlink`; Windows uses a junction,
/// which needs no privilege. Returns false where the platform refuses.
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link).is_ok();
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

#[test]
fn a_link_in_the_middle_is_never_enumerated_or_read() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "game/mods/alpha.jar", b"alpha");
    let outside = temp.path().join("outside");
    write(&outside, "mods/sentinel.jar", b"CANARY-OUTSIDE");
    // Replace a real directory with a link to a tree outside the instance.
    fs::remove_dir_all(root.join("game/mods")).unwrap();
    if !link_dir(&outside, &root.join("game/mods")) {
        // The platform refuses to create the link, so the scenario cannot be
        // built here.
        return;
    }
    let plan = plan_export(&root, &profile(), PersonalData::default()).unwrap();
    // The link is reported and never entered: no name from the outside tree
    // reaches the preview or the archive.
    assert!(plan
        .entries
        .iter()
        .any(|entry| entry.path == "game/mods" && entry.reason == Reason::LinkedEntry));
    assert!(plan
        .entries
        .iter()
        .all(|entry| !entry.path.contains("sentinel")));
    assert!(plan.included().next().is_none(), "{:?}", included(&plan));
    let destination = temp.path().join("export.zip");
    write_export(&plan, &profile(), &root, &destination, false).unwrap();
    let bytes = fs::read(&destination).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("CANARY-OUTSIDE"));
}

// White box: the held directory's own pathname can be replaced by a junction
// to another directory *inside* the same instance after it was listed.
// Containment alone accepts that target, so the open must also prove that the
// object it reached is a child of the handle that named it.
#[cfg(windows)]
#[test]
fn an_in_root_junction_swap_after_listing_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "mods/alpha.jar", b"listed");
    write(&root, "spare/alpha.jar", b"CANARY-OTHER-OBJECT");
    let dir = SourceDir::open_root(&root).unwrap();
    let held = dir.open_child(OsStr::new("mods")).unwrap();
    fs::rename(root.join("mods"), root.join("mods-held")).unwrap();
    if !link_dir(&root.join("spare"), &root.join("mods")) {
        // The platform refuses to create a junction, so the scenario cannot
        // be built here.
        return;
    }
    assert_eq!(
        held.open_file(OsStr::new("alpha.jar")).unwrap_err(),
        Reason::LinkedEntry
    );
}

#[cfg(windows)]
#[test]
fn windows_parent_and_same_compare_canonical_paths() {
    let units = |path: &str| -> Vec<u16> { path.encode_utf16().collect() };
    assert_eq!(
        windows::parent_of(&units(r"\\?\C:\game\instance\mods\a.jar")),
        Some(&units(r"\\?\C:\game\instance\mods")[..])
    );
    assert_eq!(
        windows::parent_of(&units(r"\\?\C:\a.jar")),
        Some(&units(r"\\?\C:")[..])
    );
    // Case and a trailing separator never change the answer.
    assert!(windows::same(
        &units(r"\\?\C:\game"),
        &units(r"\\?\C:\GAME\")
    ));
    assert!(!windows::same(
        &units(r"\\?\C:\game"),
        &units(r"\\?\C:\game\mods")
    ));
    assert!(!windows::same(
        &units(r"\\?\C:\game\mods"),
        &units(r"\\?\C:\game\mods-elsewhere")
    ));
}

// White box: the containment boundary itself rejects an ordinary directory
// that is outside the instance even though it carries no reparse point, which
// is the case a component swapped for a junction between the listing and the
// open produces on Windows.
#[cfg(windows)]
#[test]
fn windows_containment_requires_a_component_boundary() {
    let units = |path: &str| -> Vec<u16> { path.encode_utf16().collect() };
    let root = units(r"\\?\C:\game\instance");
    assert!(windows::within(&root, &units(r"\\?\C:\game\instance")));
    assert!(windows::within(
        &root,
        &units(r"\\?\C:\GAME\instance\mods\a.jar")
    ));
    // A shared name prefix is not containment.
    assert!(!windows::within(
        &root,
        &units(r"\\?\C:\game\instance-elsewhere\a.jar")
    ));
    assert!(!windows::within(&root, &units(r"\\?\C:\game")));
    // A trailing separator on the boundary does not widen it.
    let trailing = units(r"\\?\C:\game\instance\");
    assert!(windows::within(
        &trailing,
        &units(r"\\?\C:\game\instance\mods")
    ));
    assert!(!windows::within(
        &trailing,
        &units(r"\\?\C:\game\instance-elsewhere")
    ));
}

#[cfg(windows)]
#[test]
fn windows_containment_refuses_an_ordinary_directory_outside_the_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    fs::create_dir_all(root.join("game/mods")).unwrap();
    let outside = temp.path().join("outside");
    write(&outside, "nested/other.jar", b"other");
    write(&outside, "leaked.jar", b"leaked");
    let boundary = SourceDir::open_root(&root).unwrap().boundary.clone();
    let smuggled = {
        use std::os::windows::io::AsRawHandle;
        let dir = windows::open_dir_handle(&outside).unwrap();
        let at = windows::canonical(dir.as_raw_handle()).unwrap();
        SourceDir { dir, at, boundary }
    };
    assert!(matches!(
        smuggled.open_child(OsStr::new("nested")),
        Err(Reason::LinkedEntry)
    ));
    assert!(matches!(
        smuggled.open_file(OsStr::new("leaked.jar")),
        Err(Reason::LinkedEntry)
    ));
}

#[test]
fn depth_limit_has_its_own_reason() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    let mut rel = String::from("game/mods");
    for index in 0..MAX_DEPTH + 2 {
        rel.push_str(&format!("/d{index}"));
    }
    write(&root, &format!("{rel}/deep.jar"), b"deep");
    let plan = plan_export(&root, &profile(), PersonalData::default()).unwrap();
    assert!(plan
        .entries
        .iter()
        .any(|entry| entry.decision == Decision::Omitted && entry.reason == Reason::TooDeep));
    assert!(!plan
        .entries
        .iter()
        .any(|entry| entry.path.ends_with("deep.jar")));
}

#[test]
fn case_alias_directories_are_omitted() {
    let entry = |path: &str| ExportEntry {
        path: path.into(),
        decision: Decision::Included,
        reason: Reason::PortableContent,
        size: 1,
        sha256: Some("a".into()),
    };
    let mut entries = vec![
        entry("game/mods/Lib/a.jar"),
        entry("game/mods/lib/b.jar"),
        entry("game/mods/shared/x.jar"),
        entry("game/mods/shared/y.jar"),
    ];
    resolve_collisions(&mut entries);
    // The importer folds these to one directory with two spellings.
    assert_eq!(entries[0].decision, Decision::Omitted);
    assert_eq!(entries[1].decision, Decision::Omitted);
    assert_eq!(entries[0].reason, Reason::CaseCollision);
    assert_eq!(entries[1].reason, Reason::CaseCollision);
    // Several files below one spelling still travel.
    assert_eq!(entries[2].decision, Decision::Included);
    assert_eq!(entries[3].decision, Decision::Included);
}

#[test]
fn hashing_charges_exactly_the_bytes_read() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "game/mods/alpha.jar", b"alpha");
    let mut entry = ExportEntry {
        path: "game/mods/alpha.jar".into(),
        decision: Decision::Included,
        reason: Reason::PortableContent,
        size: 5,
        sha256: None,
    };
    let mut remaining = 10;
    hash_source(
        &SourceDir::open_root(root).unwrap(),
        &mut entry,
        &mut remaining,
    )
    .unwrap();
    assert_eq!(remaining, 5);
    assert!(entry.sha256.is_some());
}

#[cfg(unix)]
#[test]
fn hashing_uses_the_root_the_preview_opened() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "game/mods/alpha.jar", b"original");
    let opened = SourceDir::open_root(&root).unwrap();
    let mut entry = ExportEntry {
        path: "game/mods/alpha.jar".into(),
        decision: Decision::Included,
        reason: Reason::PortableContent,
        size: 8,
        sha256: None,
    };
    // The pathname is freed and a different tree with a same-size file takes
    // it. Hashing must still read the root this call opened, not the new
    // directory that now answers to the same name.
    fs::rename(&root, temp.path().join("instance-moved")).unwrap();
    write(&root, "game/mods/alpha.jar", b"swapped!");
    let mut remaining = 100;
    hash_source(&opened, &mut entry, &mut remaining).unwrap();
    assert_eq!(entry.sha256, Some(hex::encode(Sha256::digest(b"original"))));
}

#[test]
fn clearing_reported_problems_invalidates_the_plan() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "game/mods/alpha.jar", b"alpha");
    File::create(root.join("game/mods/big.jar"))
        .unwrap()
        .set_len(MAX_ARCHIVE + 1)
        .unwrap();
    let profile = profile();
    let mut plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert!(!plan.problems.is_empty());
    plan.problems.clear();
    let destination = temp.path().join("export.zip");
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("no longer matches"), "{error}");
    assert!(!destination.exists());
}

#[test]
fn a_stale_temporary_file_is_never_removed() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let stale = temp.path().join(".carbon-export-1-1.carbon-export-tmp");
    fs::write(&stale, b"not ours").unwrap();
    let destination = temp.path().join("export.zip");
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    assert_eq!(fs::read(&stale).unwrap(), b"not ours");
    let leftovers: Vec<String> = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name.ends_with(".carbon-export-tmp") && name != ".carbon-export-1-1.carbon-export-tmp"
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn staging_cleanup_does_not_delete_a_peer_file_after_replace_rename() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let destination = temp.path().join("export.zip");
    // Establish an initial destination so the replace=true path is taken.
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    assert!(destination.exists());

    set_staging_peer_hook(Some(Box::new(|staging| {
        // A distinct synthetic file a peer creates at the staging pathname
        // once the successful rename has freed it.
        fs::write(staging, b"peer-owned-distinct").unwrap();
        STAGING_PEER_PATH.with(|slot| *slot.borrow_mut() = Some(staging.to_path_buf()));
    })));
    let result = write_export(&plan, &profile, &root, &destination, true);
    set_staging_peer_hook(None);

    assert!(result.is_ok(), "{result:?}");
    review_export(&fs::read(&destination).unwrap()).unwrap();
    let peer = STAGING_PEER_PATH
        .with(|slot| slot.borrow().clone())
        .expect("the peer hook ran");
    // Correct behavior: the peer-created file must remain untouched.
    assert!(peer.exists(), "cleanup deleted a peer file");
    assert_eq!(fs::read(&peer).unwrap(), b"peer-owned-distinct");
}

// The write-failure and hard-link cleanup paths unlink a pathname, so the
// name is checked against the identity of the staging file this call
// created. A peer file that replaced the name must survive, even at the
// same size.
#[cfg(any(unix, windows))]
#[test]
fn staging_cleanup_removes_only_the_entry_it_reserved() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(".carbon-export-owned.carbon-export-tmp");

    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    let owned = Staging {
        path: path.clone(),
        identity: handle_identity(&file).unwrap(),
    };
    drop(file);
    owned.remove();
    assert!(!path.exists(), "the owned staging entry is removed");

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    let reserved = Staging {
        path: path.clone(),
        identity: handle_identity(&file).unwrap(),
    };
    file.write_all(b"ours").unwrap();
    drop(file);
    // The substitute is written at its own name and then renamed over the
    // freed one. Writing it at `path` after unlinking would let Linux tmpfs
    // hand the freed inode straight back, so the substitution would keep the
    // reserved identity and prove nothing.
    let peer = temp.path().join("peer-source");
    fs::write(&peer, b"peer").unwrap();
    fs::remove_file(&path).unwrap();
    fs::rename(&peer, &path).unwrap();
    assert_ne!(
        path_identity(&path).unwrap(),
        reserved.identity,
        "the substituted file must have a distinct OS file identity"
    );
    let destination = temp.path().join("export.zip");
    assert!(reserved.publish(&destination, false).is_err());
    assert!(!destination.exists());
    reserved.remove();
    assert_eq!(
        fs::read(&path).unwrap(),
        b"peer",
        "cleanup deleted a substituted file of the same size"
    );
}

#[test]
fn reserved_temporary_files_are_unique_and_exclusive() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("export.zip");
    let (first, first_file) = reserve_temp(temp.path(), &destination).unwrap();
    let (second, second_file) = reserve_temp(temp.path(), &destination).unwrap();
    assert_ne!(first.path, second.path);
    assert!(first.path.exists());
    assert!(second.path.exists());
    // The staging name never embeds the destination, so it stays short even
    // when the chosen destination component is legal but long.
    for path in [&first.path, &second.path] {
        assert!(path.file_name().unwrap().len() <= 64, "{path:?}");
    }
    let error = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&first.path)
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    drop((first_file, second_file));
    fs::remove_file(first.path).unwrap();
    fs::remove_file(second.path).unwrap();
}

// Reservation takes cleanup ownership at `create_new`, before the identity
// is recorded. A reservation whose identity lookup failed is discarded, but
// only while the name still resolves to the file this call created, so a
// peer-substituted pathname survives.
#[cfg(any(unix, windows))]
#[test]
fn an_unidentified_reservation_is_discarded_only_while_it_is_ours() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("export.zip");

    let (staged, file) = reserve_temp(temp.path(), &destination).unwrap();
    let path = staged.path.clone();
    discard_reserved(&path, &file);
    assert!(!path.exists(), "the unidentified reservation is removed");

    let (staged, file) = reserve_temp(temp.path(), &destination).unwrap();
    let path = staged.path.clone();
    let peer = temp.path().join("peer-source");
    fs::write(&peer, b"peer-owned").unwrap();
    fs::remove_file(&path).unwrap();
    fs::rename(&peer, &path).unwrap();
    discard_reserved(&path, &file);
    assert_eq!(
        fs::read(&path).unwrap(),
        b"peer-owned",
        "discard deleted a substituted file"
    );
    fs::remove_file(&path).unwrap();
}

#[test]
fn a_staging_candidate_matching_the_destination_is_skipped() {
    let temp = tempfile::tempdir().unwrap();
    let process = 0x51u32;
    let destination = temp.path().join(staging_name(process, 0));
    let mut sequence = 0u64;
    let (staged, file) = reserve_temp_with(temp.path(), &destination, process, || {
        let current = sequence;
        sequence += 1;
        current
    })
    .unwrap();
    assert_ne!(staged.path, destination);
    assert!(
        !destination.exists(),
        "staging must not create the chosen destination"
    );
    drop(file);
    fs::remove_file(staged.path).unwrap();
}

#[test]
fn a_staging_shaped_destination_keeps_its_archive() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let destination = temp.path().join(staging_name(std::process::id(), 0));
    for replace in [false, true] {
        write_export(&plan, &profile, &root, &destination, replace).unwrap();
        assert!(destination.exists(), "replace={replace}");
        let bytes = fs::read(&destination).unwrap();
        review_export(&bytes).unwrap();
    }
}

// A 240-byte basename is legal on ext4, APFS and NTFS, but the former
// staging name embedded it and grew past the 255-byte per-component limit,
// so a valid destination could never be exported.
#[test]
fn a_long_but_legal_destination_component_is_exported() {
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let name = format!("{}.zip", "e".repeat(236));
    assert_eq!(name.len(), 240);
    let destination = temp.path().join(&name);
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    let bytes = fs::read(&destination).unwrap();
    review_export(&bytes).unwrap();
}

#[test]
fn publication_refuses_an_unexpected_destination() {
    let temp = tempfile::tempdir().unwrap();
    let staged = temp.path().join(".staged.carbon-export-tmp");
    fs::write(&staged, b"new").unwrap();
    let destination = temp.path().join("export.zip");
    fs::write(&destination, b"old").unwrap();
    let error = publish_export(&staged, &destination, false).unwrap_err();
    assert!(error.contains("appeared"), "{error}");
    assert_eq!(fs::read(&destination).unwrap(), b"old");
    assert!(staged.exists(), "the caller removes the temp it owns");

    fs::remove_file(&destination).unwrap();
    publish_export(&staged, &destination, false).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"new");
}

#[test]
fn failed_no_replace_link_keeps_the_destination_and_never_renames() {
    let temp = tempfile::tempdir().unwrap();
    let staged = temp.path().join(".staged.carbon-export-tmp");
    fs::write(&staged, b"new").unwrap();
    let destination = temp.path().join("export.zip");
    fs::write(&destination, b"old").unwrap();

    let error = publish_export_with(&staged, &destination, false, |_, _| {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    })
    .unwrap_err();
    assert!(error.contains("Nothing was overwritten"), "{error}");
    assert_eq!(fs::read(&destination).unwrap(), b"old");
    assert_eq!(
        fs::read(&staged).unwrap(),
        b"new",
        "the caller removes the staged archive it owns"
    );
}

#[test]
fn failed_no_replace_link_does_not_publish_a_partial_archive() {
    let temp = tempfile::tempdir().unwrap();
    let staged = temp.path().join(".staged.carbon-export-tmp");
    fs::write(&staged, b"new").unwrap();
    let destination = temp.path().join("export.zip");

    let error = publish_export_with(&staged, &destination, false, |_, _| {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    })
    .unwrap_err();
    assert!(error.contains("Nothing was overwritten"), "{error}");
    assert!(
        fs::symlink_metadata(&destination).is_err(),
        "a failed link must not fall back to rename"
    );
    assert_eq!(fs::read(&staged).unwrap(), b"new");
}

#[test]
fn failed_publication_keeps_the_previous_archive() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("export.zip");
    fs::write(&destination, b"old").unwrap();
    let error = publish_export(&temp.path().join("missing.tmp"), &destination, true).unwrap_err();
    assert!(error.contains("publish"), "{error}");
    assert_eq!(fs::read(&destination).unwrap(), b"old");

    // End to end: a source changed after the preview aborts before publication.
    let temp = instance();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let destination = temp.path().join("export.zip");
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    let original = fs::read(&destination).unwrap();
    write(&root, "game/mods/alpha.jar", b"changed");
    let error = write_export(&plan, &profile, &root, &destination, true).unwrap_err();
    assert!(error.contains("Preview again"), "{error}");
    assert_eq!(fs::read(&destination).unwrap(), original);
}

#[test]
fn review_rejects_more_declared_bytes_than_the_archive_limit() {
    let block = vec![0u8; 9 * 1024 * 1024];
    let bytes = review_bytes(
        &[
            ("game/mods/a.jar", &block[..]),
            ("game/mods/b.jar", &block[..]),
        ],
        PersonalData::default(),
    );
    // The stored archive stays small because both members compress well.
    assert!((bytes.len() as u64) < MAX_ARCHIVE);
    let error = review_export(&bytes).unwrap_err();
    assert!(error.contains("16 MiB"), "{error}");
}

#[test]
fn review_rejects_conflicting_archive_paths() {
    let bytes = review_bytes(
        &[
            ("game/mods/tree", b"x".as_slice()),
            ("game/mods/tree/child.jar", b"y".as_slice()),
        ],
        PersonalData::default(),
    );
    let error = review_export(&bytes).unwrap_err();
    assert!(error.contains("conflicting"), "{error}");

    let bytes = review_bytes(
        &[
            ("game/mods/Lib/a.jar", b"a".as_slice()),
            ("game/mods/lib/b.jar", b"b".as_slice()),
        ],
        PersonalData::default(),
    );
    assert!(review_export(&bytes).is_err());
}

#[test]
fn review_rejects_files_that_contradict_the_opt_in_flags() {
    let path = "game/saves/world/level.dat";
    let bytes = review_bytes(&[(path, b"world".as_slice())], PersonalData::default());
    let error = review_export(&bytes).unwrap_err();
    assert!(error.contains("inclusion policy"), "{error}");
    let selected = PersonalData {
        saves: true,
        ..PersonalData::default()
    };
    assert!(review_export(&review_bytes(&[(path, b"world".as_slice())], selected)).is_ok());
}

// macOS APFS rejects member names that are not valid UTF-8 with EILSEQ, so a
// fixture built from raw 0xFF/0xFE bytes only exists on filesystems that
// permit arbitrary bytes. Keep the assertion; gate the platform.
#[cfg(target_os = "linux")]
#[test]
fn distinct_undecodable_names_are_both_reported() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    let mods = root.join("game/mods");
    fs::create_dir_all(&mods).unwrap();
    for byte in [0xffu8, 0xfe] {
        fs::write(mods.join(OsString::from_vec(vec![b'x', byte])), b"invalid").unwrap();
    }
    let plan = plan_export(&root, &profile(), PersonalData::default()).unwrap();
    // Both render as the same lossy string but remain distinct omissions.
    assert_eq!(plan.omitted().count(), 2);
}

#[test]
fn review_rejects_malformed_archives() {
    assert!(review_export(b"not a zip").is_err());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(EXPORT_MANIFEST, SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"{}").unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert!(review_export(&bytes).is_err());
}

#[cfg(windows)]
#[test]
fn windows_entries_decodes_utf16_on_misaligned_subslice() {
    // Build one valid, non-overlapping directory record by hand.
    // The filename begins at byte 68, immediately after the header.
    let mut record = vec![0u8; 72 + 2];
    // file_name_length = 2 at offset 60.
    record[60..64].copy_from_slice(&2u32.to_le_bytes());
    record[68] = 0x78;
    record[69] = 0x00;

    // Choose the offset based on the allocation's actual address.
    let mut storage = vec![0u8; record.len() + 1];
    let start = usize::from((storage.as_ptr() as usize).is_multiple_of(2));
    storage[start..start + record.len()].copy_from_slice(&record);
    let buffer = &storage[start..start + record.len()];
    assert_eq!(
        buffer.as_ptr() as usize % 2,
        1,
        "subslice must be misaligned"
    );
    assert_eq!(buffer.len(), record.len());

    let (entries, exceeded) = windows::entries(buffer, 10).unwrap();
    assert!(!exceeded);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, OsString::from("x"));
}

#[test]
fn nested_scans_charge_pending_siblings_before_descending() {
    let temp = tempfile::tempdir().unwrap();
    write(temp.path(), "a/first", b"a");
    write(temp.path(), "z", b"z");
    let root = SourceDir::open_root(temp.path()).unwrap();
    let mut scan = Scan {
        personal: PersonalData::default(),
        entries: Vec::new(),
        scanned: MAX_SCANNED - 2,
        overflow: false,
    };
    scan.walk(&root, "", 0).unwrap();
    assert!(scan.overflow);
    assert_eq!(scan.scanned, MAX_SCANNED);
    assert!(scan.entries.is_empty());
}

#[test]
fn hard_links_cannot_expose_an_unselected_file() {
    let temp = instance();
    let root = temp.path().join("instance");
    let linked = root.join("game/mods/linked.jar");
    fs::hard_link(root.join("game/saves/world/level.dat"), &linked).unwrap();
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert!(plan
        .omitted()
        .any(|entry| entry.path == "game/mods/linked.jar" && entry.reason == Reason::LinkedEntry));
    // Recheck at write time even when the file's bytes have not changed.
    fs::hard_link(root.join("game/mods/alpha.jar"), root.join("alias")).unwrap();
    let destination = temp.path().join("export.zip");
    assert!(write_export(&plan, &profile, &root, &destination, false).is_err());
    assert!(!destination.exists());
}

#[test]
fn opting_in_never_includes_receipts_or_staged_installs() {
    let personal = PersonalData {
        saves: true,
        screenshots: true,
        options: true,
        config: true,
        resource_packs: true,
    };
    for path in [
        "game/mods/.carbon-content-install-test.stage",
        "game/config/.carbon-staging/partial.json",
        "game/options.txt/unexpected",
        "game/launcher_accounts.json",
        "game/backups/world.zip",
        crate::overrides::OVERRIDES_RECEIPT,
    ] {
        assert_ne!(classify(path, personal).0, Decision::Included, "{path}");
        let bytes = review_bytes(&[(path, b"private")], personal);
        assert!(review_export(&bytes).is_err(), "{path}");
    }
}

#[cfg(windows)]
#[test]
fn a_renamed_parent_cannot_be_replaced_with_an_ordinary_directory() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "original.jar", b"original");
    let held = SourceDir::open_root(&root).unwrap();
    fs::rename(&root, temp.path().join("moved")).unwrap();
    write(&root, "original.jar", b"replacement");
    assert_eq!(
        held.open_file(OsStr::new("original.jar")).unwrap_err(),
        Reason::LinkedEntry
    );
}

#[test]
fn output_cannot_reenter_the_instance_through_an_alias() {
    let temp = instance();
    let root = temp.path().join("instance");
    let alias = temp.path().join("alias");
    assert!(link_dir(&root.join("game"), &alias));
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let destination = alias.join("shaderpacks/pack.zip");
    let error = write_export(&plan, &profile, &root, &destination, true).unwrap_err();
    assert!(error.contains("outside the instance"), "{error}");
    assert_eq!(fs::read(destination).unwrap(), b"shader");
}

#[test]
fn path_like_profile_metadata_is_not_portable() {
    let temp = instance();
    let root = temp.path().join("instance");
    let mut profile = profile();
    for name in [
        "/home/private",
        r"C:\Users\private",
        r"\\server\share",
        "D:private",
        "../private",
    ] {
        profile.name = name.into();
        let error = plan_export(&root, &profile, PersonalData::default()).unwrap_err();
        assert!(!error.contains(name));
    }
    let mut projected = plan_profile();
    projected.loader = Some("fabric-loader /home/private".into());
    assert!(projected.validate().is_err());
}
