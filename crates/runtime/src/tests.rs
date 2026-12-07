// SPDX-License-Identifier: MPL-2.0
use super::*;
use artifact::{artifact_for, Format};
use std::io::Cursor;
use zip::write::SimpleFileOptions;

const RELEASE: &str = "17.0.test+1";

fn fixture_root() -> tempfile::TempDir {
    // A host's temp path can enter through an alias, such as /var on macOS.
    // Start synthetic fixtures in the named directory without relaxing storage checks.
    let temp_parent = std::env::temp_dir().canonicalize().unwrap();
    tempfile::tempdir_in(temp_parent).unwrap()
}

#[cfg(unix)]
#[test]
fn managed_storage_rejects_a_linked_parent() {
    let temporary = fixture_root();
    let physical = temporary.path().join("physical");
    let alias = temporary.path().join("alias");
    fs::create_dir(&physical).unwrap();
    std::os::unix::fs::symlink(&physical, &alias).unwrap();
    assert!(matches!(
        storage::check_root(&alias.join("runtime")),
        Err(RuntimeError::UnsafeStorage)
    ));
}

fn required(exe: &'static str) -> [(&'static str, &'static [u8]); 6] {
    [
        (exe, b"inert java witness"),
        (
            if exe.ends_with(".exe") {
                "bin/javac.exe"
            } else {
                "bin/javac"
            },
            b"inert compiler witness",
        ),
        ("release", b"inert release witness"),
        ("lib/modules", b"inert modules witness"),
        ("legal/java.base/LICENSE", b"license witness"),
        ("legal/java.base/ASSEMBLY_EXCEPTION", b"notice witness"),
    ]
}

fn fixture_zip(additional: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().unix_permissions(0o644);
    for (name, content) in required("bin/java.exe")
        .into_iter()
        .chain(additional.iter().copied())
    {
        writer
            .start_file(format!("jdk-{RELEASE}/{name}"), opts)
            .unwrap();
        writer.write_all(content).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn fixture_tar(links: &[(&str, &str)]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(encoder);
    for (name, content) in required("bin/java") {
        let mut header = tar::Header::new_gnu();
        header.set_mode(if name.starts_with("bin/") {
            0o755
        } else {
            0o644
        });
        header.set_size(content.len() as u64);
        tar.append_data(&mut header, format!("jdk-{RELEASE}/{name}"), content)
            .unwrap();
    }
    for (name, target) in links {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_mode(0o777);
        header.set_size(0);
        tar.append_link(&mut header, format!("jdk-{RELEASE}/{name}"), target)
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn spec(bytes: &[u8], format: Format) -> Artifact {
    Artifact {
        release: RELEASE,
        format,
        url: "https://github.com/adoptium",
        archive_bytes: bytes.len() as u64,
        sha256: Box::leak(hex::encode(Sha256::digest(bytes)).into_boxed_str()),
    }
}

fn install(root: &Path, bytes: &[u8], spec: &Artifact) -> RuntimeStatus {
    prepare_supported(root, 17, spec, &mut |_, _| true, |_, _| Ok(bytes.to_vec())).unwrap()
}

#[test]
fn verified_cache_reuses_without_network_and_repairs_modified_or_added_files() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let bytes = fixture_zip(&[]);
    let spec = spec(&bytes, Format::Zip);
    let absent = inspect_supported(&root, 17, &spec).unwrap();
    assert!(matches!(absent, RuntimeStatus::Available { .. }));
    assert!(!root.exists());
    let first = install(&root, &bytes, &spec);
    let home = first.java_home().unwrap();
    let ready_status = prepare_supported(&root, 17, &spec, &mut |_, _| true, |_, _| {
        panic!("cache hit fetched input")
    })
    .unwrap();
    assert_eq!(ready_status.java_home().unwrap(), home);
    let json = serde_json::to_value(ready_status).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "status": "ready", "major": 17, "release": RELEASE, "downloadBytes": bytes.len()
        })
    );

    let java = home.join("bin/java.exe");
    fs::write(&java, vec![0; fs::metadata(&java).unwrap().len() as usize]).unwrap();
    assert!(matches!(
        inspect_supported(&root, 17, &spec).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));
    assert_eq!(install(&root, &bytes, &spec).java_home().unwrap(), home);
    assert_eq!(fs::read(&java).unwrap(), b"inert java witness");
    fs::write(home.join("lib/extra"), b"untracked").unwrap();
    assert!(matches!(
        inspect_supported(&root, 17, &spec).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));
    assert_eq!(install(&root, &bytes, &spec).java_home().unwrap(), home);
    assert!(!home.join("lib/extra").exists());
}

#[test]
fn rejects_unpinned_download_and_leaves_cancelled_cache_absent() {
    let tmp = fixture_root();
    let bytes = fixture_zip(&[]);
    let spec = spec(&bytes, Format::Zip);
    let mut changed = bytes.clone();
    changed[2] ^= 0xff;
    assert!(matches!(
        prepare_supported(tmp.path(), 17, &spec, &mut |_, _| true, |_, _| Ok(changed)),
        Err(RuntimeError::Integrity)
    ));

    let mut checks = 0;
    let result = prepare_supported(
        tmp.path(),
        17,
        &spec,
        &mut |_, _| {
            checks += 1;
            checks < 6
        },
        |_, _| Ok(bytes.clone()),
    );
    assert!(matches!(result, Err(RuntimeError::Cancelled)));
    assert!(!tmp.path().join(cache_name(17, &spec)).exists());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1); // persistent lock only
    let first = install(tmp.path(), &bytes, &spec);
    assert!(matches!(
        prepare_supported(tmp.path(), 17, &spec, &mut |_, _| false, |_, _| panic!(
            "cancelled"
        )),
        Err(RuntimeError::Cancelled)
    ));
    assert_eq!(
        inspect_supported(tmp.path(), 17, &spec)
            .unwrap()
            .java_home(),
        first.java_home()
    );
}

#[test]
fn rejects_extra_links_and_unsafe_zip_paths_without_publication() {
    let tmp = fixture_root();
    for bad in &[
        &[("bin/../escape", b"bad".as_slice())][..],
        &[("BIN/Other", b"bad".as_slice())],
        &[("lib/NUL.txt", b"bad".as_slice())],
        &[("lib/modules/child", b"bad".as_slice())],
        &[("release.", b"bad".as_slice())],
    ] {
        let bytes = fixture_zip(bad);
        let spec = spec(&bytes, Format::Zip);
        assert!(matches!(
            prepare_supported(tmp.path(), 17, &spec, &mut |_, _| true, |_, _| Ok(
                bytes.clone()
            )),
            Err(RuntimeError::Archive(_))
        ));
        assert!(!tmp.path().join(cache_name(17, &spec)).exists());
    }
    let bytes = fixture_tar(&[("bin/alternate", "../legal/java.base/LICENSE")]);
    let spec = spec(&bytes, Format::TarGz);
    assert!(matches!(
        prepare_supported(tmp.path(), 17, &spec, &mut |_, _| true, |_, _| Ok(
            bytes.clone()
        )),
        Err(RuntimeError::Archive(_))
    ));
}

#[test]
fn linux_legal_link_is_recreated_as_a_private_file() {
    let tmp = fixture_root();
    let bytes = fixture_tar(&[("legal/java.sql/LICENSE", "../java.base/LICENSE")]);
    let layout = spec(&bytes, Format::TarGz);
    let current = install(tmp.path(), &bytes, &layout);
    let home = current.java_home().unwrap();
    let target = home.join("legal/java.base/LICENSE");
    let copy = home.join("legal/java.sql/LICENSE");
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&target).unwrap());
    assert!(!storage::is_link(&fs::symlink_metadata(&copy).unwrap()));
    fs::remove_file(&copy).unwrap();
    fs::hard_link(&target, &copy).unwrap();
    assert!(matches!(
        inspect_supported(tmp.path(), 17, &layout).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));
}

#[test]
fn stale_stage_is_discarded_and_a_competing_installer_is_refused() {
    let tmp = fixture_root();
    let bytes = fixture_zip(&[]);
    let spec = spec(&bytes, Format::Zip);
    let abandoned = tmp.path().join(".stage-java-17-AAAAAAAAAAAA");
    fs::create_dir(&abandoned).unwrap();
    fs::write(abandoned.join("source.archive"), b"incomplete").unwrap();
    let guard = storage::lock(tmp.path(), 17, true).unwrap();
    assert!(matches!(
        prepare_supported(tmp.path(), 17, &spec, &mut |_, _| true, |_, _| panic!(
            "locked"
        )),
        Err(RuntimeError::Busy)
    ));
    assert!(abandoned.exists());
    drop(guard);
    let result = install(tmp.path(), &bytes, &spec);
    assert!(result.java_home().unwrap().is_dir());
    assert!(!abandoned.exists());
}

#[test]
fn launch_lease_verifies_managed_java_without_writing_and_holds_the_lock() {
    let tmp = fixture_root();
    let bytes = fixture_zip(&[]);
    let spec = Box::leak(Box::new(spec(&bytes, Format::Zip)));
    assert!(matches!(
        lease_pinned(tmp.path(), 17, spec),
        Err(RuntimeError::Unavailable)
    ));
    assert!(!tmp.path().join("java-17.lock").exists());
    install(tmp.path(), &bytes, spec);
    let lease = lease_pinned(tmp.path(), 17, spec).unwrap();
    assert_eq!(lease.archive_sha256(), spec.sha256);
    assert!(matches!(
        storage::lock(tmp.path(), 17, true),
        Err(RuntimeError::Busy)
    ));
    let reviewed = fs::read(lease.java_executable()).unwrap();
    let changed = vec![0; reviewed.len()];
    fs::write(lease.java_executable(), &changed).unwrap();
    assert!(lease.verify_current().is_err());
    assert_eq!(fs::read(lease.java_executable()).unwrap(), changed);
    drop(lease);
    assert!(storage::lock(tmp.path(), 17, true).is_ok());
}

#[test]
fn transport_accepts_only_approved_https_asset_hosts() {
    for url in [
        "http://github.com/adoptium",
        "https://github.com.example/adoptium",
        "https://www.github.com/adoptium",
        "https://github.com:8443/adoptium",
        "https://u:p@github.com/adoptium",
    ] {
        assert!(!approved_url(&reqwest::Url::parse(url).unwrap()));
    }
    assert!(approved_url(
        &reqwest::Url::parse("https://release-assets.githubusercontent.com/assets/123").unwrap()
    ));
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
#[test]
#[ignore = "downloads three pinned public runtimes into a disposable directory"]
fn live_native_temurin_preparation() {
    let tmp = fixture_root();
    for major in [17, 21, 25] {
        let ready = prepare(tmp.path(), major).unwrap();
        let home = ready.java_home().unwrap();
        let artifact = artifact(major).unwrap();
        assert!(home.join(artifact.executable()).is_file());
        assert!(home.join(artifact.compiler()).is_file());
        let release = fs::read_to_string(home.join("release")).unwrap();
        assert!(release.contains(&format!("JAVA_VERSION=\"{major}.")));
        assert!(release.contains("Eclipse Adoptium"));
        assert_eq!(
            inspect(tmp.path(), major).unwrap().java_home().unwrap(),
            home
        );
        println!(
            "prepared and re-verified Java {major} {} without running it",
            artifact.release
        );
    }
}

#[cfg(not(all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
#[test]
fn managed_runtime_remains_unavailable_without_a_native_pin() {
    let tmp = fixture_root();
    assert!(matches!(
        inspect(tmp.path(), 17).unwrap(),
        RuntimeStatus::Unsupported { major: 17 }
    ));
}

// The tests below are offline and synthetic: they exercise the pin table,
// checksum and path checks, and staged install isolation. They never download
// a JDK and do not qualify a live Temurin or JVM.

#[test]
fn pinned_artifacts_cover_only_x86_64_windows_and_linux() {
    let mut urls = std::collections::BTreeSet::new();
    let mut digests = std::collections::BTreeSet::new();
    for major in [17u16, 21, 25] {
        let expected_major = major.to_string();
        for (os, format, executable, compiler, suffix) in [
            (
                "windows",
                Format::Zip,
                "bin/java.exe",
                "bin/javac.exe",
                ".zip",
            ),
            ("linux", Format::TarGz, "bin/java", "bin/javac", ".tar.gz"),
        ] {
            let spec = artifact_for(major, "x86_64", os)
                .unwrap_or_else(|| panic!("missing pin for Java {major} on {os}"));
            assert_eq!(spec.format, format);
            assert_eq!(spec.executable(), executable);
            assert_eq!(spec.compiler(), compiler);
            assert_eq!(
                spec.release.split('.').next(),
                Some(expected_major.as_str())
            );
            assert!(
                spec.release.ends_with("+2"),
                "unexpected release {}",
                spec.release
            );
            assert!(
                spec.archive_bytes > 0 && spec.archive_bytes <= MAX_ARCHIVE,
                "unexpected archive size {}",
                spec.archive_bytes
            );
            let release_path = spec.release.replace('+', "_");
            assert!(
                spec.url.ends_with(&format!(
                    "OpenJDK{major}U-jdk_x64_{os}_hotspot_{release_path}{suffix}"
                )),
                "pin url does not name the pinned release: {}",
                spec.url
            );
            assert!(spec.url.starts_with("https://github.com/adoptium/temurin"));
            assert!(spec
                .url
                .contains(&format!("/jdk-{}/", spec.release.replace('+', "%2B"))));
            assert_eq!(spec.sha256.len(), 64);
            assert!(spec
                .sha256
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(urls.insert(spec.url), "duplicate pin url {}", spec.url);
            assert!(digests.insert(spec.sha256), "duplicate pin digest");
        }
    }
    assert_eq!(urls.len(), 6);
    assert_eq!(digests.len(), 6);

    // The host lookup must be the same table entry as the explicit matrix.
    let host_supported =
        cfg!(target_arch = "x86_64") && matches!(std::env::consts::OS, "linux" | "windows");
    for major in [17u16, 21, 25] {
        match artifact(major) {
            Some(host) => {
                assert!(host_supported, "unexpected host pin for Java {major}");
                let pinned =
                    artifact_for(major, std::env::consts::ARCH, std::env::consts::OS).unwrap();
                assert_eq!(host.url, pinned.url);
                assert_eq!(host.sha256, pinned.sha256);
                assert_eq!(host.archive_bytes, pinned.archive_bytes);
            }
            None => assert!(!host_supported, "missing host pin for Java {major}"),
        }
    }
}

#[test]
fn unsupported_architecture_platform_and_major_pins_are_refused() {
    for arch in ["aarch64", "arm", "x86", "i686", "riscv64", ""] {
        for os in ["windows", "linux", "macos"] {
            assert!(
                artifact_for(21, arch, os).is_none(),
                "unexpected pin for {arch}/{os}"
            );
        }
    }
    for os in ["macos", "freebsd", "android", "ios", ""] {
        for major in [17u16, 21, 25] {
            assert!(
                artifact_for(major, "x86_64", os).is_none(),
                "unexpected pin for Java {major} on {os}"
            );
        }
    }
    for major in [0u16, 1, 8, 11, 16, 18, 19, 20, 22, 23, 24, 26, u16::MAX] {
        for os in ["windows", "linux"] {
            assert!(
                artifact_for(major, "x86_64", os).is_none(),
                "unexpected pin for unsupported major {major}"
            );
        }
    }
}

#[test]
fn unsupported_requests_report_status_without_creating_storage() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    assert!(matches!(
        inspect(&root, 22).unwrap(),
        RuntimeStatus::Unsupported { major: 22 }
    ));
    assert!(matches!(
        installed(&root, 0).unwrap(),
        RuntimeStatus::Unsupported { major: 0 }
    ));
    assert_eq!(
        observe_presence(&root, 22).unwrap(),
        RuntimePresence::Unsupported
    );
    assert!(matches!(
        prepare_with(&root, 8, |_, _| panic!(
            "unsupported request reported progress"
        ))
        .unwrap(),
        RuntimeStatus::Unsupported { major: 8 }
    ));
    assert!(!root.exists());
}

#[test]
fn pin_verification_rejects_length_digest_and_cancellation() {
    let bytes = fixture_zip(&[]);
    let spec = spec(&bytes, Format::Zip);
    verify_pin(&spec, &bytes, &mut |_, total| {
        assert_eq!(total, bytes.len() as u64);
        true
    })
    .unwrap();

    let short = &bytes[..bytes.len() - 1];
    assert!(matches!(
        verify_pin(&spec, short, &mut |_, _| true),
        Err(RuntimeError::Integrity)
    ));
    let mut long = bytes.clone();
    long.push(0);
    assert!(matches!(
        verify_pin(&spec, &long, &mut |_, _| true),
        Err(RuntimeError::Integrity)
    ));
    let mut same_length = bytes.clone();
    let last = same_length.len() - 1;
    same_length[last] ^= 0x01;
    assert!(matches!(
        verify_pin(&spec, &same_length, &mut |_, _| true),
        Err(RuntimeError::Integrity)
    ));

    let mut checks = 0;
    assert!(matches!(
        verify_pin(&spec, &bytes, &mut |_, _| {
            checks += 1;
            false
        }),
        Err(RuntimeError::Cancelled)
    ));
    assert_eq!(checks, 1);
}

#[test]
fn archive_reads_are_bounded_by_the_pinned_length() {
    let bytes = fixture_zip(&[]);
    let exact = read_archive(
        Cursor::new(bytes.clone()),
        bytes.len() as u64,
        &mut |_, _| true,
    )
    .unwrap();
    assert_eq!(exact, bytes);

    for (data, pinned) in [
        (Vec::<u8>::new(), 0),
        (Vec::<u8>::new(), MAX_ARCHIVE + 1),
        (vec![0u8; 4], 5),
        (vec![0u8; 6], 5),
    ] {
        assert!(
            matches!(
                read_archive(Cursor::new(data), pinned, &mut |_, _| true),
                Err(RuntimeError::Integrity)
            ),
            "unexpected result for a {pinned}-byte pin"
        );
    }
    assert!(matches!(
        read_archive(
            Cursor::new(bytes.clone()),
            bytes.len() as u64,
            &mut |_, _| false
        ),
        Err(RuntimeError::Cancelled)
    ));
}

#[test]
fn generation_names_are_pinned_per_major_and_digest() {
    let bytes = fixture_zip(&[]);
    let pinned = spec(&bytes, Format::Zip);
    let name = cache_name(21, &pinned);
    assert_eq!(name, format!("java-21-{}", pinned.sha256));
    assert_ne!(name, cache_name(17, &pinned));
    assert!(!name.contains(['/', '\\']));
    assert!(name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '+')));

    let other_bytes = fixture_zip(&[("lib/next", b"next pin witness")]);
    let other = spec(&other_bytes, Format::Zip);
    assert_ne!(cache_name(21, &pinned), cache_name(21, &other));
}

#[test]
fn private_roots_reject_relative_traversal_and_file_ancestors() {
    for raw in ["runtime", ".", "../runtime", "nested/../../runtime"] {
        assert!(
            matches!(
                storage::check_root(Path::new(raw)),
                Err(RuntimeError::UnsafeStorage)
            ),
            "unexpectedly accepted relative root {raw}"
        );
    }

    let tmp = fixture_root();
    let base = tmp.path().join("base");
    fs::create_dir(&base).unwrap();
    let traversal = PathBuf::from(format!(
        "{}{sep}child{sep}..{sep}sibling",
        base.display(),
        sep = std::path::MAIN_SEPARATOR
    ));
    assert!(matches!(
        storage::check_root(&traversal),
        Err(RuntimeError::UnsafeStorage)
    ));

    let absent = base.join("absent/child");
    assert!(!storage::check_root(&absent).unwrap());
    assert!(!absent.exists());
    assert!(storage::ensure_root(&absent).is_ok());
    assert!(storage::check_root(&absent).unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&absent).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    let blocked = base.join("blocked");
    fs::write(&blocked, b"not a directory").unwrap();
    assert!(matches!(
        storage::check_root(&blocked.join("child")),
        Err(RuntimeError::UnsafeStorage)
    ));
    assert!(matches!(
        storage::ensure_root(&blocked),
        Err(RuntimeError::UnsafeStorage)
    ));

    #[cfg(windows)]
    for raw in [
        r"\\server\share\runtime",
        r"\\?\UNC\server\share\runtime",
        r"\\.\pipe\runtime",
        r"C:relative",
    ] {
        assert!(
            matches!(
                storage::check_root(Path::new(raw)),
                Err(RuntimeError::UnsafeStorage)
            ),
            "unexpectedly accepted non-disk root {raw}"
        );
    }
}

#[test]
fn regular_files_refuse_directories_hardlinks_and_missing_inputs() {
    let tmp = fixture_root();
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    let file = root.join("source.archive");
    fs::write(&file, b"bytes").unwrap();
    assert!(storage::open_regular(&file, false).is_ok());

    assert!(matches!(
        storage::open_regular(&root.join("missing"), false),
        Err(RuntimeError::Storage(_))
    ));
    let created = root.join("created.lock");
    assert!(storage::open_regular(&created, true).is_ok());
    assert!(created.is_file());
    assert!(matches!(
        storage::open_regular(&root, false),
        Err(RuntimeError::UnsafeStorage)
    ));

    let twin = root.join("twin.archive");
    fs::hard_link(&file, &twin).unwrap();
    assert!(matches!(
        storage::open_regular(&file, false),
        Err(RuntimeError::UnsafeStorage)
    ));
    assert!(matches!(
        storage::open_regular(&twin, false),
        Err(RuntimeError::UnsafeStorage)
    ));
}

#[test]
fn archive_entries_reject_overlong_paths_and_empty_input() {
    let tmp = fixture_root();
    let long_file = format!("lib/{}", "a".repeat(240));
    let long_dir = format!("lib/{}/child", "b".repeat(240));
    let cases = [
        fixture_zip(&[(long_file.as_str(), b"x")]),
        fixture_zip(&[(long_dir.as_str(), b"x")]),
    ];
    for bytes in cases {
        let spec = spec(&bytes, Format::Zip);
        assert!(matches!(
            prepare_supported(tmp.path(), 17, &spec, &mut |_, _| true, |_, _| Ok(
                bytes.clone()
            )),
            Err(RuntimeError::Archive(_))
        ));
        assert!(!tmp.path().join(cache_name(17, &spec)).exists());
    }

    let empty = Vec::new();
    let spec = spec(&empty, Format::Zip);
    assert!(matches!(
        prepare_supported(tmp.path(), 17, &spec, &mut |_, _| true, |_, _| Ok(
            empty.clone()
        )),
        Err(RuntimeError::Archive(_))
    ));
    assert!(!tmp.path().join(cache_name(17, &spec)).exists());
}

fn fixture_tar_with_special(kind: tar::EntryType) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(encoder);
    for (name, content) in required("bin/java") {
        let mut header = tar::Header::new_gnu();
        header.set_mode(if name.starts_with("bin/") {
            0o755
        } else {
            0o644
        });
        header.set_size(content.len() as u64);
        tar.append_data(&mut header, format!("jdk-{RELEASE}/{name}"), content)
            .unwrap();
    }
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    header.set_mode(0o644);
    header.set_size(0);
    header
        .set_path(format!("jdk-{RELEASE}/lib/special"))
        .unwrap();
    if kind == tar::EntryType::Link {
        header
            .set_link_name(format!("jdk-{RELEASE}/release"))
            .unwrap();
    }
    header.set_cksum();
    tar.append(&header, std::io::empty()).unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

#[test]
fn tar_entries_reject_hardlinks_and_special_files() {
    let tmp = fixture_root();
    for kind in [tar::EntryType::Link, tar::EntryType::Char] {
        let bytes = fixture_tar_with_special(kind);
        let spec = spec(&bytes, Format::TarGz);
        assert!(
            matches!(
                prepare_supported(tmp.path(), 17, &spec, &mut |_, _| true, |_, _| Ok(
                    bytes.clone()
                )),
                Err(RuntimeError::Archive(_))
            ),
            "unexpected result for entry type {kind:?}"
        );
        assert!(!tmp.path().join(cache_name(17, &spec)).exists());
    }
}

#[test]
fn archive_path_components_and_legal_links_are_allowlisted() {
    for good in ["bin", "modules", "java.base", "jdk-17.0.test+1", "a-b_c.1"] {
        assert!(
            archive::safe_component(good),
            "rejected safe component {good}"
        );
    }
    for bad in [
        "",
        "trailing.",
        "CON",
        "nul",
        "NUL.txt",
        "con.txt",
        "COM1",
        "LPT9",
        "..",
        "a/b",
        "space name",
        "ünïcode",
    ] {
        assert!(
            !archive::safe_component(bad),
            "accepted unsafe component {bad}"
        );
    }

    for name in [
        "LICENSE",
        "ADDITIONAL_LICENSE_INFO",
        "ASSEMBLY_EXCEPTION",
        "cldr.md",
    ] {
        assert_eq!(
            archive::legal_link(
                &format!("legal/java.sql/{name}"),
                &format!("../java.base/{name}")
            ),
            Some(format!("legal/java.base/{name}"))
        );
    }
    for (path, target) in [
        ("legal/java.base/LICENSE", "../java.base/LICENSE"),
        ("legal/java.sql", "../java.base/LICENSE"),
        ("legal/java.sql/extra/LICENSE", "../java.base/LICENSE"),
        ("legal/java.sql/OTHER", "../java.base/OTHER"),
        ("legal/java.sql/LICENSE", "../../etc/passwd"),
        ("legal/java.sql/LICENSE", "../java.base/ASSEMBLY_EXCEPTION"),
        ("bin/java", "../java.base/LICENSE"),
    ] {
        assert_eq!(
            archive::legal_link(path, target),
            None,
            "accepted {path} -> {target}"
        );
    }
}

fn assert_previous_generation_intact(root: &Path, home: &Path, spec: &Artifact) {
    assert_eq!(
        inspect_supported(root, 17, spec).unwrap().java_home(),
        Some(home)
    );
    assert_eq!(
        fs::read(home.join("bin/java.exe")).unwrap(),
        b"inert java witness"
    );
    let names: Vec<String> = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "unexpected root entries: {names:?}");
    assert!(names.iter().any(|name| *name == cache_name(17, spec)));
    assert!(names.iter().any(|name| *name == "java-17.lock"));
    assert!(!names.iter().any(|name| name.starts_with(".stage-")));
}

#[test]
fn failed_staging_keeps_the_previous_generation_and_publishes_nothing_partial() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let bytes = fixture_zip(&[]);
    let pinned = spec(&bytes, Format::Zip);
    let home = install(&root, &bytes, &pinned)
        .java_home()
        .unwrap()
        .to_path_buf();

    // A newer pin whose transfer fails verification must not reach the root.
    let next_bytes = fixture_zip(&[("lib/next", b"next pin witness")]);
    let next = spec(&next_bytes, Format::Zip);
    let mut corrupted = next_bytes.clone();
    corrupted[3] ^= 0xff;
    assert!(matches!(
        prepare_supported(&root, 17, &next, &mut |_, _| true, |_, _| Ok(
            corrupted.clone()
        )),
        Err(RuntimeError::Integrity)
    ));
    assert!(!root.join(cache_name(17, &next)).exists());
    assert_previous_generation_intact(&root, &home, &pinned);

    // Cancellation during verification of that same newer pin is also isolated.
    let mut checks = 0;
    assert!(matches!(
        prepare_supported(
            &root,
            17,
            &next,
            &mut |_, _| {
                checks += 1;
                checks < 3
            },
            |_, _| Ok(next_bytes.clone())
        ),
        Err(RuntimeError::Cancelled)
    ));
    assert!(!root.join(cache_name(17, &next)).exists());
    assert_previous_generation_intact(&root, &home, &pinned);

    // A pinned but unsafe archive layout is refused after staging too.
    let layout_bytes = fixture_zip(&[("bin/../escape", b"bad")]);
    let layout = spec(&layout_bytes, Format::Zip);
    assert!(matches!(
        prepare_supported(&root, 17, &layout, &mut |_, _| true, |_, _| Ok(
            layout_bytes.clone()
        )),
        Err(RuntimeError::Archive(_))
    ));
    assert!(!root.join(cache_name(17, &layout)).exists());
    assert_previous_generation_intact(&root, &home, &pinned);
}

#[test]
fn presence_check_reports_repair_for_partial_generations_offline() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let bytes = fixture_zip(&[]);
    let pinned = spec(&bytes, Format::Zip);

    assert!(matches!(
        installed_pinned(&root, 17, &pinned).unwrap(),
        RuntimeStatus::Available { .. }
    ));
    assert!(!root.exists());

    let ready = install(&root, &bytes, &pinned);
    assert_eq!(
        installed_pinned(&root, 17, &pinned).unwrap().java_home(),
        ready.java_home()
    );

    let generation = root.join(cache_name(17, &pinned));
    let archive = generation.join("source.archive");
    fs::write(&archive, b"truncated").unwrap();
    assert!(matches!(
        installed_pinned(&root, 17, &pinned).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));

    fs::remove_file(&archive).unwrap();
    fs::create_dir(&archive).unwrap();
    assert!(matches!(
        installed_pinned(&root, 17, &pinned).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));

    fs::remove_dir(&archive).unwrap();
    fs::write(&archive, &bytes).unwrap();
    fs::remove_file(generation.join("home/bin/java.exe")).unwrap();
    assert!(matches!(
        installed_pinned(&root, 17, &pinned).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));
    assert_eq!(
        install(&root, &bytes, &pinned).java_home(),
        ready.java_home()
    );
    assert_eq!(
        installed_pinned(&root, 17, &pinned).unwrap().java_home(),
        ready.java_home()
    );
}

#[test]
fn presence_observation_accepts_a_same_length_corrupt_archive_until_verification() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let bytes = fixture_zip(&[]);
    let pinned = spec(&bytes, Format::Zip);

    assert_eq!(
        presence_pinned(&root, 17, &pinned).unwrap(),
        RuntimePresence::Missing
    );
    assert!(!root.exists());

    install(&root, &bytes, &pinned);
    assert_eq!(
        presence_pinned(&root, 17, &pinned).unwrap(),
        RuntimePresence::PresentUnverified
    );

    let generation = root.join(cache_name(17, &pinned));
    let archive = generation.join("source.archive");
    let mut corrupt = fs::read(&archive).unwrap();
    corrupt[0] ^= 0xff;
    assert_eq!(corrupt.len() as u64, pinned.archive_bytes);
    fs::write(&archive, corrupt).unwrap();

    // The cheap path sees the expected file and length but does not hash or
    // read the archive bytes, so the corruption remains invisible.
    assert_eq!(
        presence_pinned(&root, 17, &pinned).unwrap(),
        RuntimePresence::PresentUnverified
    );

    // The existing full verification hashes the same archive and refuses it.
    assert!(matches!(
        verify_cache(&generation, &pinned, &mut |_, _| true),
        Err(RuntimeError::Integrity)
    ));
    assert!(matches!(
        inspect_supported(&root, 17, &pinned).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));
}

fn pinned_spec(bytes: &[u8], format: Format) -> &'static Artifact {
    Box::leak(Box::new(spec(bytes, format)))
}

const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn inventory_of_an_absent_or_empty_root_creates_nothing() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let pins = [(17, pinned_spec(b"pin witness", Format::Zip))];

    assert!(inventory::inventory_with(&root, &pins).unwrap().is_empty());
    assert!(!root.exists());

    fs::create_dir(&root).unwrap();
    assert!(inventory::inventory_with(&root, &pins).unwrap().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn inventory_lists_two_generations_for_one_major_and_marks_only_the_pin_ready() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let old_bytes = fixture_zip(&[("marker/old", b"old pin witness")]);
    let new_bytes = fixture_zip(&[("marker/new", b"new pin witness")]);
    let old = pinned_spec(&old_bytes, Format::Zip);
    let new = pinned_spec(&new_bytes, Format::Zip);
    assert_ne!(old.sha256, new.sha256);
    install(&root, &old_bytes, old);
    install(&root, &new_bytes, new);

    let rows = inventory::inventory_with(&root, &[(17, new)]).unwrap();
    assert_eq!(rows.len(), 2);

    let current = rows
        .iter()
        .find(|generation| generation.archive_sha256 == new.sha256)
        .unwrap();
    assert_eq!(current.major, 17);
    assert_eq!(current.release, Some(RELEASE));
    assert_eq!(current.archive_bytes, new_bytes.len() as u64);
    assert_eq!(current.state, GenerationState::Ready);
    assert_eq!(current.generation_dir, root.join(cache_name(17, new)));

    let stale = rows
        .iter()
        .find(|generation| generation.archive_sha256 == old.sha256)
        .unwrap();
    assert_eq!(stale.release, None);
    assert_eq!(stale.archive_bytes, old_bytes.len() as u64);
    assert_eq!(stale.state, GenerationState::Unverified);

    // An older generation cannot be leased by this build, even though its
    // files are present.
    assert!(matches!(
        inventory::verify_with(&root, stale, new).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));
}

#[test]
fn inventory_ignores_foreign_malformed_and_unsupported_names() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    fs::create_dir(&root).unwrap();
    let digest = "a".repeat(64);
    for name in [
        "java-".to_owned(),
        "java-17".to_owned(),
        "java-17-not-a-digest".to_owned(),
        format!("java-99-{digest}"),
        format!("java-017-{digest}"),
        format!("java-17-{}", "A".repeat(64)),
        format!("jdk-17-{digest}"),
        ".stage-java-17-abcdefghijkl".to_owned(),
    ] {
        fs::create_dir(root.join(name)).unwrap();
    }
    let pins = [(17, pinned_spec(b"pin witness", Format::Zip))];
    assert!(inventory::inventory_with(&root, &pins).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn inventory_refuses_a_linked_generation_without_following_it() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let outside = tmp.path().join("outside");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(format!("java-17-{DIGEST_A}"))).unwrap();
    let pins = [(17, pinned_spec(b"pin witness", Format::TarGz))];
    assert!(matches!(
        inventory::inventory_with(&root, &pins),
        Err(RuntimeError::UnsafeStorage)
    ));
}

#[cfg(unix)]
#[test]
fn inventory_refuses_a_linked_bin_directory_without_following_it() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let outside = tmp.path().join("outside-bin");
    fs::create_dir(&outside).unwrap();
    let bytes = fixture_tar(&[]);
    let pinned = pinned_spec(&bytes, Format::TarGz);
    let home = install(&root, &bytes, pinned)
        .java_home()
        .unwrap()
        .to_path_buf();
    fs::remove_dir_all(home.join("bin")).unwrap();
    std::os::unix::fs::symlink(&outside, home.join("bin")).unwrap();
    assert!(matches!(
        inventory::inventory_with(&root, &[(17, pinned)]),
        Err(RuntimeError::UnsafeStorage)
    ));
}

#[cfg(unix)]
#[test]
fn inventory_refuses_a_linked_required_file_even_when_archive_is_missing() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let outside = tmp.path().join("outside-release");
    fs::write(&outside, b"outside").unwrap();
    let bytes = fixture_tar(&[]);
    let pinned = pinned_spec(&bytes, Format::TarGz);
    let home = install(&root, &bytes, pinned)
        .java_home()
        .unwrap()
        .to_path_buf();
    fs::remove_file(root.join(cache_name(17, pinned)).join("source.archive")).unwrap();
    fs::remove_file(home.join("release")).unwrap();
    std::os::unix::fs::symlink(&outside, home.join("release")).unwrap();
    assert!(matches!(
        inventory::inventory_with(&root, &[(17, pinned)]),
        Err(RuntimeError::UnsafeStorage)
    ));
}

#[test]
fn inventory_reports_a_file_blocking_bin_as_repair_needed_without_aborting_siblings() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let old_bytes = fixture_zip(&[("marker/old", b"old")]);
    let new_bytes = fixture_zip(&[("marker/new", b"new")]);
    let old = pinned_spec(&old_bytes, Format::Zip);
    let new = pinned_spec(&new_bytes, Format::Zip);
    let broken_home = install(&root, &old_bytes, old)
        .java_home()
        .unwrap()
        .to_path_buf();
    install(&root, &new_bytes, new);
    fs::remove_dir_all(broken_home.join("bin")).unwrap();
    fs::write(broken_home.join("bin"), b"not a directory").unwrap();

    let rows = inventory::inventory_with(&root, &[(17, new)]).unwrap();
    assert_eq!(rows.len(), 2);
    let broken = rows
        .iter()
        .find(|generation| generation.archive_sha256 == old.sha256)
        .unwrap();
    let healthy = rows
        .iter()
        .find(|generation| generation.archive_sha256 == new.sha256)
        .unwrap();
    assert_eq!(broken.state, GenerationState::RepairNeeded);
    assert_eq!(healthy.state, GenerationState::Ready);
}

#[test]
fn inventory_reports_missing_parts_as_repair_needed() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let bytes = fixture_zip(&[]);
    let pinned = pinned_spec(&bytes, Format::Zip);
    let home = install(&root, &bytes, pinned)
        .java_home()
        .unwrap()
        .to_path_buf();
    fs::remove_file(home.join(pinned.executable())).unwrap();

    let rows = inventory::inventory_with(&root, &[(17, pinned)]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, GenerationState::RepairNeeded);
    assert_eq!(rows[0].archive_bytes, bytes.len() as u64);
}

#[test]
fn verify_rehashes_the_pinned_generation_and_rejects_same_length_corruption() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let bytes = fixture_zip(&[]);
    let pinned = pinned_spec(&bytes, Format::Zip);
    install(&root, &bytes, pinned);

    let rows = inventory::inventory_with(&root, &[(17, pinned)]).unwrap();
    assert_eq!(rows[0].state, GenerationState::Ready);
    assert!(matches!(
        inventory::verify_with(&root, &rows[0], pinned).unwrap(),
        RuntimeStatus::Ready { .. }
    ));

    let archive = root.join(cache_name(17, pinned)).join("source.archive");
    let mut corrupt = fs::read(&archive).unwrap();
    corrupt[0] ^= 0xff;
    fs::write(&archive, corrupt).unwrap();

    // The cheap inventory path still sees the expected length.
    let rows = inventory::inventory_with(&root, &[(17, pinned)]).unwrap();
    assert_eq!(rows[0].state, GenerationState::Ready);
    assert!(matches!(
        inventory::verify_with(&root, &rows[0], pinned).unwrap(),
        RuntimeStatus::RepairNeeded { .. }
    ));
}

#[test]
fn verify_reports_unsupported_majors_without_touching_storage() {
    let tmp = fixture_root();
    let root = tmp.path().join("runtime");
    let generation = Generation {
        major: 9,
        release: None,
        archive_sha256: DIGEST_A.to_owned(),
        archive_bytes: 0,
        state: GenerationState::Unverified,
        generation_dir: root.join(format!("java-9-{DIGEST_A}")),
    };
    assert!(matches!(
        verify(&root, &generation).unwrap(),
        RuntimeStatus::Unsupported { major: 9 }
    ));
    assert!(!root.exists());
}
