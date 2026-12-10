use super::*;
use serde_json::{json, Value};
use std::{fs, process::Command};

fn create(name: &str) -> Value {
    json!({"kind":"create", "name":name, "version":"26.3", "memoryMiB":2048, "windowWidth":1280, "windowHeight":720})
}

#[test]
fn server_address_parses_only_supported_host_and_port_forms() {
    for (input, expected) in [
        (" Play.Example.org:25565 ", "play.example.org:25565"),
        ("localhost", "localhost"),
        ("play.Example.ORG.", "play.example.org."),
        ("192.0.2.40", "192.0.2.40"),
        ("192.0.2.40:65535", "192.0.2.40:65535"),
        ("[2001:0DB8:0000:0000::3]:025565", "[2001:db8::3]:25565"),
        ("[::1]", "[::1]"),
    ] {
        let address = ServerAddress::parse(input).unwrap();
        assert_eq!(address.as_str(), expected);
        assert_eq!(serde_json::to_value(address).unwrap(), expected);
    }
    for input in [
        "",
        "https://server.example",
        "server.example/path",
        "example.net?query",
        "example.net#world",
        "user@server.example",
        "a..example",
        "-a.example",
        "server_example",
        "1.2.3.999",
        "server.example:65536",
        "server.example:0",
        "server.example:",
        "server.example:+80",
        "2001:db8::1",
        "[::1]junk",
        "[fe80::1%eth0]",
        "server\n.example",
        "\tserver.example",
        "ｅxample.org",
    ] {
        assert!(ServerAddress::parse(input).is_err(), "{input:?}");
    }
    assert!(ServerAddress::parse(&format!("{}.example", "a".repeat(64))).is_err());
    assert!(ServerAddress::parse_optional(" ").unwrap().is_none());
}

#[test]
fn server_binding_updates_only_one_instance_and_preserves_old_profiles_and_imports() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (first, save) = existing_player_files(root);
    let first = first[0].clone();
    assert!(!fs::read_to_string(root.join("personal/profiles.json"))
        .unwrap()
        .contains("serverAddress"));
    assert_eq!(
        server_profile(root, first.id)
            .unwrap()
            .server_join_readiness(),
        ServerJoinReadiness::NoServer
    );
    let index = root.join("personal/profiles.json");
    let before = fs::read(&index).unwrap();
    let no_change = set_server_address(root, first.id, None, None).unwrap();
    assert_eq!(no_change.message(), "No server address changes.");
    assert_eq!(fs::read(&index).unwrap(), before);
    let second = apply(root, create("Other profile")).unwrap().remove(1);
    let address = ServerAddress::parse("test.example:25565").unwrap();
    let other_address = ServerAddress::parse("[2001:db8::1]").unwrap();
    set_server_address(root, first.id, None, Some(address.clone())).unwrap();
    set_server_address(root, second.id, None, Some(other_address.clone())).unwrap();
    assert!(set_server_address(root, first.id, None, None).is_err());

    let mut edited = first.clone();
    edited.memory_mib = 4096;
    let saved = change(root, ProfileAction::Edit(edited)).unwrap().remove(0);
    assert_eq!(saved.server_address.as_ref(), Some(&address));
    assert_eq!(saved.memory_mib, 4096);
    let clone = change(
        root,
        ProfileAction::Clone {
            id: first.id,
            name: "Independent".into(),
        },
    )
    .unwrap()
    .pop()
    .unwrap();
    assert!(clone.server_address.is_none());
    assert_eq!(
        saved.server_join_readiness(),
        ServerJoinReadiness::ProtectedLaunchUnavailable
    );

    let imported = import_instance(
        root,
        Uuid::new_v4(),
        VanillaVersion::Release1_21_1,
        review_pack(),
        |stage| {
            fs::create_dir(stage.join("game")).unwrap();
            fs::write(stage.join("game/sample.txt"), b"pack canary").unwrap();
            Ok(())
        },
    )
    .unwrap();
    assert!(imported.server_address.is_none());
    let updated = set_server_address(root, imported.id, None, Some(address.clone())).unwrap();
    assert_eq!(updated.message(), "Server address saved.");
    let bound = updated.profile;
    assert_eq!(
        bound.server_join_readiness(),
        ServerJoinReadiness::UnqualifiedPack
    );
    let retried = import_instance(root, imported.id, imported.version, review_pack(), |_| {
        panic!("repeat import should be read-only")
    })
    .unwrap();
    assert_eq!(retried, bound);
    assert_eq!(retried.version, VanillaVersion::Release1_21_1);
    assert_eq!(retried.imported_pack, Some(review_pack()));
    assert!(change(
        root,
        ProfileAction::Clone {
            id: imported.id,
            name: "Do not clone".into()
        }
    )
    .is_err());
    assert_eq!(
        fs::read(
            root.join("instances-v1")
                .join(imported.id.to_string())
                .join("game/sample.txt")
        )
        .unwrap(),
        b"pack canary"
    );

    let updated = set_server_address(root, first.id, Some(&address), None).unwrap();
    assert_eq!(updated.message(), "Server address removed.");
    let cleared = updated.profile;
    assert!(cleared.server_address.is_none());
    assert_eq!(cleared.memory_mib, 4096);
    assert_eq!(
        server_profile(root, second.id).unwrap().server_address,
        Some(other_address)
    );
    assert_eq!(
        server_profile(root, imported.id).unwrap().server_address,
        Some(address)
    );
    assert_eq!(fs::read(save).unwrap(), b"player's save");
}

#[test]
fn comparison_roots_start_identically_and_existing_profiles_are_preserved() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    for root in [first.path(), second.path()] {
        seed_review_library(root, true).unwrap();
    }
    let profiles = list(first.path()).unwrap();
    assert_eq!(profiles.len(), 100);
    assert_eq!(profiles, list(second.path()).unwrap());
    let updated = apply(first.path(), create("My instance")).unwrap();
    seed_review_library(first.path(), false).unwrap();
    assert_eq!(updated, list(first.path()).unwrap());
    assert_eq!(profiles, list(second.path()).unwrap());
}

#[test]
fn a_native_editor_cannot_overwrite_a_newer_saved_revision() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let opened = apply(root, create("Forest")).unwrap().remove(0);
    let mut newer = opened.clone();
    newer.memory_mib = 4096;
    change_if_current(root, ProfileAction::Edit(newer.clone()), Some(&opened)).unwrap();
    assert!(change_if_current(root, ProfileAction::Edit(opened.clone()), Some(&opened)).is_err());
    assert_eq!(list(root).unwrap(), vec![newer]);
}

#[test]
fn java_selection_survives_reopen_and_clones_independently() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let first = apply(root, create("Forest")).unwrap().remove(0);
    assert_eq!(java_choice(root, first.id).unwrap(), (first.version, None));
    let custom = JavaChoice::Directory(root.join("my-java"));
    select_java(root, first.id, first.version, custom.clone()).unwrap();
    let cloned = apply(root, json!({"kind":"clone","id":first.id,"name":"Second"}))
        .unwrap()
        .remove(1);
    assert_eq!(
        java_choice(root, cloned.id).unwrap().1,
        Some(custom.clone())
    );
    select_java(root, cloned.id, cloned.version, JavaChoice::Managed).unwrap();
    assert_eq!(java_choice(root, first.id).unwrap().1, Some(custom));
    assert!(select_java(
        root,
        first.id,
        VanillaVersion::Release1_20_4,
        JavaChoice::Managed
    )
    .is_err());
    let index = fs::read_to_string(root.join("personal/profiles.json")).unwrap();
    assert!(!index.contains("my-java"));
}

fn apply(root: &Path, json: Value) -> Result<Vec<Profile>, String> {
    change(
        root,
        serde_json::from_value(json).map_err(|e| e.to_string())?,
    )
}

#[test]
fn creates_edits_and_clones_without_sharing_settings_or_using_names_as_paths() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    assert!(list(&root).unwrap().is_empty());
    let first = apply(&root, create("  自分 ../世界  ")).unwrap().remove(0);
    assert_eq!(first.name, "自分 ../世界");
    let sibling = apply(&root, json!({"kind":"clone","id":first.id,"name":"Copy"}))
        .unwrap()
        .remove(1);
    assert_ne!(sibling.id, first.id);
    let mut edit = serde_json::to_value(&sibling).unwrap();
    edit["kind"] = json!("edit");
    edit["name"] = json!("Renamed");
    edit["memoryMiB"] = json!(3072);
    edit["windowHeight"] = json!(1080);
    edit["version"] = json!("1.20.4");
    let updated = apply(&root, edit).unwrap();
    assert_eq!(updated[0], first);
    assert_eq!(updated[1].id, sibling.id);
    assert_eq!(updated[1].name, "Renamed");
    assert_eq!(updated[1].memory_mib, 3072);
    assert_eq!(updated[1].window_height, 1080);
    assert_eq!(list(&root).unwrap(), updated);
    assert!(!temp.path().join("世界").exists());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert_eq!(fs::read_dir(root.join("personal")).unwrap().count(), 3);
}

#[test]
fn metadata_clone_leaves_personal_and_shared_files_in_their_original_locations() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (profiles, save) = existing_player_files(root);
    let original = &profiles[0];
    let instances = root.join("instances-v1");
    let instance = instances.join(original.id.to_string());
    let canaries = [
        (save, b"world bytes".as_slice()),
        (
            instance.join("game/options.txt"),
            b"options bytes".as_slice(),
        ),
        (
            instance.join("game/resourcepacks/sample.zip"),
            b"pack bytes".as_slice(),
        ),
        (
            instance.join("content/version.json"),
            b"prepared bytes".as_slice(),
        ),
        (
            root.join("game-files-v1/objects/object"),
            b"shared bytes".as_slice(),
        ),
    ];
    for (path, bytes) in &canaries {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    select_java(root, original.id, original.version, JavaChoice::Managed).unwrap();

    let mut reopened = change_if_current(
        root,
        ProfileAction::Clone {
            id: original.id,
            name: "Independent copy".into(),
        },
        Some(original),
    )
    .unwrap();
    let clone = reopened.pop().unwrap();
    assert_eq!(reopened, profiles);
    assert_ne!(clone.id, original.id);
    assert_eq!(clone.name, "Independent copy");
    assert_eq!(clone.version, original.version);
    assert_eq!(clone.memory_mib, original.memory_mib);
    assert_eq!(clone.window_width, original.window_width);
    assert_eq!(clone.window_height, original.window_height);
    assert_eq!(
        java_choice(root, clone.id).unwrap().1,
        Some(JavaChoice::Managed)
    );
    assert!(!instances.join(clone.id.to_string()).exists());
    assert_eq!(
        fs::read_dir(root.join("game-files-v1/objects"))
            .unwrap()
            .count(),
        1
    );
    for (path, bytes) in &canaries {
        assert_eq!(fs::read(path).unwrap(), *bytes);
    }
}

#[test]
fn invalid_fields_names_options_and_unknown_ids_preserve_the_last_index() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let profiles = apply(root, create("Keep")).unwrap();
    let path = root.join("personal/profiles.json");
    let original = fs::read(&path).unwrap();
    for (field, value) in [
        ("memoryMiB", json!(511)),
        ("memoryMiB", json!(16385)),
        ("windowWidth", json!(319)),
        ("windowWidth", json!(7681)),
        ("windowHeight", json!(239)),
        ("windowHeight", json!(4321)),
        ("name", json!("  ")),
        ("name", json!("A\nB")),
        ("name", json!("x\u{202e}y")),
        ("name", json!("日".repeat(81))),
        ("version", json!("latest")),
        ("jvmArgs", json!("-Xmx2G")),
        ("path", json!("chosen-folder")),
        ("id", json!(profiles[0].id)),
    ] {
        let mut action = create("Try");
        action[field] = value;
        assert!(apply(root, action).is_err(), "{field}");
    }
    assert!(apply(
        root,
        json!({"kind":"clone","id":Uuid::new_v4(),"name":"Copy"})
    )
    .is_err());
    assert!(apply(root, json!({"kind":"clone","id":profiles[0].id,"name":" "})).is_err());
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn pinned_choices_and_inclusive_setting_limits_round_trip() {
    let temp = tempfile::tempdir().unwrap();
    for (i, version) in ["26.3", "1.21.1", "1.20.4", "1.20.1", "24w14a"]
        .iter()
        .enumerate()
    {
        let mut action = create("Vanilla");
        action["version"] = json!(version);
        let (memory, width, height) = if i % 2 == 0 {
            (512, 320, 240)
        } else {
            (16384, 7680, 4320)
        };
        action["memoryMiB"] = json!(memory);
        action["windowWidth"] = json!(width);
        action["windowHeight"] = json!(height);
        let result = apply(temp.path(), action).unwrap();
        let wire = serde_json::to_value(&result[i]).unwrap();
        assert_eq!(wire["version"], json!(version));
        assert_eq!(wire["memoryMiB"], json!(memory));
        assert_eq!(wire["windowWidth"], json!(width));
        assert_eq!(wire["windowHeight"], json!(height));
    }
}

#[test]
fn missing_invalid_or_unknown_metadata_is_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let profiles = apply(root, create("Original")).unwrap();
    let path = root.join("personal/profiles.json");
    for data in [
        b"incomplete".to_vec(),
        serde_json::to_vec(&json!({"version":2,"profiles":profiles})).unwrap(),
        serde_json::to_vec(&json!({"version":1,"profiles":[profiles[0],profiles[0]]})).unwrap(),
    ] {
        fs::write(&path, &data).unwrap();
        assert!(apply(root, create("Another")).is_err());
        assert_eq!(fs::read(&path).unwrap(), data);
    }
    fs::remove_file(&path).unwrap();
    assert!(list(root).is_err());
    assert!(!path.exists());
}

#[test]
fn interrupted_write_or_blocked_staging_preserves_valid_profiles() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let first = apply(root, create("Original")).unwrap();
    let scratch = root.join("personal/profiles.next");
    fs::write(&scratch, b"partial").unwrap();
    assert_eq!(list(root).unwrap(), first);
    assert_eq!(apply(root, create("Second")).unwrap().len(), 2);
    assert!(!scratch.exists());
    fs::create_dir(&scratch).unwrap();
    assert!(apply(root, create("Third")).is_err());
    assert_eq!(list(root).unwrap().len(), 2);
    assert!(scratch.is_dir());
}

#[test]
fn process_create_helper() {
    let Some(root) = std::env::var_os("CARBON_PROFILE_TEST_LIBRARY") else {
        return;
    };
    apply(Path::new(&root), create("Concurrent")).unwrap();
}

#[test]
fn separate_processes_serialize_first_use_and_keep_every_created_profile() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("new");
    let workers: Vec<_> = (0..4)
        .map(|_| {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::process_create_helper"])
                .env("CARBON_PROFILE_TEST_LIBRARY", &root)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut worker in workers {
        assert!(worker.wait().unwrap().success());
    }
    let result = list(&root).unwrap();
    assert_eq!(result.len(), 4);
    assert_eq!(result.iter().map(|p| p.id).collect::<HashSet<_>>().len(), 4);
}

#[cfg(unix)]
#[test]
fn linked_personal_directory_is_refused_and_existing_files_are_preserved() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let marker = other.path().join("keep");
    fs::write(&marker, b"independent").unwrap();
    symlink(other.path(), temp.path().join("personal")).unwrap();
    assert!(apply(temp.path(), create("Sample")).is_err());
    assert_eq!(fs::read(marker).unwrap(), b"independent");
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 1);
}

fn review_pack() -> ImportedPack {
    ImportedPack {
        name: "Reviewed pack".into(),
        loader: Some(LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10").unwrap()),
        pending_files: 2,
    }
}

#[test]
fn create_instance_publishes_the_complete_record_and_keeps_pack_import_defaults() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = Uuid::new_v4();
    let address = ServerAddress::parse("play.example.org").unwrap();
    let record = NewProfile::new("  Migrated world  ", VanillaVersion::Release1_20_4)
        .with_id(id)
        .with_memory(6144)
        .with_window(1920, 1080)
        .with_server_address(Some(address.clone()));
    let created = create_instance(root, record, |stage| {
        fs::create_dir(stage.join("game")).unwrap();
        fs::write(stage.join("game/level.dat"), b"migrated").unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(created.id, id);
    assert_eq!(created.name, "Migrated world");
    assert_eq!(created.version, VanillaVersion::Release1_20_4);
    assert_eq!(
        (
            created.memory_mib,
            created.window_width,
            created.window_height
        ),
        (6144, 1920, 1080)
    );
    assert_eq!(created.server_address, Some(address));
    assert_eq!(created.icon_id, None);
    assert_eq!(created.imported_pack, None);
    assert_eq!(list(root).unwrap(), vec![created.clone()]);
    assert_eq!(
        fs::read(
            root.join("instances-v1")
                .join(id.to_string())
                .join("game/level.dat")
        )
        .unwrap(),
        b"migrated"
    );
    assert!(!root.join("personal/pack-import.json").exists());
    assert!(create_instance(
        root,
        NewProfile::new("Duplicate", VanillaVersion::Release26_3).with_id(id),
        |_| panic!("a refused identity must not write content"),
    )
    .is_err());
    assert_eq!(list(root).unwrap(), vec![created.clone()]);

    // The pack importer keeps its historical defaults and pack-derived name.
    let imported = import_instance(
        root,
        Uuid::new_v4(),
        VanillaVersion::Release1_21_1,
        review_pack(),
        |stage| {
            fs::create_dir(stage.join("game")).unwrap();
            fs::write(stage.join("game/sample.txt"), b"pack canary").unwrap();
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(imported.name, review_pack().name);
    assert_eq!(imported.imported_pack, Some(review_pack()));
    assert_eq!(imported.server_address, None);
    assert_eq!(
        (
            imported.memory_mib,
            imported.window_width,
            imported.window_height
        ),
        (2048, 1280, 720)
    );
    assert_eq!(list(root).unwrap(), vec![created, imported]);
}

#[test]
fn create_instance_refuses_invalid_records_before_writing_content() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for record in [
        NewProfile::new("Forest", VanillaVersion::Release26_3).with_memory(0),
        NewProfile::new("", VanillaVersion::Release26_3),
        NewProfile::new("For\u{202e}est", VanillaVersion::Release26_3),
    ] {
        assert!(create_instance(root, record, |_| panic!(
            "invalid records must not write content"
        ))
        .is_err());
    }
    assert!(list(root).unwrap().is_empty());
    assert!(!root.join("instances-v1").exists());
}

#[test]
fn process_import_interruption_helper() {
    let Some(root) = std::env::var_os("CARBON_PROFILE_TEST_IMPORT_ROOT") else {
        return;
    };
    let root = Path::new(&root);
    let boundary = std::env::var("CARBON_PROFILE_TEST_IMPORT_BOUNDARY").unwrap();
    let import = import_instance(
        root,
        Uuid::new_v4(),
        VanillaVersion::Release26_3,
        review_pack(),
        |stage| {
            fs::create_dir(stage.join("game")).unwrap();
            fs::write(stage.join("game/sample.txt"), b"imported bytes").unwrap();
            if boundary == "before-rename" {
                // Exit without unwinding or closing the library lock cleanly.
                std::process::exit(41);
            }
            assert_eq!(boundary, "after-rename");
            // The real import will rename complete contents, then hit the blocked index write.
            fs::create_dir(root.join("personal/profiles.next")).unwrap();
            Ok(())
        },
    );
    assert!(import.unwrap_err().contains("Pack files were copied"));
    std::process::exit(42);
}

fn leave_import_at_boundary(root: &Path, boundary: &str, code: i32) -> Profile {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::process_import_interruption_helper"])
        .env("CARBON_PROFILE_TEST_IMPORT_ROOT", root)
        .env("CARBON_PROFILE_TEST_IMPORT_BOUNDARY", boundary)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(code));
    let bytes = fs::read(root.join("personal/pack-import.json")).unwrap();
    let marker: Value = serde_json::from_slice(&bytes).unwrap();
    serde_json::from_value(marker["profile"].clone()).unwrap()
}

fn existing_player_files(root: &Path) -> (Vec<Profile>, PathBuf) {
    let existing = apply(root, create("Personal world")).unwrap();
    let save = root
        .join("instances-v1")
        .join(existing[0].id.to_string())
        .join("game/saves/My world/level.dat");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&save, b"player's save").unwrap();
    (existing, save)
}

#[test]
fn crash_before_import_rename_discards_the_partial_stage_and_preserves_saves() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (existing, save) = existing_player_files(root);
    let interrupted = leave_import_at_boundary(root, "before-rename", 41);
    let instances = root.join("instances-v1");
    let stage = instances.join(format!(".pack-{}", interrupted.id));
    let destination = instances.join(interrupted.id.to_string());
    assert!(stage.join("game/sample.txt").is_file());
    assert!(!destination.exists());

    assert_eq!(list(root).unwrap(), existing);
    assert!(!stage.exists());
    assert!(!destination.exists());
    assert!(fs::read(root.join("personal/pack-import.json")).is_err());
    assert_eq!(fs::read(save).unwrap(), b"player's save");
}

#[test]
fn crash_after_import_rename_recovers_the_same_profile_when_the_index_can_be_saved() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (mut existing, save) = existing_player_files(root);
    let interrupted = leave_import_at_boundary(root, "after-rename", 42);
    let destination = root.join("instances-v1").join(interrupted.id.to_string());
    let marker = root.join("personal/pack-import.json");
    assert_eq!(
        fs::read(destination.join("game/sample.txt")).unwrap(),
        b"imported bytes"
    );
    assert!(list(root).unwrap_err().contains("regular profile file"));
    assert!(marker.is_file());
    let journal = fs::read(&marker).unwrap();

    fs::remove_dir(root.join("personal/profiles.next")).unwrap();
    existing.push(interrupted);
    assert_eq!(list(root).unwrap(), existing);
    assert!(!marker.exists());
    // An interruption after the index had already landed is also idempotent.
    fs::write(&marker, journal).unwrap();
    assert_eq!(list(root).unwrap(), existing);
    assert!(!marker.exists());
    assert_eq!(fs::read(save).unwrap(), b"player's save");
    assert_eq!(
        fs::read(destination.join("game/sample.txt")).unwrap(),
        b"imported bytes"
    );
}

#[test]
fn ambiguous_completed_import_is_preserved_for_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let interrupted = leave_import_at_boundary(root, "after-rename", 42);
    let destination = root.join("instances-v1").join(interrupted.id.to_string());
    fs::remove_dir(root.join("personal/profiles.next")).unwrap();
    fs::write(destination.join(".carbon-import-complete"), b"unexpected").unwrap();
    assert!(list(root).unwrap_err().contains("inconsistent contents"));
    assert!(root.join("personal/pack-import.json").is_file());
    assert_eq!(
        fs::read(destination.join("game/sample.txt")).unwrap(),
        b"imported bytes"
    );
}

#[cfg(unix)]
#[test]
fn recovery_refuses_a_link_at_the_staging_path() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = temp.path();
    let interrupted = leave_import_at_boundary(root, "before-rename", 41);
    let stage = root
        .join("instances-v1")
        .join(format!(".pack-{}", interrupted.id));
    fs::remove_dir_all(&stage).unwrap();
    fs::write(outside.path().join("keep"), b"outside data").unwrap();
    symlink(outside.path(), &stage).unwrap();
    assert!(list(root).unwrap_err().contains("Linked directories"));
    assert!(fs::symlink_metadata(stage).unwrap().is_symlink());
    assert_eq!(
        fs::read(outside.path().join("keep")).unwrap(),
        b"outside data"
    );
}

#[test]
fn icon_choices_are_scoped_to_the_selected_instance_and_survive_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = apply(root, create("Forest")).unwrap().remove(0);
    assert!(!serde_json::to_value(&source)
        .unwrap()
        .as_object()
        .unwrap()
        .contains_key("iconId"));
    assert_eq!(icons::displayed(&source).id, "block");
    let mut draft = icons::IconDraft::new(&source);
    let pine = icons::catalog()
        .iter()
        .position(|v| v.id == "pine")
        .unwrap()
        + 1;
    draft.choose(pine);
    assert_eq!(draft.preview().id, "pine");
    assert_eq!(list(root).unwrap()[0].icon_id, None);
    let mut newer = source.clone();
    newer.memory_mib = 4096;
    change(root, ProfileAction::Edit(newer)).unwrap();
    let saved = draft.save(root).unwrap();
    assert_eq!(saved.memory_mib, 4096);
    assert_eq!(icons::displayed(&saved).id, "pine");
    assert!(icons::set_icon(root, source.id, None, Some("crystal")).is_err());
    assert!(icons::set_icon(root, source.id, Some("pine"), Some("../icon")).is_err());
    let mut edited = saved.clone();
    edited.icon_id = Some("ember".into());
    change(root, ProfileAction::Edit(edited)).unwrap();
    let clone = apply(root, json!({"kind":"clone","id":source.id,"name":"Coast"}))
        .unwrap()
        .remove(1);
    assert_eq!(clone.icon_id, saved.icon_id);
    let mut reset = icons::IconDraft::new(&clone);
    reset.choose(0);
    reset.save(root).unwrap();
    let rows = list(root).unwrap();
    assert_eq!(rows[0], saved);
    assert_eq!(rows[1].icon_id, None);
}

#[test]
fn unknown_icon_displays_the_default_and_survives_unrelated_edits_and_reimport() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = Uuid::new_v4();
    let pack = ImportedPack {
        name: "Synthetic pack".into(),
        loader: None,
        pending_files: 0,
    };
    let profile = import_instance(root, id, VanillaVersion::Release26_3, pack.clone(), |_| {
        Ok(())
    })
    .unwrap();
    assert_eq!(icons::displayed(&profile).id, "pack");
    let index = root.join("personal/profiles.json");
    let mut json: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    json["profiles"][0]["iconId"] = json!("future-icon");
    fs::write(&index, serde_json::to_vec(&json).unwrap()).unwrap();
    let mut reopened = list(root).unwrap().remove(0);
    assert_eq!(icons::displayed(&reopened).id, "pack");
    let draft = icons::IconDraft::new(&reopened);
    assert!(!draft.changed());
    assert_eq!(draft.preview().id, "pack");
    reopened.name = "Renamed".into();
    change(root, ProfileAction::Edit(reopened)).unwrap();
    let again = import_instance(root, id, VanillaVersion::Release26_3, pack, |_| {
        panic!("idempotent import")
    })
    .unwrap();
    assert_eq!(again.icon_id.as_deref(), Some("future-icon"));
    let mut reset = icons::IconDraft::new(&again);
    reset.choose(0);
    assert!(reset.changed());
    assert_eq!(reset.save(root).unwrap().icon_id, None);
}

#[test]
fn binding_and_icon_changes_preserve_each_other_and_restore_the_automatic_sprite() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = Uuid::new_v4();
    let pack = ImportedPack {
        name: "Synthetic pack".into(),
        loader: None,
        pending_files: 0,
    };
    let imported =
        import_instance(root, id, VanillaVersion::Release26_3, pack, |_| Ok(())).unwrap();
    let mut picker = icons::IconDraft::new(&imported);
    let address = ServerAddress::parse("play.example.org").unwrap();
    let bound = set_server_address(root, id, None, Some(address.clone()))
        .unwrap()
        .profile;
    assert_eq!(bound.icon_id, None);
    assert_eq!(icons::displayed(&bound).id, "beacon");
    let fox = icons::catalog()
        .iter()
        .position(|icon| icon.id == "fox")
        .unwrap()
        + 1;
    picker.choose(fox);
    let chosen = picker.save(root).unwrap();
    assert_eq!(chosen.server_address.as_ref(), Some(&address));
    assert_eq!(icons::displayed(&chosen).id, "fox");
    let unbound = set_server_address(root, id, Some(&address), None)
        .unwrap()
        .profile;
    assert_eq!(icons::displayed(&unbound).id, "fox");
    let reset = icons::set_icon(root, id, Some("fox"), None).unwrap();
    assert_eq!(icons::displayed(&reset).id, "pack");
    let bound = set_server_address(root, id, None, Some(address.clone()))
        .unwrap()
        .profile;
    assert_eq!(icons::displayed(&bound).id, "beacon");
    let automatic = set_server_address(root, id, Some(&address), None)
        .unwrap()
        .profile;
    assert_eq!(automatic.icon_id, None);
    assert_eq!(icons::displayed(&automatic).id, "pack");
    icons::set_icon(root, id, None, Some("fox")).unwrap();
    let bound = set_server_address(root, id, None, Some(address))
        .unwrap()
        .profile;
    assert_eq!(bound.icon_id.as_deref(), Some("fox"));
}

fn validation_profile() -> Profile {
    Profile {
        icon_id: None,
        imported_pack: None,
        server_address: None,
        id: Uuid::new_v4(),
        name: "Valid survival".into(),
        version: VanillaVersion::Release26_3,
        memory_mib: 2048,
        window_width: 1280,
        window_height: 720,
    }
}

#[test]
fn static_validation_accepts_inclusive_bounds_without_issues() {
    for (memory_mib, window_width, window_height) in [(512, 320, 240), (16384, 7680, 4320)] {
        let mut profile = validation_profile();
        profile.memory_mib = memory_mib;
        profile.window_width = window_width;
        profile.window_height = window_height;
        let result = validation::validate(&profile);
        assert_eq!(result.state, validation::ValidationState::Valid);
        assert!(result.issues.is_empty());
        assert_eq!(result.effective.memory_mib, memory_mib);
        assert_eq!(result.effective.window_width, window_width);
        assert_eq!(result.effective.window_height, window_height);
        assert!(result.effective.memory_bounds.contains("512"));
        assert!(result.effective.memory_bounds.contains("16384"));
        assert_eq!(result.effective.launch_mode, "Offline single player");
    }
}

#[test]
fn static_validation_reports_one_issue_per_out_of_range_field() {
    let mut profile = validation_profile();
    profile.memory_mib = 511;
    profile.window_width = 319;
    profile.window_height = 4321;
    let result = validation::validate(&profile);
    assert_eq!(result.state, validation::ValidationState::Invalid);
    assert_eq!(result.issues.len(), 3);
    let fields: Vec<_> = result.issues.iter().map(|issue| issue.field).collect();
    assert_eq!(
        fields,
        vec![
            validation::SettingField::MemoryMib,
            validation::SettingField::WindowWidth,
            validation::SettingField::WindowHeight,
        ]
    );
    assert!(result.issues.iter().all(|issue| {
        issue.severity == validation::Severity::Error
            && !issue.effective.is_empty()
            && !issue.remediation.is_empty()
    }));
    assert!(result.issues[0].reason.contains("512 to 16384 MiB"));
    assert!(result.issues[1].reason.contains("320 to 7680"));
    assert!(result.issues[2].reason.contains("240 to 4320"));
}

#[test]
fn static_validation_refuses_unsafe_or_unnormalized_names() {
    let long = "x".repeat(81);
    for name in ["Bad\u{202e}Name", "A\nB", "", long.as_str()] {
        let mut profile = validation_profile();
        profile.name = name.into();
        let result = validation::validate(&profile);
        assert_eq!(result.state, validation::ValidationState::Invalid);
        assert_eq!(result.issues.len(), 1);
        assert_eq!(result.issues[0].field, validation::SettingField::Name);
        assert!(!result.issues[0].selected.contains('\u{202e}'));
    }
    let mut spaced = validation_profile();
    spaced.name = " padded ".into();
    let result = validation::validate(&spaced);
    assert_eq!(result.issues[0].field, validation::SettingField::Name);
    assert!(result.issues[0].reason.contains("whitespace"));
}

#[test]
fn static_validation_reports_pack_and_server_constraints_without_a_launch_claim() {
    let mut packed = validation_profile();
    packed.imported_pack = Some(review_pack());
    let result = validation::validate(&packed);
    assert_eq!(result.state, validation::ValidationState::Blocked);
    assert_eq!(result.issues.len(), 1);
    assert_eq!(
        result.issues[0].field,
        validation::SettingField::ImportedPack
    );
    assert_eq!(result.issues[0].severity, validation::Severity::Warning);
    assert!(result.effective.launch_mode.contains("Imported pack"));
    assert!(!result.issues[0].reason.contains("launchable"));

    let mut bound = validation_profile();
    bound.server_address = Some(ServerAddress::parse("play.example.org:25565").unwrap());
    let result = validation::validate(&bound);
    assert_eq!(result.state, validation::ValidationState::Blocked);
    assert_eq!(
        result.issues[0].field,
        validation::SettingField::ServerBinding
    );
    assert!(result.effective.server_bound);
    assert!(!result.issues[0].reason.contains("play.example.org"));
}

#[test]
fn validation_issue_contract_is_camel_case_and_rejects_unknown_fields() {
    let mut profile = validation_profile();
    profile.memory_mib = 1;
    let issue = validation::validate(&profile)
        .issues
        .into_iter()
        .next()
        .unwrap();
    let mut json = serde_json::to_value(&issue).unwrap();
    assert!(json.get("remediation").is_some());
    assert!(json.get("field").is_some());
    json["unexpected"] = json!(true);
    assert!(serde_json::from_value::<validation::SettingIssue>(json).is_err());
}

#[test]
fn legacy_imported_pack_loader_strings_migrate_to_typed_loader_specs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pack = ImportedPack {
        name: "Legacy loader pack".into(),
        loader: Some(LoaderSpec::from_provider("fabric", "0.16.10").unwrap()),
        pending_files: 0,
    };
    import_instance(
        root,
        Uuid::new_v4(),
        VanillaVersion::Release26_3,
        pack,
        |_| Ok(()),
    )
    .unwrap();

    let index = root.join("personal/profiles.json");
    let mut json: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    assert_eq!(
        json["profiles"][0]["importedPack"]["loader"]["family"],
        "fabric-loader"
    );

    json["profiles"][0]["importedPack"]["loader"] = json!("neoforge 21.1.1");
    fs::write(&index, serde_json::to_vec(&json).unwrap()).unwrap();
    let migrated = list(root).unwrap().remove(0);
    let loader = migrated
        .imported_pack
        .as_ref()
        .unwrap()
        .loader
        .as_ref()
        .unwrap();
    assert_eq!(loader.family(), LoaderFamily::NeoForge);
    assert_eq!(loader.version().as_str(), "21.1.1");

    change(root, ProfileAction::Edit(migrated)).unwrap();
    let json: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    let loader = &json["profiles"][0]["importedPack"]["loader"];
    assert!(loader.is_object());
    assert_eq!(loader["family"], "neoforge");
    assert_eq!(loader["version"], "21.1.1");
}
