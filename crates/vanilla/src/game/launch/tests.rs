// SPDX-License-Identifier: MPL-2.0
use super::{
    arguments::{self, Material, MAIN_CLASS},
    *,
};
use crate::{game::plan::Plan, verified, Origin, Pin};
use carbon_profiles::VanillaVersion;
use serde_json::{json, Value};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Instant,
};

fn profile(version: VanillaVersion) -> Profile {
    Profile {
        id: Uuid::from_u128(0xb031a91d_0dd0_4d14_812b_333102819a66),
        name: "Synthetic review".into(),
        version,
        memory_mib: 2048,
        window_width: 1280,
        window_height: 720,
        icon_id: None,
        imported_pack: None,
        server_address: None,
    }
}

fn manifest() -> Value {
    json!({
        "id": "26.3", "type": "release", "mainClass": MAIN_CLASS, "javaVersion": { "majorVersion": 25 },
        "arguments": {
            "game": [
                "--username", "${auth_player_name}", "--uuid", "${auth_uuid}",
                "--accessToken", "${auth_access_token}", "--version", "${version_name}",
                "--gameDir", "${game_directory}", "--assetsDir", "${assets_root}",
                "--assetIndex", "${assets_index_name}",
                {"rules": [{"action":"allow","features":{"is_quick_play_multiplayer":true}}],
                 "value":["--quickPlayMultiplayer","${quickPlayMultiplayer}"]},
                {"rules": [{"action":"allow","features":{"has_custom_resolution":true}}],
                 "value":["--width","${resolution_width}","--height","${resolution_height}"]}
            ],
            "jvm": [
                {"rules":[{"action":"allow"},{"action":"disallow","os":{"name":"linux"}}],
                 "value":"-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump"},
                "-Djava.library.path=${natives_directory}/java", "-cp", "${classpath}"
            ]
        }
    })
}

fn fixture_parts(
    raw: &Value,
    platform: &str,
    java_major: u16,
) -> Result<arguments::Arguments, PlanError> {
    let root = Path::new("/Synthetic Review");
    let classpath = [
        root.join("libraries/first.jar"),
        root.join("libraries/second.jar"),
        root.join("versions/26.3/26.3.jar"),
    ];
    arguments::build(
        &serde_json::to_vec(raw).unwrap(),
        Platform::launch_platform(platform).unwrap(),
        &profile(VanillaVersion::Release26_3),
        java_major,
        Material {
            asset_index: "55",
            classpath: &classpath,
            log: None,
        },
    )
}

#[test]
fn rule_order_platform_and_classpath_are_deterministic() {
    let raw = manifest();
    let windows = fixture_parts(&raw, "windows-x86_64", 25).unwrap();
    let linux = fixture_parts(&raw, "linux-x86_64", 25).unwrap();
    let repeat = fixture_parts(&raw, "windows-x86_64", 25).unwrap();
    assert!(windows.jvm == repeat.jvm && windows.game == repeat.game);
    assert_eq!(windows.jvm.len(), linux.jvm.len() + 1);
    assert!(windows.game == linux.game);
    for (parts, separator) in [(&windows, ';'), (&linux, ':')] {
        assert!(matches!(&parts.jvm[0], JvmArgument::Value(v) if v == "-Xmx2048M"));
        let classpath = parts
            .jvm
            .windows(2)
            .find_map(|pair| match pair {
                [JvmArgument::Value(flag), JvmArgument::Value(paths)] if flag == "-cp" => {
                    paths.to_str()
                }
                _ => None,
            })
            .unwrap();
        let entries: Vec<_> = classpath.split(separator).map(Path::new).collect();
        assert_eq!(
            entries
                .iter()
                .map(|p| p.file_name().unwrap())
                .collect::<Vec<_>>(),
            ["first.jar", "second.jar", "26.3.jar"]
        );
        assert!(classpath.contains("Synthetic Review"));
        assert!(parts.jvm.iter().any(|arg| matches!(
            arg,
            JvmArgument::ReadOnlyNativeSearch {
                subdirectory: Some("java")
            }
        )));
        assert!(parts
            .game
            .iter()
            .any(|arg| matches!(arg, GameArgument::Identity(IdentitySlot::SessionAccess))));
        assert!(parts
            .game
            .iter()
            .any(|arg| matches!(arg, GameArgument::GameDirectory)));
        assert!(parts
            .game
            .iter()
            .any(|arg| matches!(arg, GameArgument::AssetsDirectory)));
        assert!(!parts
            .game
            .iter()
            .any(|arg| matches!(arg, GameArgument::Value(v) if v == "--quickPlayMultiplayer")));
        assert!(parts
            .game
            .iter()
            .any(|arg| matches!(arg, GameArgument::Value(v) if v == OsStr::new("1280"))));
    }
}

#[test]
fn argument_and_manifest_failures_preserve_their_typed_denials() {
    let run = |raw| fixture_parts(&raw, "windows-x86_64", 25).err().unwrap();
    let mut raw = manifest();
    raw["minecraftArguments"] = json!("--username ${auth_player_name}");
    assert_eq!(run(raw), PlanError::UnsupportedLegacy);

    for invalid in [
        "-javaagent:unreviewed.jar",
        "@args.txt",
        "-Djava.library.path=${natives_directory}/../unreviewed",
        "-cp=extra.jar",
    ] {
        let mut raw = manifest();
        raw["arguments"]["jvm"]
            .as_array_mut()
            .unwrap()
            .push(json!(invalid));
        assert_eq!(run(raw), PlanError::UnsupportedArgument);
    }
    let mut raw = manifest();
    raw["arguments"]["game"][1] = json!("${unreviewed}");
    assert_eq!(run(raw), PlanError::UnsupportedArgument);
    let mut raw = manifest();
    raw["arguments"]["game"][14]["rules"][0]["features"] = json!({"unknown": false});
    assert_eq!(run(raw), PlanError::UnsupportedRule);
    let mut raw = manifest();
    raw["mainClass"] = json!("some.unreviewed.Main");
    assert_eq!(run(raw), PlanError::UnexpectedMainClass);
    let mut raw = manifest();
    raw["type"] = json!("old_beta");
    assert_eq!(run(raw), PlanError::InvalidProfile);
    let mut raw = manifest();
    raw["arguments"]["jvm"][1] = json!("-Djna.tmpdir=${natives_directory}");
    assert_eq!(run(raw), PlanError::MissingMaterial);
    assert_eq!(
        fixture_parts(&manifest(), "linux-x86_64", 21).err(),
        Some(PlanError::IncompatibleRuntime)
    );
    assert!(Platform::launch_platform("linux-aarch64").is_none());
}

#[test]
fn native_extraction_properties_require_separate_host_qualification() {
    for (key, suffix) in [
        ("-Djna.tmpdir", "jna"),
        ("-Dorg.lwjgl.system.SharedLibraryExtractPath", "lwjgl"),
        ("-Dio.netty.native.workdir", "netty"),
    ] {
        let mut raw = manifest();
        raw["arguments"]["jvm"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{key}=${{natives_directory}}/{suffix}")));
        let plan = fixture_parts(&raw, "linux-x86_64", 25).unwrap();
        assert!(plan.jvm.iter().any(|arg| matches!(arg,
            JvmArgument::UnresolvedNativeExtraction { property, subdirectory: Some(dir) }
                if *property == key && *dir == suffix
        )));
        assert!(!plan.jvm.iter().any(|arg| matches!(arg,
            JvmArgument::Value(value) if value.to_string_lossy().starts_with(key)
        )));
        *raw["arguments"]["jvm"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap() = json!(format!("{key}=${{game_directory}}/{suffix}"));
        assert_eq!(
            fixture_parts(&raw, "linux-x86_64", 25).err(),
            Some(PlanError::UnsupportedArgument)
        );
    }
}

#[test]
fn same_id_java_and_main_class_cannot_substitute_for_a_reviewed_manifest() {
    let mut changed = manifest();
    changed["releaseTime"] = json!("2026-01-01T00:00:00Z");
    assert!(fixture_parts(&changed, "windows-x86_64", 25).is_ok());
    let changed = serde_json::to_vec(&changed).unwrap();
    assert_eq!(
        corpus::reviewed(VanillaVersion::Release26_3, &changed).err(),
        Some(PlanError::UnreviewedManifest)
    );
}

#[test]
fn changed_account_generation_or_profile_fails_the_final_binding_check() {
    let profile = profile(VanillaVersion::Release26_3);
    let selected = AccountReference::new(Uuid::from_u128(1), 5).unwrap();
    let newer = AccountReference::new(Uuid::from_u128(1), 7).unwrap();
    assert_eq!(
        matches_binding(&profile, &profile, [1; 32], [1; 32], selected, newer),
        Err(PlanError::AccountChanged)
    );
    assert_eq!(
        matches_binding(&profile, &profile, [1; 32], [2; 32], selected, selected),
        Err(PlanError::GenerationChanged)
    );
    let mut modified = profile.clone();
    modified.memory_mib *= 2;
    assert_eq!(
        matches_binding(&profile, &modified, [1; 32], [1; 32], selected, selected),
        Err(PlanError::InvalidProfile)
    );
    modified = profile.clone();
    modified.name = "Display rename".into();
    assert!(matches_binding(&profile, &modified, [1; 32], [1; 32], selected, selected).is_ok());
}

#[test]
fn account_reference_refuses_nil_identity_and_zero_revision() {
    assert_eq!(
        AccountReference::new(Uuid::nil(), 1).err(),
        Some(PlanError::AccountChanged)
    );
    assert_eq!(
        AccountReference::new(Uuid::from_u128(1), 0).err(),
        Some(PlanError::AccountChanged)
    );
    let first = AccountReference::new(Uuid::from_u128(1), 7).unwrap();
    assert!(first == AccountReference::new(Uuid::from_u128(1), 7).unwrap());
    assert!(first != AccountReference::new(Uuid::from_u128(1), 8).unwrap());
    assert!(first != AccountReference::new(Uuid::from_u128(2), 7).unwrap());
}

#[test]
fn admission_recheck_denials_follow_account_then_generation_then_profile_order() {
    use carbon_profiles::ImportedPack;

    let expected = profile(VanillaVersion::Release26_3);
    let selected = AccountReference::new(Uuid::from_u128(1), 5).unwrap();
    let newer_revision = AccountReference::new(Uuid::from_u128(1), 6).unwrap();
    let other_account = AccountReference::new(Uuid::from_u128(2), 5).unwrap();

    // Every instance field at once must still report the account change first.
    let mut changed = expected.clone();
    changed.memory_mib += 512;
    assert_eq!(
        matches_binding(
            &expected,
            &changed,
            [1; 32],
            [1; 32],
            selected,
            newer_revision
        ),
        Err(PlanError::AccountChanged)
    );
    assert_eq!(
        matches_binding(
            &expected,
            &changed,
            [1; 32],
            [1; 32],
            selected,
            other_account
        ),
        Err(PlanError::AccountChanged)
    );

    // A stale activation generation outranks profile drift, then each field is denied.
    assert_eq!(
        matches_binding(&expected, &changed, [1; 32], [2; 32], selected, selected),
        Err(PlanError::GenerationChanged)
    );

    let mut wrong_id = expected.clone();
    wrong_id.id = Uuid::from_u128(9);
    let mut wrong_version = expected.clone();
    wrong_version.version = VanillaVersion::Snapshot24w14a;
    let mut imported = expected.clone();
    imported.imported_pack = Some(ImportedPack {
        name: "imported".into(),
        loader: None,
        pending_files: 0,
    });
    let mut wrong_width = expected.clone();
    wrong_width.window_width += 1;
    let mut wrong_height = expected.clone();
    wrong_height.window_height += 1;
    for denied in [
        wrong_id,
        wrong_version,
        imported,
        changed,
        wrong_width,
        wrong_height,
    ] {
        assert_eq!(
            matches_binding(&expected, &denied, [1; 32], [1; 32], selected, selected),
            Err(PlanError::InvalidProfile)
        );
    }

    // Display-only metadata and the launch mode are not part of the admission identity.
    let mut renamed = expected.clone();
    renamed.name = "Display rename".into();
    assert!(matches_binding(&expected, &renamed, [1; 32], [1; 32], selected, selected).is_ok());
}

#[test]
fn summary_is_redacted() {
    let summary = LaunchSummary {
        version: "26.3",
        platform: "windows-x86_64".into(),
        mode: LaunchMode::OfflineSinglePlayer,
        main_class: MAIN_CLASS,
        java_major: 25,
        java_release: "25.0.5.1+2",
        classpath_entries: 3,
        jvm_arguments: 5,
        game_arguments: 18,
        identity_slots: 3,
    };
    let serialized = serde_json::to_value(summary).unwrap();
    assert_eq!(
        serialized,
        json!({
            "version": "26.3", "platform": "windows-x86_64", "mode": "offlineSinglePlayer",
            "mainClass": "net.minecraft.client.main.Main", "javaMajor": 25, "javaRelease": "25.0.5.1+2",
            "classpathEntries": 3, "jvmArguments": 5, "gameArguments": 18, "identitySlots":3
        })
    );
}

#[test]
#[ignore = "requires independently obtained pinned provider metadata in CARBON_LAUNCH_CORPUS_INPUT"]
fn pinned_official_corpus_is_offline_deterministic() {
    let root = PathBuf::from(
        std::env::var_os("CARBON_LAUNCH_CORPUS_INPUT").expect("set the public metadata directory"),
    );
    for entry in corpus::entries().unwrap() {
        let profile = profile(entry.version);
        let raw = std::fs::read(root.join(format!("{}.json", entry.version.id()))).unwrap();
        assert!(std::ptr::eq(
            corpus::reviewed(entry.version, &raw).unwrap(),
            entry
        ));
        let mut revised: Value = serde_json::from_slice(&raw).unwrap();
        let original_time = &revised["time"];
        let new_time = json!("2026-01-01T00:00:00Z");
        assert_ne!(original_time, &new_time);
        revised["time"] = new_time;
        let revised = serde_json::to_vec(&revised).unwrap();
        assert_eq!(
            corpus::reviewed(entry.version, &revised).err(),
            Some(PlanError::UnreviewedManifest)
        );
        let kind = serde_json::from_slice::<Value>(&raw).unwrap()["type"]
            .as_str()
            .unwrap()
            .to_owned();
        let pin = Pin {
            id: entry.version.id().into(),
            kind,
            sha1: entry.sha1.clone(),
            url: entry.url.clone(),
        };
        let info = verified(&raw, &pin, profile.id, Origin::Cache).unwrap();
        for (label, expected) in [
            ("windows-x86_64", entry.windows_classpath),
            ("linux-x86_64", entry.linux_classpath),
        ] {
            let platform = Platform::launch_platform(label).unwrap();
            let plan = Plan::version(&info, &raw, platform).unwrap();
            assert_eq!(plan.asset_index_id, entry.asset_index);
            assert_eq!(plan.index.sha1, entry.asset_index_sha1);
            assert!(
                plan.native_archives.is_empty(),
                "requires legacy native extraction"
            );
            let view = Path::new("/Synthetic Review/content");
            let classpath: Vec<_> = plan
                .classpath
                .iter()
                .map(|p| view.join(p))
                .chain(std::iter::once(
                    view.join(format!("versions/{0}/{0}.jar", entry.version.id())),
                ))
                .collect();
            assert_eq!(classpath.len(), expected);
            let log = plan.logging_path.map(|p| view.join(p));
            let build = |bytes: &[u8]| {
                arguments::build(
                    bytes,
                    platform,
                    &profile,
                    entry.java_major,
                    Material {
                        asset_index: &plan.asset_index_id,
                        classpath: &classpath,
                        log: log.as_deref(),
                    },
                )
                .unwrap()
            };
            let revised_args = build(&revised);
            let start = Instant::now();
            let cold = build(&raw);
            let cold_ms = start.elapsed().as_secs_f64() * 1000.;
            assert!(revised_args.jvm == cold.jvm && revised_args.game == cold.game);
            let start = Instant::now();
            for _ in 0..50 {
                let warm = build(&raw);
                assert!(cold.jvm == warm.jvm && cold.game == warm.game);
            }
            let warm_ms = start.elapsed().as_secs_f64() * 1000. / 50.;
            println!("{} {label}: {expected} classpath, {} JVM args, {} game args, {cold_ms:.3} ms first, {warm_ms:.3} ms warmed mean", entry.version.id(), cold.jvm.len(), cold.game.len());
        }
        for revision in &entry.legacy_revisions {
            let name = format!("{}.{}.json", entry.version.id(), revision.sha1);
            let raw = std::fs::read(root.join(&name))
                .unwrap_or_else(|error| panic!("missing legacy revision evidence {name}: {error}"));
            let (matched_entry, matched_legacy) =
                corpus::matched_revision(entry.version, &raw).unwrap();
            assert!(std::ptr::eq(matched_entry, entry));
            assert!(std::ptr::eq(matched_legacy.unwrap(), revision));
            let document: Value = serde_json::from_slice(&raw).unwrap();
            assert_eq!(
                document["javaVersion"]["majorVersion"].as_u64(),
                Some(u64::from(entry.java_major)),
                "{name} must declare the canonical Java major"
            );
            let kind = document["type"].as_str().unwrap().to_owned();
            let pin = Pin {
                id: entry.version.id().into(),
                kind: kind.clone(),
                sha1: revision.sha1.clone(),
                url: format!(
                    "https://piston-meta.mojang.com/v1/packages/{}/{}.json",
                    revision.sha1,
                    entry.version.id()
                ),
            };
            assert!(pin.valid_for(entry.version.id(), &kind));
            let info = verified(&raw, &pin, profile.id, Origin::Cache).unwrap();
            for (label, expected) in [
                ("windows-x86_64", entry.windows_classpath),
                ("linux-x86_64", entry.linux_classpath),
            ] {
                let platform = Platform::launch_platform(label).unwrap();
                let plan = Plan::version(&info, &raw, platform).unwrap();
                assert_eq!(plan.asset_index_id, entry.asset_index);
                assert_eq!(plan.index.sha1, revision.asset_index_sha1);
                assert!(
                    plan.native_archives.is_empty(),
                    "requires legacy native extraction"
                );
                let view = Path::new("/Synthetic Review/content");
                let classpath: Vec<_> = plan
                    .classpath
                    .iter()
                    .map(|p| view.join(p))
                    .chain(std::iter::once(
                        view.join(format!("versions/{0}/{0}.jar", entry.version.id())),
                    ))
                    .collect();
                assert_eq!(classpath.len(), expected);
                let log = plan.logging_path.map(|p| view.join(p));
                arguments::build(
                    &raw,
                    platform,
                    &profile,
                    entry.java_major,
                    Material {
                        asset_index: &plan.asset_index_id,
                        classpath: &classpath,
                        log: log.as_deref(),
                    },
                )
                .unwrap();
                println!("{name} {label}: {expected} classpath accepted as the still-served legacy revision");
            }
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(peak) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!(
                "Debug test process peak RSS: {}",
                peak["VmHWM:".len()..].trim()
            );
        }
    }
}

#[test]
fn unlisted_same_size_manifest_is_unreviewed() {
    // A same-length mutation of any accepted document must fail closed as
    // unreviewed: admission is by exact digest, never by shape or size.
    let mut raw = serde_json::to_vec(&manifest()).unwrap();
    let original_len = raw.len();
    let flipped = original_len / 2;
    raw[flipped] ^= 0x20;
    assert_eq!(raw.len(), original_len);
    assert_eq!(
        corpus::matched_revision(VanillaVersion::Release26_3, &raw).err(),
        Some(PlanError::UnreviewedManifest)
    );
}

#[test]
fn corpus_revisions_are_unique_and_bound() {
    // Fail-closed fixture invariants: unique version ids, distinct digests within
    // an entry, a legacy asset index that differs from the canonical one,
    // allowlisted legacy URLs, and the exact per-version legacy counts.
    let entries = corpus::entries().unwrap();
    corpus::validate_revisions(entries).unwrap();
    for (version, expected) in [
        (VanillaVersion::Release26_3, 1),
        (VanillaVersion::Snapshot24w14a, 1),
        (VanillaVersion::Release1_21_1, 0),
        (VanillaVersion::Release1_20_4, 1),
        (VanillaVersion::Release1_20_1, 0),
    ] {
        let entry = entries
            .iter()
            .find(|entry| entry.version == version)
            .unwrap();
        assert_eq!(entry.legacy_revisions.len(), expected, "{}", version.id());
    }
}

#[test]
fn duplicate_corpus_revision_digests_are_rejected() {
    let entry = |legacy_revisions: Value| {
        json!({
            "version": "26.3",
            "sha1": "a49f7d618fe9028d0a983d6dc24c8194b0e5dfb7",
            "sha256": "c6507ef0176af6ab8a572d20b44f6f9818f0094c2c26ec99cbd20893941d1172",
            "url": "https://piston-meta.mojang.com/v1/packages/a49f7d618fe9028d0a983d6dc24c8194b0e5dfb7/26.3.json",
            "javaMajor": 25,
            "assetIndex": "34",
            "assetIndexSha1": "4ae5e74d691076cb661cb15ddcc3f6a29cc231c1",
            "windowsClasspath": 75,
            "linuxClasspath": 67,
            "legacyRevisions": legacy_revisions,
        })
    };
    let repeated = json!([
        {
            "sha1": "8696584e8d2da5726487597e6c5777480387ec22",
            "sha256": "c6507ef0176af6ab8a572d20b44f6f9818f0094c2c26ec99cbd20893941d1172",
            "assetIndexSha1": "7b1c46ecb5292e80d36be4ccd18118f3d7b555aa"
        }
    ]);
    let repeated_sha256: Vec<corpus::CorpusEntry> =
        serde_json::from_value(Value::Array(vec![entry(repeated)])).unwrap();
    let error = corpus::validate_revisions(&repeated_sha256).unwrap_err();
    assert!(error.contains("SHA-256"), "{error}");
    let duplicated = json!([
        {
            "sha1": "8696584e8d2da5726487597e6c5777480387ec22",
            "sha256": "e2bdba52ed09b3681040b804b8fcccd1ba2c60273428831d99c7f5e6800c1f29",
            "assetIndexSha1": "7b1c46ecb5292e80d36be4ccd18118f3d7b555aa"
        },
        {
            "sha1": "8696584e8d2da5726487597e6c5777480387ec22",
            "sha256": "e2bdba52ed09b3681040b804b8fcccd1ba2c60273428831d99c7f5e6800c1f29",
            "assetIndexSha1": "7b1c46ecb5292e80d36be4ccd18118f3d7b555aa"
        }
    ]);
    let duplicate_legacy: Vec<corpus::CorpusEntry> =
        serde_json::from_value(Value::Array(vec![entry(duplicated)])).unwrap();
    let error = corpus::validate_revisions(&duplicate_legacy).unwrap_err();
    assert!(error.contains("SHA-256"), "{error}");
}

#[test]
fn account_reference_exposes_only_profile_and_revision() {
    let reference = AccountReference::new(Uuid::from_u128(4), 9).unwrap();
    assert_eq!(reference.profile(), Uuid::from_u128(4));
    assert_eq!(reference.revision(), 9);
}

#[test]
fn instance_binding_carries_no_account_identity() {
    let instance = Uuid::from_u128(5);
    let binding = InstanceBinding {
        instance,
        activation_digest: [3; 32],
    };
    assert_eq!(binding.instance, instance);
    assert_eq!(binding.activation_digest, [3; 32]);
    assert_ne!(
        binding,
        InstanceBinding {
            activation_digest: [4; 32],
            ..binding
        }
    );
}
