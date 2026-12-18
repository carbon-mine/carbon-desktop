use crate::plan::{plan as plan_migration, Decision, PlanField, PlanOptions, PlanReason};
use crate::source::{
    case_collision_groups, collect_bounded_names, discover, escape_invalid_utf8, scan_bounded,
    CaseCollision, CategoryCounts, DiscoveryError, GameDirectory, LauncherShape, SourceComponent,
    SourceSettings, WindowSize, MAX_COMPONENT_FIELD_BYTES, MAX_DISPLAY_NAME_BYTES,
    MAX_METADATA_BYTES,
};
use carbon_profiles::{LoaderFamily, VanillaVersion};
use std::{
    collections::hash_map::DefaultHasher,
    ffi::OsString,
    fs,
    hash::{Hash, Hasher},
    path::Path,
    time::SystemTime,
};
use tempfile::TempDir;

const CONFIG: &str = "[General]
ConfigVersion=1.2
InstanceType=OneSix
name=Forest Test
iconKey=default
OverrideMemory=true
MaxMemAlloc=4096
OverrideWindow=true
MinecraftWinWidth=1280
MinecraftWinHeight=720
JoinServerOnLaunchAddress=play.example.test";

const PACK: &str = r#"{
  "formatVersion": 1,
  "components": [
    { "uid": "net.minecraft", "version": "1.20.1" },
    { "uid": "net.fabricmc.fabric-loader", "version": "0.15.11" }
  ]
}"#;

const QUOTED_CONFIG: &str = "[General]
ConfigVersion=1.2
InstanceType=OneSix
name=\"Forest, Test\"
iconKey=default
OverrideMemory=true
MaxMemAlloc=4096
OverrideWindow=true
MinecraftWinWidth=1280
MinecraftWinHeight=720
JoinServerOnLaunchAddress=play.example.test";

const EXPECTED_CATEGORIES: CategoryCounts = CategoryCounts {
    mods: 2,
    config: 2,
    default_configs: 0,
    kubejs: 0,
    resource_packs: 1,
    shader_packs: 0,
    worlds: 2,
    screenshots: 1,
};

#[test]
fn discovers_the_prism_layout() {
    let root = fixture("minecraft");

    let instance = discover(root.path()).unwrap();

    assert_eq!(instance.shape, LauncherShape::Prism);
    assert_eq!(instance.game_directory, GameDirectory::Minecraft);
    assert_eq!(instance.display_name, "Forest Test");
    assert_eq!(instance.version, "1.20.1");
    assert_eq!(instance.components, expected_components());
    assert_eq!(instance.categories, EXPECTED_CATEGORIES);
    assert_eq!(
        instance.mod_files,
        vec!["mods/fabric.jar".to_owned(), "mods/other.jar".to_owned()]
    );
    assert_eq!(
        instance.world_names,
        vec!["Alpha".to_owned(), "Beta".to_owned()]
    );
    assert_eq!(
        instance.settings,
        SourceSettings {
            memory_mib: Some(4096),
            window: Some(WindowSize {
                width: 1280,
                height: 720,
            }),
            launch_maximized: false,
            server_address: Some("play.example.test".to_owned()),
            options_file: true,
        }
    );
}

#[test]
fn discovers_the_multimc_layout_with_identical_content() {
    let prism = fixture("minecraft");
    let multimc = fixture(".minecraft");

    let prism = discover(prism.path()).unwrap();
    let multimc = discover(multimc.path()).unwrap();

    assert_eq!(multimc.shape, LauncherShape::MultiMc);
    assert_eq!(multimc.game_directory, GameDirectory::DotMinecraft);
    assert_eq!(prism.display_name, multimc.display_name);
    assert_eq!(prism.version, multimc.version);
    assert_eq!(prism.components, multimc.components);
    assert_eq!(prism.categories, multimc.categories);
    assert_eq!(prism.settings, multimc.settings);
}

#[test]
fn decodes_a_quoted_instance_name() {
    let root = fixture("minecraft");
    fs::write(root.path().join("instance.cfg"), QUOTED_CONFIG).unwrap();

    let instance = discover(root.path()).unwrap();

    assert_eq!(instance.display_name, "Forest, Test");
}

#[test]
fn decodes_escaped_characters_in_a_quoted_instance_name() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        config_with("name", r#""Forest \"The\" Test""#),
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();

    assert_eq!(instance.display_name, r#"Forest "The" Test"#);
}

#[test]
fn decodes_a_multimc_hash_escape() {
    let root = fixture(".minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        config_with("name", r"Forest \# Test"),
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();

    assert_eq!(instance.display_name, "Forest # Test");
}

#[test]
fn refuses_an_unclosed_quoted_setting() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        config_with("name", r#""Forest Test"#),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataInvalid {
            file: "instance.cfg",
            reason: "a quoted value is not closed",
        })
    );
}

#[test]
fn refuses_a_missing_root() {
    let root = temp_root();

    assert_eq!(
        discover(&root.path().join("absent")),
        Err(DiscoveryError::RootMissing)
    );
}

#[test]
fn refuses_a_root_that_is_not_a_directory() {
    let root = temp_root();
    let file = root.path().join("instance.cfg");
    fs::write(&file, "not a directory").unwrap();

    assert_eq!(discover(&file), Err(DiscoveryError::RootNotDirectory));
}

#[test]
fn records_absent_settings_without_defaulting_them() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        "InstanceType=OneSix\nname=  Forest Test  \n",
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();

    assert_eq!(instance.display_name, "  Forest Test  ");
    assert_eq!(instance.settings.memory_mib, None);
    assert_eq!(instance.settings.window, None);
    assert!(!instance.settings.launch_maximized);
    assert_eq!(instance.settings.server_address, None);
    assert!(instance.settings.options_file);
}

#[test]
fn records_launch_maximized() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        format!("{CONFIG}\nLaunchMaximized=true\n"),
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();

    assert!(instance.settings.launch_maximized);

    fs::write(
        root.path().join("instance.cfg"),
        format!(
            "{}\nLaunchMaximized=true\n",
            CONFIG.replace("OverrideWindow=true", "OverrideWindow=false")
        ),
    )
    .unwrap();

    let inactive = discover(root.path()).unwrap();

    assert_eq!(inactive.settings.window, None);
    assert!(!inactive.settings.launch_maximized);
}

#[test]
fn accepts_crlf_instance_config() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        "InstanceType=OneSix\r\nname=CRLF Test\r\n\r\n[General]\r\nMaxMemAlloc=1024\r\n",
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();

    assert_eq!(instance.display_name, "CRLF Test");
    assert_eq!(instance.settings.memory_mib, None);
}

#[test]
fn accepts_a_matching_intended_version() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        format!("{CONFIG}\nIntendedVersion=1.20.1\n"),
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();

    assert_eq!(instance.version, "1.20.1");
}

#[test]
fn discovery_leaves_the_source_unchanged() {
    let root = fixture("minecraft");
    let before = signature(root.path());

    discover(root.path()).unwrap();

    assert_eq!(signature(root.path()), before);
}

#[test]
fn refuses_a_missing_instance_config() {
    let root = fixture("minecraft");
    fs::remove_file(root.path().join("instance.cfg")).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataMissing {
            file: "instance.cfg",
        })
    );
}

#[test]
fn refuses_a_missing_component_map() {
    let root = fixture("minecraft");
    fs::remove_file(root.path().join("mmc-pack.json")).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataMissing {
            file: "mmc-pack.json",
        })
    );
}

#[test]
fn refuses_oversized_metadata() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        "x".repeat(MAX_METADATA_BYTES as usize + 1),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataOversized {
            file: "instance.cfg",
        })
    );
}

#[test]
fn refuses_a_truncated_component_map() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        "{\"formatVersion\":1,\"components\":[",
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataTruncated {
            file: "mmc-pack.json",
        })
    );
}

#[test]
fn refuses_a_malformed_component_map() {
    let root = fixture("minecraft");
    fs::write(root.path().join("mmc-pack.json"), "{\"formatVersion\":1}").unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataInvalid {
            file: "mmc-pack.json",
            reason: "the component map is not in the reviewed format",
        })
    );
}

#[test]
fn refuses_a_missing_instance_type() {
    let root = fixture("minecraft");
    fs::write(root.path().join("instance.cfg"), "name=Forest Test\n").unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MissingInstanceType)
    );
}

#[test]
fn refuses_an_unsupported_instance_type() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        "InstanceType=Legacy\nname=Forest Test\n",
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::UnsupportedInstanceType {
            instance_type: "Legacy".to_owned(),
        })
    );
}

#[test]
fn refuses_a_missing_name() {
    let root = fixture("minecraft");
    fs::write(root.path().join("instance.cfg"), "InstanceType=OneSix\n").unwrap();

    assert_eq!(discover(root.path()), Err(DiscoveryError::MissingName));
}

#[test]
fn refuses_a_repeated_setting() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        "InstanceType=OneSix\nname=first\nname=second\n",
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataInvalid {
            file: "instance.cfg",
            reason: "a key is declared more than once",
        })
    );
}

#[test]
fn refuses_settings_it_cannot_read() {
    let cases = [
        (config_with("MaxMemAlloc", "lots"), "MaxMemAlloc"),
        (config_with("MinecraftWinWidth", ""), "MinecraftWinWidth"),
        (
            config_with("MinecraftWinHeight", "-1"),
            "MinecraftWinHeight",
        ),
        (config_with("OverrideMemory", "yes"), "OverrideMemory"),
        (config_with("OverrideWindow", "maybe"), "OverrideWindow"),
    ];

    for (text, key) in cases {
        let root = fixture("minecraft");
        fs::write(root.path().join("instance.cfg"), &text).unwrap();
        assert_eq!(
            discover(root.path()),
            Err(DiscoveryError::InvalidSetting { key }),
            "{key}"
        );
    }
}

#[test]
fn refuses_an_override_without_its_value() {
    let root = fixture("minecraft");
    let without = CONFIG
        .lines()
        .filter(|line| !line.starts_with("MaxMemAlloc="))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(root.path().join("instance.cfg"), without).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::InvalidSetting { key: "MaxMemAlloc" })
    );
}

#[test]
fn refuses_a_component_map_without_minecraft() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(r#"{"uid":"net.fabricmc.fabric-loader","version":"0.15.11"}"#),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MissingMinecraftComponent)
    );
}

#[test]
fn refuses_duplicate_components() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(
            r#"{"uid":"net.minecraft","version":"1.20.1"},{"uid":"net.minecraft","version":"1.20.4"}"#,
        ),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::DuplicateComponent {
            uid: "net.minecraft".to_owned(),
        })
    );
}

#[test]
fn refuses_too_many_components() {
    let root = fixture("minecraft");
    let components = (0..257)
        .map(|index| format!(r#"{{"uid":"component.{index}","version":"1"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    fs::write(root.path().join("mmc-pack.json"), pack(&components)).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::TooManyComponents)
    );
}

#[test]
fn refuses_an_unsupported_format_version() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        r#"{"formatVersion":2,"components":[{"uid":"net.minecraft","version":"1.20.1"}]}"#,
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::UnsupportedFormatVersion { format_version: 2 })
    );
}

#[test]
fn refuses_an_invalid_component_field() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(r#"{"uid":"net.minecraft","version":""}"#),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::InvalidComponent { field: "version" })
    );
}

#[test]
fn refuses_a_minecraft_component_without_a_declared_version() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(r#"{"uid":"net.minecraft","cachedVersion":"1.20.1"}"#),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::InvalidComponent { field: "version" })
    );
}

#[test]
fn accepts_a_resolved_only_non_minecraft_component() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(
            r#"{"uid":"net.minecraft","version":"1.20.1"},
               {"uid":"net.fabricmc.fabric-loader","cachedVersion":"0.15.11"}"#,
        ),
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();

    assert_eq!(
        instance.components[1],
        SourceComponent {
            uid: "net.fabricmc.fabric-loader".to_owned(),
            version: None,
            cached_version: Some("0.15.11".to_owned()),
        }
    );
}

#[test]
fn refuses_when_intended_version_disagrees() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("instance.cfg"),
        format!("{CONFIG}\nIntendedVersion=1.20.4\n"),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::VersionDisagreement {
            declared: "1.20.4".to_owned(),
            component: "1.20.1".to_owned(),
        })
    );
}

#[test]
fn refuses_a_missing_game_directory() {
    let root = fixture("minecraft");
    fs::remove_dir_all(root.path().join("minecraft")).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MissingGameDirectory)
    );
}

#[test]
fn refuses_an_ambiguous_game_directory() {
    let root = fixture("minecraft");
    fs::create_dir(root.path().join(".minecraft")).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::AmbiguousGameDirectory)
    );
}

#[test]
fn refuses_a_game_directory_that_is_a_file() {
    let root = fixture("minecraft");
    fs::remove_dir_all(root.path().join("minecraft")).unwrap();
    fs::write(root.path().join("minecraft"), "not a directory").unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::GameDirectoryNotDirectory {
            directory: "minecraft",
        })
    );
}

#[test]
fn refuses_an_options_entry_that_is_not_a_file() {
    let root = fixture("minecraft");
    fs::remove_file(root.path().join("minecraft/options.txt")).unwrap();
    fs::create_dir(root.path().join("minecraft/options.txt")).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::UnsupportedEntry {
            path: "options.txt".to_owned(),
        })
    );
}

#[test]
fn refuses_a_loose_file_under_saves() {
    let root = fixture("minecraft");
    fs::write(root.path().join("minecraft/saves/loose.dat"), "x").unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::UnsupportedEntry {
            path: "saves/loose.dat".to_owned(),
        })
    );
}

#[test]
fn refuses_a_scan_over_the_entry_limit_while_enumerating() {
    let root = fixture("minecraft");
    let game = root.path().join("minecraft");
    fs::remove_file(game.join("options.txt")).unwrap();
    fs::create_dir(game.join("options.txt")).unwrap();
    for index in 0..20 {
        write(&game, &format!("zz-{index}.dat"), "x");
    }

    // The first entry in sorted order is the unsupported `options.txt`
    // directory. Collecting and sorting the whole listing before applying the
    // cap would therefore report UnsupportedEntry instead of ScanLimitExceeded.
    assert_eq!(
        scan_bounded(&game, 5, 100),
        Err(DiscoveryError::ScanLimitExceeded)
    );
}

#[test]
fn bounds_the_bounded_collection_at_the_limit() {
    let mut pulled = 0usize;
    let entries = std::iter::from_fn(|| {
        pulled += 1;
        (pulled <= 20).then_some(Ok::<usize, DiscoveryError>(pulled))
    });

    let collected: Result<Vec<usize>, DiscoveryError> = collect_bounded_names(entries, 5);

    assert_eq!(collected, Err(DiscoveryError::ScanLimitExceeded));
    assert_eq!(
        pulled, 6,
        "the collection must stop at the first entry past the limit"
    );
}

#[test]
fn accepts_a_bounded_collection_of_exactly_the_limit() {
    let entries = (1..=5).map(Ok::<usize, DiscoveryError>);

    let collected = collect_bounded_names(entries, 5).unwrap();

    assert_eq!(collected, vec![1, 2, 3, 4, 5]);
}

#[cfg(unix)]
#[test]
fn retains_mod_names_the_destination_validator_refuses() {
    let root = fixture("minecraft");
    write(root.path(), "minecraft/mods/bad?.jar", "x");

    let instance = discover(root.path()).unwrap();

    assert_eq!(
        instance.mod_files,
        vec![
            "mods/bad?.jar".to_owned(),
            "mods/fabric.jar".to_owned(),
            "mods/other.jar".to_owned(),
        ]
    );
}

#[cfg(unix)]
#[test]
fn keeps_names_that_differ_in_an_invalid_byte_distinct() {
    use std::os::unix::ffi::OsStringExt;

    let names = vec![
        OsString::from_vec(vec![0xFF, b'.', b'j', b'a', b'r']),
        OsString::from_vec(vec![0xFE, b'.', b'j', b'a', b'r']),
        OsString::from_vec(vec![0xFF, b'.', b'J', b'A', b'R']),
    ];

    let collisions = case_collision_groups(Path::new("game"), Path::new("game/mods"), &names);

    // The name holding 0xFE differs from the 0xFF name only in the invalid
    // byte, so a lossy key would group all three; the lossless key keeps it
    // apart while the two 0xFF names still group by letter case.
    assert_eq!(
        collisions,
        vec![CaseCollision {
            paths: vec!["mods/\\xFF.jar".to_owned(), "mods/\\xFF.JAR".to_owned()],
        }]
    );
}

#[test]
fn escapes_invalid_bytes_without_touching_the_filesystem() {
    assert_eq!(escape_invalid_utf8(b"mods/fabric.jar"), "mods/fabric.jar");
    assert_eq!(escape_invalid_utf8(b"mods/\xFE.jar"), "mods/\\xFE.jar");
    assert_ne!(
        escape_invalid_utf8(b"mods/\xFE.jar"),
        escape_invalid_utf8(b"mods/\xFF.jar"),
        "names that differ only in an unrepresentable byte must stay distinct"
    );
    // A truncated multi-byte sequence reports no invalid length; every
    // remaining byte is still escaped so nothing is silently dropped.
    assert_eq!(escape_invalid_utf8(b"world\xE2"), "world\\xE2");
}

#[cfg(target_os = "linux")]
#[test]
fn renders_invalid_utf8_bytes_in_refusal_paths() {
    // APFS cannot store a name that is not valid UTF-8, so the fixture's
    // invalid-byte socket cannot exist on macOS; Linux and Windows filenames
    // can. The portable pure-function test above keeps the rendering covered
    // everywhere.
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let root = fixture("minecraft");
    let socket = root
        .path()
        .join("minecraft/mods")
        .join(OsStr::from_bytes(&[0xFE]));
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::UnsupportedEntry {
            path: "mods/\\xFE".to_owned(),
        })
    );
}

#[test]
fn groups_case_only_collisions_from_sibling_names() {
    let names = vec![
        OsString::from("A.jar"),
        OsString::from("a.jar"),
        OsString::from("b.jar"),
    ];

    let collisions = case_collision_groups(Path::new("game"), Path::new("game/mods"), &names);

    assert_eq!(
        collisions,
        vec![CaseCollision {
            paths: vec!["mods/A.jar".to_owned(), "mods/a.jar".to_owned()],
        }]
    );
}

#[cfg(unix)]
#[test]
fn records_case_only_collisions_in_the_record() {
    let root = fixture("minecraft");
    if volume_is_case_insensitive(root.path()) {
        // A case-insensitive volume stores `Example.jar` and `example.jar` as
        // one entry, so a listing can never expose two sibling names that
        // differ only by case and no collision can be recorded. Hosted macOS
        // runners use such a volume by default; the pure-function test above
        // keeps the grouping logic covered everywhere.
        return;
    }
    write(root.path(), "minecraft/mods/Example.jar", "x");
    write(root.path(), "minecraft/mods/example.jar", "y");

    let instance = discover(root.path()).unwrap();

    assert_eq!(
        instance.case_collisions,
        vec![CaseCollision {
            paths: vec!["mods/Example.jar".to_owned(), "mods/example.jar".to_owned()],
        }]
    );
}

#[cfg(unix)]
#[test]
fn preserves_backslashes_in_unix_refusal_paths() {
    let root = fixture("minecraft");
    write(root.path(), "minecraft/saves/logs\\old", "x");

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::UnsupportedEntry {
            path: "saves/logs\\old".to_owned(),
        })
    );
}

#[test]
fn refuses_too_many_worlds() {
    let root = fixture("minecraft");
    let game = root.path().join("minecraft");

    assert_eq!(
        scan_bounded(&game, 1_000, 1),
        Err(DiscoveryError::TooManyWorlds)
    );
}

#[test]
fn accepts_a_component_field_at_the_byte_limit() {
    let root = fixture("minecraft");
    let version = "a".repeat(MAX_COMPONENT_FIELD_BYTES);
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(&format!(
            r#"{{"uid":"net.minecraft","version":"{version}"}}"#
        )),
    )
    .unwrap();

    let instance = discover(root.path()).unwrap();
    assert_eq!(
        instance.components[0].version.as_deref(),
        Some(version.as_str())
    );
}

#[test]
fn refuses_a_component_field_over_the_byte_limit() {
    let root = fixture("minecraft");
    let version = "a".repeat(MAX_COMPONENT_FIELD_BYTES + 1);
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(&format!(
            r#"{{"uid":"net.minecraft","version":"{version}"}}"#
        )),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::InvalidComponent { field: "version" })
    );
}

#[test]
fn refuses_a_non_ascii_component_field() {
    let root = fixture("minecraft");
    fs::write(
        root.path().join("mmc-pack.json"),
        pack(r#"{"uid":"net.minecraft","version":"1.20.1-é"}"#),
    )
    .unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::InvalidComponent { field: "version" })
    );
}

#[test]
fn bounds_the_display_name_at_the_boundary() {
    let root = fixture("minecraft");
    let accepted = "a".repeat(MAX_DISPLAY_NAME_BYTES);
    fs::write(
        root.path().join("instance.cfg"),
        config_with("name", &accepted),
    )
    .unwrap();
    assert_eq!(discover(root.path()).unwrap().display_name, accepted);

    let rejected = "a".repeat(MAX_DISPLAY_NAME_BYTES + 1);
    fs::write(
        root.path().join("instance.cfg"),
        config_with("name", &rejected),
    )
    .unwrap();
    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataInvalid {
            file: "instance.cfg",
            reason: "the instance name is invalid",
        })
    );
}

#[test]
fn the_signature_detects_a_same_length_rewrite() {
    let root = fixture("minecraft");
    let before = signature(root.path());
    let options = root.path().join("minecraft/options.txt");
    let length = fs::metadata(&options).unwrap().len();
    fs::write(&options, "j".repeat(length as usize)).unwrap();

    assert_eq!(
        signature(root.path()).len(),
        before.len(),
        "the signature must still list every entry"
    );
    assert_ne!(signature(root.path()), before);
}

#[cfg(unix)]
#[test]
fn refuses_a_special_file_inside_the_game_directory() {
    let root = fixture("minecraft");
    let socket = root.path().join("minecraft/mods/socket");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::UnsupportedEntry {
            path: "mods/socket".to_owned(),
        })
    );
}

#[cfg(unix)]
#[test]
fn refuses_a_linked_root() {
    let parent = temp_root();
    let target = fixture("minecraft");
    let link = parent.path().join("linked-root");
    symlink(target.path(), &link);

    assert_eq!(discover(&link), Err(DiscoveryError::RootLinked));
}

#[cfg(unix)]
#[test]
fn refuses_a_linked_root_with_a_trailing_dot_or_separator() {
    let parent = temp_root();
    let target = fixture("minecraft");
    let link = parent.path().join("linked-root");
    symlink(target.path(), &link);

    assert_eq!(discover(&link.join(".")), Err(DiscoveryError::RootLinked));

    let with_separator = format!("{}/", link.display());
    assert_eq!(
        discover(Path::new(&with_separator)),
        Err(DiscoveryError::RootLinked)
    );
}

#[cfg(unix)]
#[test]
fn refuses_a_root_beneath_a_linked_directory() {
    let holder = temp_root();
    let source = fixture("minecraft");
    let instance = holder.path().join("instance");
    fs::rename(source.path(), &instance).unwrap();
    let link = holder.path().join("linked");
    symlink(holder.path(), &link);

    assert_eq!(
        discover(&link.join("instance")),
        Err(DiscoveryError::RootAncestorLinked)
    );
}

#[cfg(unix)]
#[test]
fn refuses_linked_metadata() {
    let root = fixture("minecraft");
    let outside = temp_root();
    fs::write(outside.path().join("real-pack.json"), PACK).unwrap();
    fs::remove_file(root.path().join("mmc-pack.json")).unwrap();
    symlink(
        &outside.path().join("real-pack.json"),
        &root.path().join("mmc-pack.json"),
    );

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataLinked {
            file: "mmc-pack.json",
        })
    );
}

#[cfg(unix)]
#[test]
fn refuses_a_linked_game_directory() {
    let root = fixture("minecraft");
    let game = root.path().join("minecraft");
    let moved = root.path().join("game-data");
    fs::rename(&game, &moved).unwrap();
    symlink(&moved, &game);

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::GameDirectoryLinked {
            directory: "minecraft",
        })
    );
}

#[cfg(unix)]
#[test]
fn refuses_a_link_inside_the_game_directory() {
    let root = fixture("minecraft");
    let outside = temp_root();
    fs::write(outside.path().join("pack.zip"), "zip").unwrap();
    symlink(
        &outside.path().join("pack.zip"),
        &root.path().join("minecraft/mods/linked.jar"),
    );

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::LinkedEntry {
            path: "mods/linked.jar".to_owned(),
        })
    );
}

// Temp roots must not inherit linked ancestors from the platform temp location
// (macOS `/var` is a symlink to `/private/var`), so tests that intend to
// exercise link rejection create their own links instead.
fn temp_root() -> TempDir {
    tempfile::tempdir_in(
        std::env::temp_dir()
            .canonicalize()
            .expect("canonical temp dir"),
    )
    .unwrap()
}

fn fixture(game: &str) -> TempDir {
    let root = temp_root();
    let base = root.path();
    write(base, "instance.cfg", CONFIG);
    write(base, "mmc-pack.json", PACK);
    let inside = |relative: &str| format!("{game}/{relative}");
    write(base, &inside("mods/fabric.jar"), "a");
    write(base, &inside("mods/other.jar"), "b");
    write(base, &inside("config/forest.json"), "c");
    write(base, &inside("config/nested/deep.json"), "d");
    write(base, &inside("resourcepacks/forest/pack.mcmeta"), "e");
    write(base, &inside("saves/Alpha/level.dat"), "f");
    write(base, &inside("saves/Beta/level.dat"), "g");
    write(base, &inside("screenshots/one.png"), "h");
    write(base, &inside("options.txt"), "i");
    write(base, &inside("logs/latest.log"), "j");
    root
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[cfg(unix)]
/// Probes the volume holding the fixture root, so the answer describes the
/// filesystem the tests actually write to instead of guessing from the target
/// OS. Two spellings of one name resolve to the same file identity only where
/// names are matched case-insensitively.
fn volume_is_case_insensitive(root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let identity = |path: &Path| {
        fs::metadata(path)
            .ok()
            .map(|metadata| (metadata.dev(), metadata.ino()))
    };
    let lowered = root.join(format!("case-probe-{}", std::process::id()));
    let flipped = root.join(format!("Case-probe-{}", std::process::id()));

    if fs::write(&lowered, "probe").is_err() {
        return false;
    }
    let insensitive = match (identity(&lowered), identity(&flipped)) {
        (Some(created), Some(candidate)) => created == candidate,
        _ => false,
    };
    let _ = fs::remove_file(&lowered);
    insensitive
}

fn config_with(key: &str, value: &str) -> String {
    CONFIG
        .lines()
        .map(|line| match line.split_once('=') {
            Some((name, _)) if name == key => format!("{key}={value}"),
            _ => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn pack(components: &str) -> String {
    format!(r#"{{"formatVersion":1,"components":[{components}]}}"#)
}

fn expected_components() -> Vec<SourceComponent> {
    vec![
        SourceComponent {
            uid: "net.minecraft".to_owned(),
            version: Some("1.20.1".to_owned()),
            cached_version: None,
        },
        SourceComponent {
            uid: "net.fabricmc.fabric-loader".to_owned(),
            version: Some("0.15.11".to_owned()),
            cached_version: None,
        },
    ]
}

fn signature(root: &Path) -> Vec<(String, u64, bool, Option<SystemTime>, u64)> {
    let mut entries = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let mut names = fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        names.sort();
        for name in names {
            let path = directory.join(&name);
            let metadata = fs::symlink_metadata(&path).unwrap();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let digest = if metadata.is_file() {
                let bytes = fs::read(&path).unwrap();
                let mut hasher = DefaultHasher::new();
                bytes.hash(&mut hasher);
                hasher.finish()
            } else {
                0
            };
            entries.push((
                relative,
                metadata.len(),
                metadata.is_dir(),
                metadata.modified().ok(),
                digest,
            ));
            if metadata.is_dir() {
                stack.push(path);
            }
        }
    }
    entries.sort();
    entries
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn windows_link_error_is_a_refusal(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(1314)
}

#[cfg(windows)]
fn windows_symlink_dir(target: &Path, link: &Path, test: &str) -> bool {
    match std::os::windows::fs::symlink_dir(target, link) {
        Ok(()) => true,
        Err(error) if windows_link_error_is_a_refusal(&error) => {
            if std::env::var_os("CI").is_some() {
                panic!(
                    "{test}: CI refused to create a directory link ({error}); \
                     the link-refusal assertion did not run"
                );
            }
            eprintln!(
                "SKIP {test}: the OS refused to create a directory link ({error}); \
                 developer mode may be off"
            );
            false
        }
        Err(error) => panic!("failed to create a directory link for {test}: {error}"),
    }
}

#[cfg(windows)]
fn windows_symlink_file(target: &Path, link: &Path, test: &str) -> bool {
    match std::os::windows::fs::symlink_file(target, link) {
        Ok(()) => true,
        Err(error) if windows_link_error_is_a_refusal(&error) => {
            if std::env::var_os("CI").is_some() {
                panic!(
                    "{test}: CI refused to create a file link ({error}); \
                     the link-refusal assertion did not run"
                );
            }
            eprintln!(
                "SKIP {test}: the OS refused to create a file link ({error}); \
                 developer mode may be off"
            );
            false
        }
        Err(error) => panic!("failed to create a file link for {test}: {error}"),
    }
}

#[cfg(windows)]
#[test]
fn refuses_a_linked_root_on_windows() {
    let parent = temp_root();
    let target = fixture("minecraft");
    let link = parent.path().join("linked-root");
    if !windows_symlink_dir(target.path(), &link, "refuses_a_linked_root_on_windows") {
        return;
    }

    assert_eq!(discover(&link), Err(DiscoveryError::RootLinked));
}

#[cfg(windows)]
#[test]
fn refuses_a_root_beneath_a_linked_directory_on_windows() {
    let holder = temp_root();
    let source = fixture("minecraft");
    let instance = holder.path().join("instance");
    fs::rename(source.path(), &instance).unwrap();
    let link = holder.path().join("linked");
    if !windows_symlink_dir(
        holder.path(),
        &link,
        "refuses_a_root_beneath_a_linked_directory_on_windows",
    ) {
        return;
    }

    assert_eq!(
        discover(&link.join("instance")),
        Err(DiscoveryError::RootAncestorLinked)
    );
}

#[cfg(windows)]
#[test]
fn refuses_linked_instance_config_on_windows() {
    let root = fixture("minecraft");
    let outside = temp_root();
    fs::write(outside.path().join("real-instance.cfg"), CONFIG).unwrap();
    fs::remove_file(root.path().join("instance.cfg")).unwrap();
    if !windows_symlink_file(
        &outside.path().join("real-instance.cfg"),
        &root.path().join("instance.cfg"),
        "refuses_linked_instance_config_on_windows",
    ) {
        return;
    }

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataLinked {
            file: "instance.cfg",
        })
    );
}

#[cfg(windows)]
#[test]
fn refuses_linked_component_map_on_windows() {
    let root = fixture("minecraft");
    let outside = temp_root();
    fs::write(outside.path().join("real-pack.json"), PACK).unwrap();
    fs::remove_file(root.path().join("mmc-pack.json")).unwrap();
    if !windows_symlink_file(
        &outside.path().join("real-pack.json"),
        &root.path().join("mmc-pack.json"),
        "refuses_linked_component_map_on_windows",
    ) {
        return;
    }

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::MetadataLinked {
            file: "mmc-pack.json",
        })
    );
}

#[cfg(windows)]
#[test]
fn refuses_a_linked_game_directory_on_windows() {
    let root = fixture("minecraft");
    let game = root.path().join("minecraft");
    let moved = root.path().join("game-data");
    fs::rename(&game, &moved).unwrap();
    if !windows_symlink_dir(&moved, &game, "refuses_a_linked_game_directory_on_windows") {
        return;
    }

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::GameDirectoryLinked {
            directory: "minecraft",
        })
    );
}

#[cfg(windows)]
#[test]
fn refuses_a_link_under_mods_on_windows() {
    let root = fixture("minecraft");
    let outside = temp_root();
    fs::write(outside.path().join("pack.zip"), "zip").unwrap();
    if !windows_symlink_file(
        &outside.path().join("pack.zip"),
        &root.path().join("minecraft/mods/linked.jar"),
        "refuses_a_link_under_mods_on_windows",
    ) {
        return;
    }

    assert_eq!(
        discover(root.path()),
        Err(DiscoveryError::LinkedEntry {
            path: "mods/linked.jar".to_owned(),
        })
    );
}

#[test]
fn prism_and_multimc_twins_plan_identically() {
    let prism = fixture("minecraft");
    let multimc = fixture(".minecraft");
    let prism = plan_migration(&discover(prism.path()).unwrap(), PlanOptions::default());
    let multimc = plan_migration(&discover(multimc.path()).unwrap(), PlanOptions::default());

    assert_eq!(prism.rows, multimc.rows);
    assert_eq!(prism.record, multimc.record);
    assert_eq!(
        (prism.mapped, prism.omitted, prism.refused),
        (multimc.mapped, multimc.omitted, multimc.refused)
    );
    assert!(prism
        .trees
        .iter()
        .all(|tree| tree.source.starts_with("minecraft/")));
    assert!(multimc
        .trees
        .iter()
        .all(|tree| tree.source.starts_with(".minecraft/")));
    let destinations = |plan: &crate::plan::MigrationPlan| {
        plan.trees
            .iter()
            .map(|tree| tree.destination.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(destinations(&prism), destinations(&multimc));
}

#[test]
fn every_planned_row_has_a_counted_decision() {
    let source = fixture("minecraft");
    let source = discover(source.path()).unwrap();
    let plan = plan_migration(&source, PlanOptions::default());

    assert_eq!(plan.mapped + plan.omitted + plan.refused, plan.rows.len());
    assert_eq!(
        (plan.mapped, plan.omitted, plan.refused),
        (9, 8, 0),
        "{:?}",
        plan.rows
    );
    assert_eq!(
        plan.rows.iter().map(|row| row.field).collect::<Vec<_>>(),
        vec![
            PlanField::Name,
            PlanField::Version,
            PlanField::Memory,
            PlanField::Window,
            PlanField::Maximize,
            PlanField::ServerAddress,
            PlanField::Loader,
            PlanField::Mods,
            PlanField::Config,
            PlanField::DefaultConfigs,
            PlanField::Kubejs,
            PlanField::ResourcePacks,
            PlanField::ShaderPacks,
            PlanField::Worlds,
            PlanField::Screenshots,
            PlanField::Options,
            PlanField::Source,
        ]
    );

    let record = plan.record.as_ref().unwrap();
    assert_eq!(record.id, None);
    assert_eq!(record.name, "Forest Test");
    assert_eq!(record.version, VanillaVersion::Release1_20_1);
    assert_eq!(
        (record.memory_mib, record.window_width, record.window_height),
        (4096, 1280, 720)
    );
    assert_eq!(record.server_address, None);
    let pack = record.imported_pack.as_ref().unwrap();
    assert_eq!(pack.name, "Forest Test");
    assert_eq!(pack.loader.as_ref().unwrap().family(), LoaderFamily::Fabric);
    assert_eq!(pack.pending_files, 0);

    assert_eq!(plan.row(PlanField::Mods).unwrap().selected, "2 files");
    assert_eq!(plan.row(PlanField::Config).unwrap().selected, "2 files");
    assert_eq!(
        plan.row(PlanField::ResourcePacks).unwrap().selected,
        "1 file"
    );
    assert_eq!(plan.row(PlanField::Worlds).unwrap().selected, "2 folders");
    assert_eq!(plan.row(PlanField::Screenshots).unwrap().selected, "1 file");
    assert_eq!(
        plan.trees
            .iter()
            .map(|tree| tree.destination.as_str())
            .collect::<Vec<_>>(),
        vec!["mods", "config", "resourcepacks"]
    );
}

#[test]
fn personal_data_defaults_omit_and_opt_ins_copy() {
    let source = fixture("minecraft");
    let source = discover(source.path()).unwrap();

    let defaults = plan_migration(&source, PlanOptions::default());
    assert_eq!(defaults.record.as_ref().unwrap().server_address, None);
    assert!(!defaults
        .trees
        .iter()
        .any(|tree| tree.destination.starts_with("saves") || tree.destination == "screenshots"));
    assert_eq!(
        defaults.row(PlanField::Worlds).unwrap().reason,
        PlanReason::OptInNotSelected
    );
    assert_eq!(
        defaults.row(PlanField::Screenshots).unwrap().reason,
        PlanReason::OptInNotSelected
    );
    assert_eq!(
        defaults.row(PlanField::ServerAddress).unwrap().reason,
        PlanReason::OptInNotSelected
    );

    let opted = plan_migration(
        &source,
        PlanOptions {
            worlds: vec!["Alpha".into(), "Beta".into()],
            include_screenshots: true,
            include_server_address: true,
        },
    );
    let record = opted.record.as_ref().unwrap();
    assert_eq!(
        record.server_address.as_ref().unwrap().as_str(),
        "play.example.test"
    );
    assert_eq!(
        opted.row(PlanField::Worlds).unwrap().decision,
        Decision::Mapped
    );
    assert_eq!(
        opted.row(PlanField::Screenshots).unwrap().decision,
        Decision::Mapped
    );
    for world in ["Alpha", "Beta"] {
        assert!(opted
            .trees
            .iter()
            .any(|tree| tree.destination == format!("saves/{world}")));
    }
    assert!(!opted.trees.iter().any(|tree| tree.destination == "saves"));
    assert!(opted
        .trees
        .iter()
        .any(|tree| tree.destination == "screenshots"));
    assert_eq!(opted.refused, 0);
}

#[test]
fn m6_selects_one_world_and_the_address_without_the_other_world() {
    let source = fixture("minecraft");
    let source = discover(source.path()).unwrap();
    assert_eq!(
        source.world_names,
        vec!["Alpha".to_owned(), "Beta".to_owned()]
    );

    let plan = plan_migration(
        &source,
        PlanOptions {
            worlds: vec!["Alpha".into()],
            include_server_address: true,
            ..PlanOptions::default()
        },
    );

    let record = plan.record.as_ref().unwrap();
    assert_eq!(
        record.server_address.as_ref().unwrap().as_str(),
        "play.example.test"
    );
    let saves: Vec<&str> = plan
        .trees
        .iter()
        .filter(|tree| tree.destination.starts_with("saves/"))
        .map(|tree| tree.destination.as_str())
        .collect();
    assert_eq!(saves, vec!["saves/Alpha"]);
    assert_eq!(
        plan.row(PlanField::Worlds).unwrap().effective,
        "1 of 2 folders"
    );
}

#[test]
fn a_world_selection_the_source_does_not_contain_refuses_the_plan() {
    let source = fixture("minecraft");
    let source = discover(source.path()).unwrap();

    let plan = plan_migration(
        &source,
        PlanOptions {
            worlds: vec!["Gamma".into()],
            ..PlanOptions::default()
        },
    );

    assert_eq!(plan.record, None);
    assert!(plan.trees.is_empty());
    assert_eq!(plan.refused, 1);
    assert_eq!(
        plan.row(PlanField::Worlds).unwrap().reason,
        PlanReason::WorldMissing {
            names: vec!["Gamma".into()]
        }
    );
}

#[test]
fn destination_ranges_refuse_without_clamping() {
    let source = fixture("minecraft");
    let base = discover(source.path()).unwrap();

    for memory in [128, 511, 16_385] {
        let mut changed = base.clone();
        changed.settings.memory_mib = Some(memory);
        let plan = plan_migration(&changed, PlanOptions::default());
        assert_eq!(plan.record, None);
        let row = plan.row(PlanField::Memory).unwrap();
        assert_eq!(row.decision, Decision::Refused);
        assert_eq!(row.effective, "512 to 16384 MiB");
        assert_eq!(
            row.reason,
            PlanReason::MemoryOutsideRange { selected: memory }
        );
    }
    for memory in [512, 16_384] {
        let mut changed = base.clone();
        changed.settings.memory_mib = Some(memory);
        let plan = plan_migration(&changed, PlanOptions::default());
        assert_eq!(plan.record.as_ref().unwrap().memory_mib, memory);
    }

    let mut changed = base.clone();
    changed.settings.window = Some(WindowSize {
        width: 8000,
        height: 300,
    });
    let plan = plan_migration(&changed, PlanOptions::default());
    assert_eq!(plan.record, None);
    let row = plan.row(PlanField::Window).unwrap();
    assert_eq!(row.decision, Decision::Refused);
    assert_eq!(
        row.effective,
        "width 320 to 7680, height 240 to 4320 pixels"
    );

    let mut changed = base.clone();
    changed.display_name = "n".repeat(81);
    let plan = plan_migration(&changed, PlanOptions::default());
    assert_eq!(plan.record, None);
    assert_eq!(
        plan.row(PlanField::Name).unwrap().decision,
        Decision::Refused
    );

    let mut changed = base.clone();
    changed.display_name = "Forest\u{7}Test".into();
    let plan = plan_migration(&changed, PlanOptions::default());
    assert_eq!(plan.record, None);
    assert_eq!(
        plan.row(PlanField::Name).unwrap().decision,
        Decision::Refused
    );

    let mut changed = base.clone();
    changed.version = "1.19.2".into();
    let plan = plan_migration(&changed, PlanOptions::default());
    assert_eq!(plan.record, None);
    let row = plan.row(PlanField::Version).unwrap();
    assert_eq!(row.decision, Decision::Omitted);
    assert_eq!(
        row.reason,
        PlanReason::VersionUnsupported {
            declared: "1.19.2".into()
        }
    );

    let mut changed = base.clone();
    changed.settings.server_address = Some("https://server.example".into());
    let plan = plan_migration(
        &changed,
        PlanOptions {
            include_server_address: true,
            ..PlanOptions::default()
        },
    );
    assert_eq!(plan.record, None);
    assert_eq!(
        plan.row(PlanField::ServerAddress).unwrap().decision,
        Decision::Refused
    );
}

#[test]
fn case_only_aliases_refuse_the_whole_source() {
    let source = fixture("minecraft");
    let mut source = discover(source.path()).unwrap();
    source.case_collisions = vec![CaseCollision {
        paths: vec!["mods/Foo.jar".into(), "mods/foo.jar".into()],
    }];
    let plan = plan_migration(&source, PlanOptions::default());
    assert_eq!(plan.record, None);
    assert_eq!(plan.refused, 1);
    assert!(plan.trees.is_empty());
    assert_eq!(
        plan.row(PlanField::Source).unwrap().reason,
        PlanReason::CaseCollision {
            paths: vec!["mods/Foo.jar".into(), "mods/foo.jar".into()]
        }
    );
}
