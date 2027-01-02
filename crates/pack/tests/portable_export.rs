//! End-to-end checks for the portable export plan, writer and reader.
use carbon_compat::LoaderSpec;
use carbon_pack::portable_export::{
    plan_export, review_export_file, write_export, Decision, PersonalData, Reason,
};
use carbon_profiles::{ImportedPack, Profile, VanillaVersion};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use uuid::Uuid;
use zip::ZipArchive;

fn profile() -> Profile {
    Profile {
        icon_id: Some("CANARY-ICON".into()),
        imported_pack: Some(ImportedPack {
            name: "Synthetic".into(),
            loader: Some(LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10").unwrap()),
            pending_files: 0,
        }),
        server_address: Some(carbon_profiles::ServerAddress::parse("private.invalid").unwrap()),
        id: Uuid::new_v4(),
        name: "Synthetic".into(),
        version: VanillaVersion::Release1_21_1,
        memory_mib: 2048,
        window_width: 1280,
        window_height: 720,
    }
}

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("instance");
    write(&root, "game/mods/fabric-api.jar", b"mod-bytes");
    write(&root, "game/config/client.json", b"CANARY-CONFIG");
    write(&root, "game/saves/world/level.dat", b"CANARY-SAVE");
    write(&root, "game/screenshots/shot.png", b"shot");
    write(&root, "game/logs/latest.log", b"CANARY-TOKEN");
    write(&root, "game/launcher_accounts.json", b"CANARY-ACCOUNT");
    write(&root, "pack.sha256", b"receipt");
    temp
}

#[test]
fn preview_equals_write_and_round_trips() {
    let temp = fixture();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);

    let destination = temp.path().join("portable.zip");
    let outcome = write_export(&plan, &profile, &root, &destination, false).unwrap();
    assert_eq!(outcome.digest, plan.digest);
    assert_eq!(outcome.entries, plan.included().count() + 1);

    let review = review_export_file(&destination).unwrap();
    let mut expected: Vec<String> = plan.included().map(|entry| entry.path.clone()).collect();
    expected.sort();
    assert_eq!(review.files, expected);
    assert_eq!(review.files, vec!["game/mods/fabric-api.jar".to_owned()]);
    assert_eq!(review.personal_data, PersonalData::default());
    assert_eq!(review.name, "Synthetic");

    // The archive contains exactly the previewed bytes.
    let bytes = fs::read(&destination).unwrap();
    let mut zip = ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut data = Vec::new();
    {
        let mut member = zip.by_name("game/mods/fabric-api.jar").unwrap();
        std::io::Read::read_to_end(&mut member, &mut data).unwrap();
    }
    assert_eq!(
        hex::encode(Sha256::digest(&data)),
        plan.included().next().unwrap().sha256.clone().unwrap()
    );

    // Personal data, diagnostics and account metadata never leave the machine.
    let mut text = String::new();
    for index in 0..zip.len() {
        let mut member = zip.by_index(index).unwrap();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut member, &mut data).unwrap();
        text.push_str(&String::from_utf8_lossy(&data));
    }
    assert!(!text.contains("CANARY"));
    assert!(!text.contains("private.invalid"));
    assert!(!text.contains(&profile.id.to_string()));
    assert!(!text.contains("launcher_accounts"));
    assert!(!text.contains(root.to_string_lossy().as_ref()));
}

#[test]
fn personal_data_appears_only_when_selected() {
    let temp = fixture();
    let root = temp.path().join("instance");
    let profile = profile();
    let selected = PersonalData {
        saves: true,
        screenshots: true,
        ..PersonalData::default()
    };
    let plan = plan_export(&root, &profile, selected).unwrap();
    let destination = temp.path().join("personal.zip");
    write_export(&plan, &profile, &root, &destination, false).unwrap();
    let review = review_export_file(&destination).unwrap();
    assert!(review.files.contains(&"game/saves/world/level.dat".into()));
    assert!(review.files.contains(&"game/screenshots/shot.png".into()));
    assert!(!review.files.iter().any(|path| path.contains("config")));

    let config = plan
        .entries
        .iter()
        .find(|entry| entry.path == "game/config/client.json")
        .unwrap();
    assert_eq!(config.decision, Decision::Excluded);
    assert!(matches!(config.reason, Reason::PersonalDataNotSelected(_)));
}

#[test]
fn deterministic_plans_and_archives() {
    let temp = fixture();
    let root = temp.path().join("instance");
    let profile = profile();
    let a = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let b = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert_eq!(a.digest, b.digest);
    assert_eq!(a.manifest, b.manifest);
    assert_eq!(a.entries, b.entries);

    let first = temp.path().join("a.zip");
    let second = temp.path().join("b.zip");
    write_export(&a, &profile, &root, &first, false).unwrap();
    write_export(&b, &profile, &root, &second, false).unwrap();
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
}

#[test]
fn a_changed_source_requires_a_new_preview() {
    let temp = fixture();
    let root = temp.path().join("instance");
    let profile = profile();
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    write(&root, "game/mods/fabric-api.jar", b"modified");
    let destination = temp.path().join("portable.zip");
    let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("preview"), "{error}");
    assert!(!destination.exists());
}

#[test]
fn imported_profile_has_distinct_reference_and_portable_exports() {
    use carbon_pack::{export, import_reviewed, review_file};
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("synthetic.mrpack");
    let mut zip = ZipWriter::new(fs::File::create(&source).unwrap());
    zip.start_file("modrinth.index.json", SimpleFileOptions::default())
        .unwrap();
    let mut index: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/pack-index.json")).unwrap();
    index["dependencies"]["fabric-loader"] = "0.16.10".into();
    zip.write_all(index.to_string().as_bytes()).unwrap();
    zip.finish().unwrap();
    let review = review_file(&source).unwrap();
    let library = temp.path().join("library");
    let profile = import_reviewed(&library, &source, &review.sha256, review.import_id).unwrap();
    let root = library.join("instances-v1").join(profile.id.to_string());
    write(&root, "game/mods/local.jar", b"local");

    let reference = temp.path().join("references.mrpack");
    let options = export::ExportOptions::default();
    let review = export::review_export(&library, profile.id, &options).unwrap();
    let outcome =
        export::export_reviewed(&library, profile.id, &options, &review, &reference).unwrap();
    assert_eq!((outcome.artifact_refs, outcome.entries), (1, 1));
    assert!(review_export_file(&reference).is_err());

    let portable = temp.path().join("portable.zip");
    let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
    assert!(plan
        .excluded()
        .any(|entry| entry.path == carbon_pack::overrides::OVERRIDES_RECEIPT));
    write_export(&plan, &profile, &root, &portable, false).unwrap();
    let portable = review_export_file(&portable).unwrap();
    assert_eq!(portable.files, ["game/mods/local.jar"]);
    assert_eq!(portable.loader, review.loader);
    assert_eq!(portable.loader.as_deref(), Some("fabric-loader 0.16.10"));
}

#[test]
fn a_personal_export_cannot_become_default_content_on_the_next_export() {
    let temp = fixture();
    let root = temp.path().join("instance");
    let profile = profile();
    let shaders = root.join("game/shaderpacks");
    fs::create_dir(&shaders).unwrap();
    let personal = plan_export(
        &root,
        &profile,
        PersonalData {
            saves: true,
            ..PersonalData::default()
        },
    )
    .unwrap();
    assert!(personal
        .included()
        .any(|entry| entry.path == "game/saves/world/level.dat"));
    let destination = shaders.join("personal.zip");
    let error = write_export(&personal, &profile, &root, &destination, false).unwrap_err();
    assert!(error.contains("outside the instance"), "{error}");
    assert_eq!(fs::read_dir(&shaders).unwrap().count(), 0);
    let save = root.join("game/saves/world/level.dat");
    assert!(write_export(&personal, &profile, &root, &save, true).is_err());
    assert_eq!(fs::read(save).unwrap(), b"CANARY-SAVE");

    let defaults = plan_export(&root, &profile, PersonalData::default()).unwrap();
    let shared = temp.path().join("shared.zip");
    write_export(&defaults, &profile, &root, &shared, false).unwrap();
    assert_eq!(
        review_export_file(&shared).unwrap().files,
        ["game/mods/fabric-api.jar"]
    );
}
