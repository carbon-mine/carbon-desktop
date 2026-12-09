// SPDX-License-Identifier: MPL-2.0

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Zip,
    TarGz,
}

pub(crate) struct Artifact {
    pub(crate) release: &'static str,
    pub(crate) format: Format,
    pub(crate) url: &'static str,
    pub(crate) archive_bytes: u64,
    pub(crate) sha256: &'static str,
}

impl Artifact {
    pub(crate) fn compiler(&self) -> &'static str {
        match self.format {
            Format::Zip => "bin/javac.exe",
            Format::TarGz => "bin/javac",
        }
    }

    pub(crate) fn executable(&self) -> &'static str {
        match self.format {
            Format::Zip => "bin/java.exe",
            Format::TarGz => "bin/java",
        }
    }
}

pub(crate) fn artifact(major: u16) -> Option<&'static Artifact> {
    artifact_for(major, std::env::consts::ARCH, std::env::consts::OS)
}

/// Every pinned major for the current host, paired with its artifact.
pub(crate) fn host_pins() -> Vec<(u16, &'static Artifact)> {
    [17, 21, 25]
        .into_iter()
        .filter_map(|major| artifact(major).map(|spec| (major, spec)))
        .collect()
}

/// Pin lookup for an explicit architecture and OS pair.
///
/// `artifact` passes the compiled-in host triple here, so behaviour is
/// unchanged. Splitting the table out lets tests prove that unsupported
/// architectures, platforms and majors are refused without depending on the
/// host that builds the crate.
pub(crate) fn artifact_for(major: u16, arch: &str, os: &str) -> Option<&'static Artifact> {
    if arch != "x86_64" {
        return None;
    }
    match (major, os) {
        (17, "windows") => Some(&Artifact {
            release: "17.0.21.1+2",
            format: Format::Zip,
            url: "https://github.com/adoptium/temurin17-binaries/releases/download/jdk-17.0.21.1%2B2/OpenJDK17U-jdk_x64_windows_hotspot_17.0.21.1_2.zip",
            archive_bytes: 191_150_540,
            sha256: "eafba0944f777abdc74d5aad16049c9b5a1275b6ce99e2939ba9f7f3e6f08c87",
        }),
        (17, "linux") => Some(&Artifact {
            release: "17.0.21.1+2",
            format: Format::TarGz,
            url: "https://github.com/adoptium/temurin17-binaries/releases/download/jdk-17.0.21.1%2B2/OpenJDK17U-jdk_x64_linux_hotspot_17.0.21.1_2.tar.gz",
            archive_bytes: 193_630_735,
            sha256: "0b0ac5eab6db6abaec68c9913bcddb31321e5da411c45073d520d9c125e6f7b4",
        }),
        (21, "windows") => Some(&Artifact {
            release: "21.0.13.1+2",
            format: Format::Zip,
            url: "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip",
            archive_bytes: 205_447_663,
            sha256: "bbebea1469996b276683c9299c227b294f85c847039c82633218186a4ad4fbf2",
        }),
        (21, "linux") => Some(&Artifact {
            release: "21.0.13.1+2",
            format: Format::TarGz,
            url: "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_linux_hotspot_21.0.13.1_2.tar.gz",
            archive_bytes: 207_869_899,
            sha256: "bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e",
        }),
        (25, "windows") => Some(&Artifact {
            release: "25.0.5.1+2",
            format: Format::Zip,
            url: "https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5.1%2B2/OpenJDK25U-jdk_x64_windows_hotspot_25.0.5.1_2.zip",
            archive_bytes: 141_295_462,
            sha256: "849d380ab0a64d9098e7d3a2de28beb73841c3b255c8284f019ccd8748c5eb5b",
        }),
        (25, "linux") => Some(&Artifact {
            release: "25.0.5.1+2",
            format: Format::TarGz,
            url: "https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5.1%2B2/OpenJDK25U-jdk_x64_linux_hotspot_25.0.5.1_2.tar.gz",
            archive_bytes: 141_362_230,
            sha256: "760f91b22c3efc9bd1b64ff950598231be82928cc807e30691a0e7a2995a62c0",
        }),
        _ => None,
    }
}

// Offline pin-table tests. They never download, extract or touch `~/.carbon`.
// Fixture bytes and archive layout checks live in `crate::tests`; this module
// owns the invariants of the metadata that drives those checks.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{approved_url, archive, cache_name, MAX_ARCHIVE};
    use std::{
        collections::BTreeSet,
        path::{Component, Path},
    };

    /// Written out independently of the table so a silently added, removed or
    /// re-typed pin fails instead of redefining the supported matrix.
    const PINS: [(u16, &str); 6] = [
        (17, "windows"),
        (17, "linux"),
        (21, "windows"),
        (21, "linux"),
        (25, "windows"),
        (25, "linux"),
    ];

    /// Non-x86_64 names, decorated spellings of the supported architecture and
    /// near-misses that a trimmed or case-folded comparison would accept.
    const REFUSED_ARCHES: [&str; 10] = [
        "aarch64", "arm", "arm64", "x86", "i686", "i386", "amd64", "X86_64", "x86_64 ", "",
    ];

    const REFUSED_SYSTEMS: [&str; 10] = [
        "macos", "darwin", "freebsd", "openbsd", "android", "ios", "Windows", "LINUX", "",
        "windows ",
    ];

    /// The verification path compares `hex::encode` output against the pin, so
    /// the pin can only ever be 64 lowercase hex digits.
    fn is_lowercase_sha256(value: &str) -> bool {
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    }

    /// A digest that is a repeated block (or uses very few distinct nibbles)
    /// cannot be a real SHA-256 and would make every verification fail.
    fn is_placeholder_digest(value: &str) -> bool {
        let bytes = value.as_bytes();
        let distinct = bytes.iter().copied().collect::<BTreeSet<u8>>().len();
        distinct < 8
            || (1..=bytes.len() / 2).any(|period| {
                bytes
                    .iter()
                    .enumerate()
                    .all(|(i, byte)| *byte == bytes[i % period])
            })
    }

    /// The initial pin may only come from the Adoptium release endpoint. The
    /// transport additionally allowlists two redirect hosts; a pin must not
    /// name them directly.
    fn pin_url_is_trusted(url: &reqwest::Url) -> bool {
        url.scheme() == "https"
            && url.host_str() == Some("github.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url
                .path()
                .strip_prefix("/adoptium/temurin")
                .is_some_and(|rest| rest.contains("-binaries/releases/download/jdk-"))
    }

    /// Pinned binaries are joined under the verified `home` directory, so they
    /// must be exactly one directory level (`bin`) and one file name.
    fn is_pin_relative_file(value: &str) -> bool {
        let path = Path::new(value);
        let mut parts = path.components();
        matches!(parts.next(), Some(Component::Normal(_)))
            && matches!(parts.next(), Some(Component::Normal(_)))
            && parts.next().is_none()
            && !path.has_root()
            && !value.contains(['\\', ':', '\0'])
    }

    fn is_single_path_component(value: &str) -> bool {
        let mut parts = Path::new(value).components();
        matches!(parts.next(), Some(Component::Normal(_)))
            && parts.next().is_none()
            && !value.contains(['/', '\\', ':', '\0'])
    }

    #[test]
    fn pin_matrix_is_exactly_the_six_x86_64_desktop_pins() {
        let mut found = Vec::new();
        // Scan the whole `u16` space so a pin added at any major is caught
        // here instead of only being visible to the host lookup test.
        for major in 0..=u16::MAX {
            for os in ["windows", "linux"] {
                if artifact_for(major, "x86_64", os).is_some() {
                    found.push((major, os));
                }
            }
        }
        assert_eq!(found, PINS);

        // The architecture guard must refuse before any OS arm can match.
        for arch in REFUSED_ARCHES {
            for (major, os) in PINS {
                assert!(
                    artifact_for(major, arch, os).is_none(),
                    "accepted architecture {arch:?} for Java {major} on {os}"
                );
            }
        }
        // Unsupported OS spellings stay refused for every pinned major.
        for os in REFUSED_SYSTEMS {
            for major in [17u16, 21, 25] {
                assert!(
                    artifact_for(major, "x86_64", os).is_none(),
                    "accepted system {os:?} for Java {major}"
                );
            }
        }
        // Non-pinned majors are refused on both supported systems, including
        // majors adjacent to the pinned ones.
        for major in [0u16, 1, 8, 11, 16, 18, 19, 20, 22, 23, 24, 26, u16::MAX] {
            for os in ["windows", "linux"] {
                assert!(
                    artifact_for(major, "x86_64", os).is_none(),
                    "accepted unsupported major {major} on {os}"
                );
            }
        }
        // Positive controls keep the refusals above from passing vacuously.
        assert!(artifact_for(17, "x86_64", "windows").is_some());
        assert!(artifact_for(25, "x86_64", "linux").is_some());
    }

    #[test]
    fn pin_digests_are_lowercase_sha256_hex_without_placeholders() {
        let mut seen = BTreeSet::new();
        for (major, os) in PINS {
            let spec = artifact_for(major, "x86_64", os).unwrap();
            let digest = spec.sha256;
            assert!(
                is_lowercase_sha256(digest),
                "Java {major} on {os} has a malformed digest: {digest}"
            );
            assert!(
                !is_placeholder_digest(digest),
                "Java {major} on {os} has a placeholder digest: {digest}"
            );
            assert_eq!(
                hex::decode(digest).unwrap().len(),
                32,
                "digest for Java {major} on {os} is not SHA-256: {digest}"
            );
            // Production compares `hex::encode(Sha256::digest(..))` to the pin
            // with `==`, so only this exact spelling can ever verify.
            assert_eq!(hex::encode(hex::decode(digest).unwrap()), digest);
            assert!(seen.insert(digest), "duplicate pin digest {digest}");
        }
        assert_eq!(seen.len(), PINS.len());

        // Negative controls prove the predicates are not vacuous.
        let good = artifact_for(21, "x86_64", "windows").unwrap().sha256;
        let uppercase = good.to_ascii_uppercase();
        let non_hex = format!("{}g", &good[..63]);
        let too_long = format!("{good}\n");
        let zeros = "0".repeat(64);
        let repeated = "0123456789abcdef".repeat(4);
        // Shape-invalid digests: uppercase, short, non-hex and overlong. The
        // all-zero and repeating digests pass the shape check below but must be
        // refused as placeholders.
        for bad in [
            uppercase.as_str(),
            &good[..63],
            non_hex.as_str(),
            too_long.as_str(),
            format!(" {} ", &good[..62]).as_str(),
        ] {
            assert!(
                !is_lowercase_sha256(bad),
                "accepted malformed digest {bad:?}"
            );
        }
        assert!(is_lowercase_sha256(zeros.as_str()));
        assert!(is_lowercase_sha256(repeated.as_str()));
        for placeholder in [
            zeros.as_str(),
            repeated.as_str(),
            "aaaaaaaaaaaaaaaa".repeat(4).as_str(),
        ] {
            assert!(
                is_placeholder_digest(placeholder),
                "accepted placeholder digest {placeholder:?}"
            );
        }
        assert!(!is_placeholder_digest(good));
        // Uppercase can never satisfy the strict comparison production uses.
        assert_ne!(hex::encode(hex::decode(good).unwrap()), uppercase);
    }

    #[test]
    fn pin_urls_name_the_pinned_release_and_pass_the_transport_allowlist() {
        let mut urls = BTreeSet::new();
        for (major, os) in PINS {
            let spec = artifact_for(major, "x86_64", os).unwrap();
            let url = reqwest::Url::parse(spec.url).unwrap();
            assert_eq!(
                url.as_str(),
                spec.url,
                "pin URL was rewritten by the parser"
            );
            assert!(pin_url_is_trusted(&url), "untrusted pin URL {}", spec.url);
            assert!(
                approved_url(&url),
                "pin URL is outside the download allowlist: {}",
                spec.url
            );
            assert_eq!(url.scheme(), "https");
            assert_eq!(url.host_str(), Some("github.com"));
            assert_eq!(url.port(), None);
            assert!(url.username().is_empty());
            assert!(url.password().is_none());
            assert_eq!(url.query(), None);
            assert_eq!(url.fragment(), None);
            assert!(
                spec.url.starts_with(&format!(
                    "https://github.com/adoptium/temurin{major}-binaries/releases/download/jdk-"
                )),
                "pin URL is not the Adoptium release endpoint: {}",
                spec.url
            );
            let release_token = spec.release.replace('+', "%2B");
            assert!(
                url.path()
                    .contains(&format!("/releases/download/jdk-{release_token}/")),
                "pin URL does not name release {}: {}",
                spec.release,
                spec.url
            );
            // A literal `+` in the file name would denote a space to some
            // consumers; the tag and file stem both encode it.
            assert!(!spec.url.contains('+'), "unencoded plus in {}", spec.url);
            assert!(!spec.url.contains(['\\', '\0', ' ']));
            assert!(!url.path().contains(".."));

            let suffix = match spec.format {
                Format::Zip => ".zip",
                Format::TarGz => ".tar.gz",
            };
            let stem = spec.release.replace('+', "_");
            let expected = format!("OpenJDK{major}U-jdk_x64_{os}_hotspot_{stem}{suffix}");
            let segments: Vec<&str> = url.path_segments().unwrap().collect();
            assert_eq!(segments.len(), 6, "unexpected pin URL depth: {}", spec.url);
            assert_eq!(
                segments.last().copied(),
                Some(expected.as_str()),
                "pin file name does not match the release: {}",
                spec.url
            );
            assert!(expected.ends_with(suffix));
            assert!(urls.insert(spec.url), "duplicate pin URL {}", spec.url);
        }
        assert_eq!(urls.len(), PINS.len());
    }

    #[test]
    fn pin_url_predicate_rejects_mutated_origin_scheme_and_credentials() {
        let spec = artifact_for(17, "x86_64", "windows").unwrap();
        let base = spec.url;
        assert!(pin_url_is_trusted(&reqwest::Url::parse(base).unwrap()));
        for candidate in [
            base.replacen("https://", "http://", 1),
            base.replacen("https://", "https://user:secret@", 1),
            base.replacen("github.com", "github.com.example", 1),
            base.replacen("github.com", "www.github.com", 1),
            base.replacen("github.com", "github.com:8443", 1),
            base.replace("github.com", "raw.githubusercontent.com"),
            format!("{base}?download=1"),
            format!("{base}#fragment"),
        ] {
            let url = reqwest::Url::parse(&candidate).unwrap();
            assert!(
                !pin_url_is_trusted(&url) || !approved_url(&url),
                "accepted mutated pin URL {candidate}"
            );
        }
        // Redirect hosts are accepted by the transport but must not become the
        // pin's initial origin.
        let asset =
            reqwest::Url::parse("https://release-assets.githubusercontent.com/assets/1").unwrap();
        assert!(approved_url(&asset));
        assert!(!pin_url_is_trusted(&asset));
    }

    #[test]
    fn pin_java_and_compiler_paths_stay_inside_the_managed_home() {
        for (major, os) in PINS {
            let spec = artifact_for(major, "x86_64", os).unwrap();
            let expected_format = if os == "windows" {
                Format::Zip
            } else {
                Format::TarGz
            };
            assert_eq!(spec.format, expected_format);
            assert_eq!(
                spec.executable(),
                match expected_format {
                    Format::Zip => "bin/java.exe",
                    Format::TarGz => "bin/java",
                }
            );
            assert_eq!(spec.compiler(), spec.executable().replace("java", "javac"));
            for value in [spec.executable(), spec.compiler()] {
                assert!(
                    is_pin_relative_file(value),
                    "pinned path is not a contained relative file: {value:?}"
                );
                assert!(value.starts_with("bin/"));
                let home = Path::new("java-home");
                let resolved = home.join(value);
                assert_eq!(
                    resolved.components().count(),
                    home.components().count() + 2,
                    "pinned path escapes its home directory: {value:?}"
                );
                assert!(resolved.components().all(|part| !matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )));
            }
            // Negative controls for the containment predicate.
            for bad in [
                "/bin/java",
                "../bin/java",
                "bin/../java",
                "bin",
                "bin/lib/java",
                "bin\\java",
                "C:/bin/java",
                "",
            ] {
                assert!(
                    !is_pin_relative_file(bad),
                    "accepted escaping pinned path {bad:?}"
                );
            }
        }
    }

    #[test]
    fn cache_names_are_digest_pinned_single_components() {
        let mut names = BTreeSet::new();
        for (major, os) in PINS {
            let spec = artifact_for(major, "x86_64", os).unwrap();
            let name = cache_name(major, spec);
            assert_eq!(name, format!("java-{major}-{}", spec.sha256));
            assert_eq!(
                name,
                cache_name(major, spec),
                "cache name is not deterministic"
            );
            assert!(
                is_single_path_component(&name),
                "cache name escapes its root: {name:?}"
            );
            assert!(name.ends_with(spec.sha256));
            assert_eq!(name.len(), 64 + "java-".len() + major.to_string().len() + 1);
            assert!(name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'));
            let root = Path::new("root");
            let generation = root.join(&name);
            assert_eq!(generation.parent(), Some(root));
            assert_eq!(
                generation.file_name().and_then(|part| part.to_str()),
                Some(name.as_str())
            );
            assert!(
                names.insert(name),
                "duplicate cache name for Java {major} on {os}"
            );
        }
        assert_eq!(names.len(), PINS.len());

        // The directory changes with the major and with the digest.
        let windows = artifact_for(21, "x86_64", "windows").unwrap();
        let linux = artifact_for(21, "x86_64", "linux").unwrap();
        assert_ne!(cache_name(21, windows), cache_name(17, windows));
        assert_ne!(cache_name(21, windows), cache_name(21, linux));

        for bad in ["", ".", "..", "java/21", "java\\21", "C:java", "java:21"] {
            assert!(
                !is_single_path_component(bad),
                "accepted multi-component cache name {bad:?}"
            );
        }
    }

    #[test]
    fn pin_releases_are_single_safe_archive_roots() {
        for (major, os) in PINS {
            let spec = artifact_for(major, "x86_64", os).unwrap();
            let release = spec.release;
            assert!(!release.is_empty() && release.len() <= 24);
            assert!(
                !release.contains(['/', '\\', ':', '%', '\0', ' ']),
                "release is not a single safe token: {release:?}"
            );
            let (version, build) = release.split_once('+').expect("release lacks a build");
            assert_eq!(build, "2");
            let parts: Vec<&str> = version.split('.').collect();
            assert_eq!(parts.len(), 4, "unexpected release shape {release}");
            assert_eq!(parts[0].parse::<u16>().unwrap(), major);
            assert!(parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())));
            // Entries are registered by stripping `jdk-{release}`, so the whole
            // token must be one safe archive path component.
            let archive_root = format!("jdk-{release}");
            assert!(
                archive::safe_component(&archive_root),
                "release is not a safe archive root: {archive_root:?}"
            );
            assert_eq!(Path::new(&archive_root).components().count(), 1);
        }
    }

    #[test]
    fn pin_archive_sizes_fit_the_bounded_read_path() {
        // Full JDK archives are large; a pin far below this floor would be a
        // truncated or placeholder entry rather than a release.
        const FLOOR: u64 = 64 * 1024 * 1024;
        for (major, os) in PINS {
            let spec = artifact_for(major, "x86_64", os).unwrap();
            assert!(
                (FLOOR..=MAX_ARCHIVE).contains(&spec.archive_bytes),
                "implausible pinned size {} for Java {major} on {os}",
                spec.archive_bytes
            );
        }
    }

    #[test]
    fn host_lookup_matches_this_builds_row_of_the_pin_table() {
        let host_arch = std::env::consts::ARCH;
        let host_os = std::env::consts::OS;
        let host_supported = host_arch == "x86_64" && matches!(host_os, "windows" | "linux");
        for major in 0..=u16::MAX {
            let expected = host_supported && PINS.iter().any(|(pinned, _)| *pinned == major);
            match artifact(major) {
                Some(spec) => {
                    assert!(expected, "unexpected host pin for unsupported Java {major}");
                    let table = artifact_for(major, "x86_64", host_os)
                        .expect("a host pin must exist in the explicit table");
                    assert_eq!(spec.url, table.url);
                    assert_eq!(spec.sha256, table.sha256);
                    assert_eq!(spec.release, table.release);
                    assert_eq!(spec.archive_bytes, table.archive_bytes);
                    assert_eq!(spec.format, table.format);
                    assert!(spec.url.contains(host_os));
                }
                None => assert!(!expected, "missing host pin for Java {major}"),
            }
        }
        assert!(artifact(u16::MAX).is_none());
        assert!(artifact(0).is_none());
    }
}
