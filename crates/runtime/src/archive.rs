// SPDX-License-Identifier: MPL-2.0
use crate::{
    artifact::{Artifact, Format},
    storage, RuntimeError,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::Path,
};

const MAX_ENTRIES: usize = 4096;
const MAX_EXPANDED: u64 = 768 * 1024 * 1024;
const INVALID: RuntimeError = RuntimeError::Archive("The Java archive has an unsupported layout.");
const LIMIT: RuntimeError = RuntimeError::Archive("The Java archive exceeds the supported limits.");
const UNSAFE_PATH: RuntimeError =
    RuntimeError::Archive("The Java archive contains an unsafe or conflicting path.");
const UNSUPPORTED_ENTRY: RuntimeError =
    RuntimeError::Archive("The Java archive contains an unsupported file or link.");

type Checkpoint<'a> = dyn FnMut() -> Result<(), RuntimeError> + 'a;

#[derive(Clone)]
struct FileRecord {
    bytes: u64,
    executable: bool,
    hash: [u8; 32],
}

struct Node {
    path: String,
    file: Option<FileRecord>,
}

struct Tree<'a> {
    archive_root: String,
    home: &'a Path,
    extract: bool,
    entries: BTreeMap<String, Node>,
    explicit: HashSet<String>,
    links: Vec<(String, String)>,
    expanded: u64,
    check: &'a mut Checkpoint<'a>,
}

pub(crate) fn check_or_extract(
    spec: &Artifact,
    bytes: &[u8],
    home: &Path,
    extract: bool,
    check: &mut Checkpoint<'_>,
) -> Result<(), RuntimeError> {
    if !storage::check_root(home)? {
        return Err(RuntimeError::Integrity);
    }
    let mut tree = Tree {
        archive_root: format!("jdk-{}", spec.release),
        home,
        extract,
        entries: BTreeMap::new(),
        explicit: HashSet::new(),
        links: Vec::new(),
        expanded: 0,
        check,
    };
    match spec.format {
        Format::Zip => tree.zip(bytes)?,
        Format::TarGz => tree.tar(bytes)?,
    }
    tree.complete_links()?;
    tree.expect_file(spec.executable(), spec.format == Format::TarGz)?;
    tree.expect_file(spec.compiler(), spec.format == Format::TarGz)?;
    tree.expect_file("release", false)?;
    tree.expect_file("lib/modules", false)?;
    tree.expect_file("legal/java.base/LICENSE", false)?;
    tree.expect_file("legal/java.base/ASSEMBLY_EXCEPTION", false)?;
    let checked = tree.verify_dir(home, "")?;
    if checked != tree.entries.len() {
        return Err(RuntimeError::Integrity);
    }
    Ok(())
}

impl Tree<'_> {
    fn zip(&mut self, bytes: &[u8]) -> Result<(), RuntimeError> {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
        if zip.len() > MAX_ENTRIES {
            return Err(LIMIT);
        }
        if zip.offset() != 0
            || zip.has_duplicate_names()
            || zip.has_overlapping_entries().map_err(|_| INVALID)?
        {
            return Err(INVALID);
        }
        for i in 0..zip.len() {
            (self.check)()?;
            let mut visit = zip.by_index(i).map_err(|_| INVALID)?;
            let raw = std::str::from_utf8(visit.name_raw()).map_err(|_| UNSAFE_PATH)?;
            let dir = visit.is_dir();
            let mode = visit.unix_mode().unwrap_or(0);
            let kind = mode & 0o170000;
            if visit.encrypted()
                || mode & 0o7000 != 0
                || !(kind == 0 || dir && kind == 0o040000 || !dir && kind == 0o100000)
            {
                return Err(UNSUPPORTED_ENTRY);
            }
            let path = self.register(raw)?;
            if dir && visit.size() == 0 {
                self.directory(&path)?;
            } else if dir || path.is_empty() {
                return Err(INVALID);
            } else {
                self.file(&path, visit.size(), mode & 0o111 != 0, &mut visit)?;
            }
        }
        Ok(())
    }

    fn tar(&mut self, bytes: &[u8]) -> Result<(), RuntimeError> {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
        for item in archive.entries().map_err(|_| INVALID)? {
            (self.check)()?;
            let mut visit = item.map_err(|_| INVALID)?;
            let raw = visit.path_bytes();
            let path = self.register(std::str::from_utf8(&raw).map_err(|_| UNSAFE_PATH)?)?;
            let kind = visit.header().entry_type();
            if kind.is_dir() && visit.size() == 0 {
                self.directory(&path)?;
            } else if kind.is_file() && !path.is_empty() {
                let mode = visit.header().mode().map_err(|_| INVALID)?;
                if mode & 0o7000 != 0 {
                    return Err(UNSUPPORTED_ENTRY);
                }
                self.file(&path, visit.size(), mode & 0o111 != 0, &mut visit)?;
            } else if kind.is_symlink() && visit.size() == 0 {
                let link = visit.link_name_bytes().ok_or(UNSUPPORTED_ENTRY)?;
                let link = std::str::from_utf8(&link).map_err(|_| UNSUPPORTED_ENTRY)?;
                let target = legal_link(&path, link).ok_or(UNSUPPORTED_ENTRY)?;
                // Claim the path now so a later entry cannot descend through it.
                self.insert_file(&path, None)?;
                self.links.push((path, target));
            } else {
                return Err(UNSUPPORTED_ENTRY);
            }
        }
        Ok(())
    }

    fn register(&mut self, raw: &str) -> Result<String, RuntimeError> {
        if raw.len() > 240 || self.explicit.len() >= MAX_ENTRIES {
            return Err(LIMIT);
        }
        let raw = raw.strip_suffix('/').unwrap_or(raw);
        let path = if raw == self.archive_root {
            ""
        } else {
            raw.strip_prefix(self.archive_root.as_str())
                .and_then(|path| path.strip_prefix('/'))
                .filter(|path| path.split('/').all(safe_component))
                .ok_or(UNSAFE_PATH)?
        };
        if !self.explicit.insert(path.to_ascii_lowercase()) {
            return Err(UNSAFE_PATH);
        }
        Ok(path.to_owned())
    }

    fn directory(&mut self, path: &str) -> Result<(), RuntimeError> {
        if path.is_empty() {
            return Ok(());
        }
        self.claim_directory(path)?;
        if self.extract {
            fs::create_dir_all(self.home.join(path))?;
        }
        Ok(())
    }

    fn claim_directory(&mut self, path: &str) -> Result<(), RuntimeError> {
        let key = path.to_ascii_lowercase();
        if let Some(node) = self.entries.get(&key) {
            if node.path == path
                && node.file.is_none()
                && !self.links.iter().any(|(p, _)| p == path)
            {
                return Ok(());
            }
            return Err(UNSAFE_PATH);
        }
        if let Some((parent, _)) = path.rsplit_once('/') {
            self.claim_directory(parent)?;
        }
        if self.entries.len() >= MAX_ENTRIES {
            return Err(LIMIT);
        }
        self.entries.insert(
            key,
            Node {
                path: path.to_owned(),
                file: None,
            },
        );
        Ok(())
    }

    fn insert_file(&mut self, path: &str, record: Option<FileRecord>) -> Result<(), RuntimeError> {
        if let Some((parent, _)) = path.rsplit_once('/') {
            self.directory(parent)?;
        }
        if self.entries.len() >= MAX_ENTRIES {
            return Err(LIMIT);
        }
        let key = path.to_ascii_lowercase();
        if self.entries.contains_key(&key) {
            return Err(UNSAFE_PATH);
        }
        self.entries.insert(
            key,
            Node {
                path: path.to_owned(),
                file: record,
            },
        );
        Ok(())
    }

    fn file(
        &mut self,
        path: &str,
        size: u64,
        executable: bool,
        reader: &mut dyn Read,
    ) -> Result<(), RuntimeError> {
        self.account_bytes(size)?;
        self.insert_file(path, None)?;
        let file = self
            .extract
            .then(|| File::create_new(self.home.join(path)))
            .transpose()?;
        let hash = check_file(reader, size, file, executable, self.check)?;
        self.entries
            .get_mut(&path.to_ascii_lowercase())
            .ok_or(INVALID)?
            .file = Some(FileRecord {
            bytes: size,
            executable,
            hash,
        });
        Ok(())
    }

    fn account_bytes(&mut self, size: u64) -> Result<(), RuntimeError> {
        self.expanded = self
            .expanded
            .checked_add(size)
            .filter(|sum| *sum <= MAX_EXPANDED)
            .ok_or(LIMIT)?;
        Ok(())
    }

    fn complete_links(&mut self) -> Result<(), RuntimeError> {
        for (path, target) in std::mem::take(&mut self.links) {
            (self.check)()?;
            let record = self
                .entries
                .get(&target.to_ascii_lowercase())
                .filter(|node| node.path == target)
                .and_then(|node| node.file.clone())
                .filter(|record| !record.executable && record.bytes <= 256 * 1024)
                .ok_or(UNSUPPORTED_ENTRY)?;
            self.account_bytes(record.bytes)?;
            if self.extract {
                let mut original = storage::open_regular(&self.home.join(target), false)?;
                let file = File::create_new(self.home.join(&path))?;
                let hash = check_file(&mut original, record.bytes, Some(file), false, self.check)?;
                if hash != record.hash {
                    return Err(RuntimeError::Integrity);
                }
            }
            self.entries
                .get_mut(&path.to_ascii_lowercase())
                .ok_or(INVALID)?
                .file = Some(record);
        }
        Ok(())
    }

    fn expect_file(&self, path: &str, executable: bool) -> Result<(), RuntimeError> {
        self.entries
            .get(&path.to_ascii_lowercase())
            .filter(|node| node.path == path)
            .and_then(|node| node.file.as_ref())
            .filter(|file| file.bytes > 0 && (!executable || file.executable))
            .map(|_| ())
            .ok_or(INVALID)
    }

    fn verify_dir(&mut self, dir: &Path, prefix: &str) -> Result<usize, RuntimeError> {
        let mut checked = 0;
        for item in fs::read_dir(dir)? {
            (self.check)()?;
            let item = item?;
            let name = item.file_name();
            let name = name.to_str().ok_or(RuntimeError::Integrity)?;
            let rel = format!("{prefix}{name}");
            let expected = self
                .entries
                .get(&rel.to_ascii_lowercase())
                .filter(|node| node.path == rel)
                .ok_or(RuntimeError::Integrity)?;
            let path = item.path();
            let meta = fs::symlink_metadata(&path)?;
            if storage::is_link(&meta) {
                return Err(RuntimeError::Integrity);
            }
            checked += 1;
            if let Some(record) = expected.file.clone() {
                let mut file = storage::open_regular(&path, false)?;
                let meta = file.metadata()?;
                if meta.len() != record.bytes
                    || !matches_mode(&meta, record.executable)
                    || check_file(&mut file, record.bytes, None, false, self.check)? != record.hash
                {
                    return Err(RuntimeError::Integrity);
                }
            } else if meta.is_dir() {
                checked += self.verify_dir(&path, &format!("{rel}/"))?;
            } else {
                return Err(RuntimeError::Integrity);
            }
        }
        if self.extract {
            storage::sync_dir(dir)?;
        }
        Ok(checked)
    }
}

pub(crate) fn safe_component(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with('.')
        || !part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.+".contains(&c))
    {
        return false;
    }
    let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        })
}

pub(crate) fn legal_link(path: &str, target: &str) -> Option<String> {
    let mut parts = path.split('/');
    if parts.next()? != "legal" || parts.next()? == "java.base" {
        return None;
    }
    let name = parts.next()?;
    if parts.next().is_some()
        || !matches!(
            name,
            "LICENSE" | "ADDITIONAL_LICENSE_INFO" | "ASSEMBLY_EXCEPTION" | "cldr.md"
        )
        || target != format!("../java.base/{name}")
    {
        return None;
    }
    Some(format!("legal/java.base/{name}"))
}

fn check_file(
    reader: &mut dyn Read,
    size: u64,
    mut output: Option<File>,
    executable: bool,
    check: &mut Checkpoint<'_>,
) -> Result<[u8; 32], RuntimeError> {
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut left = size;
    loop {
        check()?;
        let step = (left + 1).min(buf.len() as u64) as usize;
        let count = reader.read(&mut buf[..step])?;
        if count == 0 {
            break;
        }
        left = left
            .checked_sub(count as u64)
            .ok_or(RuntimeError::Integrity)?;
        hash.update(&buf[..count]);
        if let Some(file) = &mut output {
            file.write_all(&buf[..count])?;
        }
    }
    if left != 0 {
        return Err(RuntimeError::Integrity);
    }
    if let Some(file) = output {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(private_mode(executable)))?;
        }
        #[cfg(not(unix))]
        let _ = executable;
        file.sync_all()?;
    }
    Ok(hash.finalize().into())
}

#[cfg(unix)]
fn private_mode(executable: bool) -> u32 {
    if executable {
        0o700
    } else {
        0o600
    }
}

fn matches_mode(_meta: &fs::Metadata, _executable: bool) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        _meta.permissions().mode() & 0o7777 == private_mode(_executable)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

// These tests are synthetic and offline. They exercise archive bounds, entry
// refusal and staging isolation in disposable tempdir roots; they never
// download a JDK, publish a runtime or launch a JVM.
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};
    use std::io::{Cursor, Write};
    use std::path::PathBuf;
    use zip::write::SimpleFileOptions;

    const RELEASE: &str = "17.0.test+1";

    fn fixture_root() -> tempfile::TempDir {
        // Match the crate fixtures: canonicalize the temp parent so a host
        // alias cannot make the private-root checks fail for the wrong reason.
        let parent = std::env::temp_dir().canonicalize().unwrap();
        tempfile::tempdir_in(parent).unwrap()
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

    fn archive_root() -> String {
        format!("jdk-{RELEASE}")
    }

    fn zip_archive(entries: impl IntoIterator<Item = (String, Vec<u8>, u32)>) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content, mode) in entries {
            writer
                .start_file(name, SimpleFileOptions::default().unix_permissions(mode))
                .unwrap();
            writer.write_all(&content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn complete_zip(extra: impl IntoIterator<Item = (String, Vec<u8>, u32)>) -> Vec<u8> {
        let root = archive_root();
        zip_archive(
            required("bin/java.exe")
                .into_iter()
                .map(|(name, content)| (format!("{root}/{name}"), content.to_vec(), 0o644))
                .chain(extra),
        )
    }

    fn zip_with_symlink(name: &str, target: &str) -> Vec<u8> {
        let root = archive_root();
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (file, content) in required("bin/java.exe") {
            writer
                .start_file(
                    format!("{root}/{file}"),
                    SimpleFileOptions::default().unix_permissions(0o644),
                )
                .unwrap();
            writer.write_all(content).unwrap();
        }
        writer
            .add_symlink(
                format!("{root}/{name}"),
                target,
                SimpleFileOptions::default(),
            )
            .unwrap();
        writer.finish().unwrap().into_inner()
    }

    fn complete_tar(links: &[(&str, &str)]) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(encoder);
        let root = archive_root();
        for (name, content) in required("bin/java") {
            let mut header = tar::Header::new_gnu();
            header.set_mode(if name.starts_with("bin/") {
                0o755
            } else {
                0o644
            });
            header.set_size(content.len() as u64);
            tar.append_data(&mut header, format!("{root}/{name}"), content)
                .unwrap();
        }
        for (name, target) in links {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_mode(0o777);
            header.set_size(0);
            tar.append_link(&mut header, format!("{root}/{name}"), target)
                .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn complete_tar_with(
        kind: tar::EntryType,
        name: &str,
        mode: u32,
        target: Option<&str>,
    ) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(encoder);
        let root = archive_root();
        for (file, content) in required("bin/java") {
            let mut header = tar::Header::new_gnu();
            header.set_mode(if file.starts_with("bin/") {
                0o755
            } else {
                0o644
            });
            header.set_size(content.len() as u64);
            tar.append_data(&mut header, format!("{root}/{file}"), content)
                .unwrap();
        }
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_mode(mode);
        header.set_size(0);
        header.set_path(format!("{root}/{name}")).unwrap();
        if let Some(target) = target {
            header.set_link_name(target).unwrap();
        }
        header.set_cksum();
        tar.append(&header, std::io::empty()).unwrap();
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn fixture_spec(bytes: &[u8], format: Format) -> Artifact {
        Artifact {
            release: RELEASE,
            format,
            url: "https://github.com/adoptium",
            archive_bytes: bytes.len() as u64,
            sha256: Box::leak(hex::encode(Sha256::digest(bytes)).into_boxed_str()),
        }
    }

    fn extract(spec: &Artifact, bytes: &[u8], home: &Path) -> Result<(), RuntimeError> {
        check_or_extract(spec, bytes, home, true, &mut || Ok(()))
    }

    fn message<T: std::fmt::Debug>(result: Result<T, RuntimeError>) -> String {
        result.unwrap_err().to_string()
    }

    fn fresh_home(tmp: &tempfile::TempDir, index: usize) -> PathBuf {
        let home = tmp.path().join(format!("home-{index}"));
        fs::create_dir(&home).unwrap();
        home
    }

    #[test]
    fn extracts_a_complete_zip_into_a_tempdir_home() {
        let tmp = fixture_root();
        let home = fresh_home(&tmp, 0);
        let bytes = complete_zip(std::iter::empty());
        let spec = fixture_spec(&bytes, Format::Zip);
        extract(&spec, &bytes, &home).unwrap();
        assert_eq!(
            fs::read(home.join("bin/java.exe")).unwrap(),
            b"inert java witness"
        );
        assert_eq!(
            fs::read(home.join("legal/java.base/LICENSE")).unwrap(),
            b"license witness"
        );
    }

    #[test]
    fn tree_budgets_reject_overlong_paths_extra_nodes_and_expansion() {
        let tmp = fixture_root();
        let root = archive_root();
        let mut checkpoint = || Ok(());
        let mut tree = Tree {
            archive_root: root.clone(),
            home: tmp.path(),
            extract: false,
            entries: BTreeMap::new(),
            explicit: HashSet::new(),
            links: Vec::new(),
            expanded: 0,
            check: &mut checkpoint,
        };

        let overlong = format!("{root}/{}", "a".repeat(240));
        assert_eq!(message(tree.register(&overlong)), LIMIT.to_string());

        for index in 0..MAX_ENTRIES {
            tree.register(&format!("{root}/lib/node{index}")).unwrap();
        }
        assert_eq!(
            message(tree.register(&format!("{root}/lib/overflow"))),
            LIMIT.to_string()
        );

        tree.expanded = 0;
        tree.account_bytes(MAX_EXPANDED).unwrap();
        assert_eq!(message(tree.account_bytes(1)), LIMIT.to_string());
        tree.expanded = 0;
        tree.account_bytes(1).unwrap();
        assert_eq!(message(tree.account_bytes(u64::MAX)), LIMIT.to_string());
    }

    #[test]
    fn zip_refuses_traversal_absolute_and_outside_root_paths() {
        let tmp = fixture_root();
        let root = archive_root();
        let cases = [
            format!("{root}/../escape"),
            format!("{root}/lib/../../escape"),
            "/etc/passwd".to_owned(),
            "jdk-other/release".to_owned(),
            format!("{root}/bin/JAVA.EXE"),
        ];
        for (index, name) in cases.into_iter().enumerate() {
            let home = fresh_home(&tmp, index);
            let bytes = complete_zip([(name.clone(), b"bad".to_vec(), 0o644)]);
            let spec = fixture_spec(&bytes, Format::Zip);
            assert_eq!(
                message(extract(&spec, &bytes, &home)),
                UNSAFE_PATH.to_string(),
                "accepted unsafe entry {name}"
            );
            assert!(!home.join("escape").exists());
        }
    }

    #[test]
    fn zip_refuses_symlink_entries() {
        let tmp = fixture_root();
        let home = fresh_home(&tmp, 0);
        let bytes = zip_with_symlink("bin/evil", "../../etc/passwd");
        let spec = fixture_spec(&bytes, Format::Zip);
        assert_eq!(
            message(extract(&spec, &bytes, &home)),
            UNSUPPORTED_ENTRY.to_string()
        );
    }

    #[test]
    fn tar_refuses_symlink_escapes_hardlinks_and_special_files() {
        let tmp = fixture_root();
        for (index, target) in ["../../etc/passwd", "/etc/passwd"].into_iter().enumerate() {
            let home = fresh_home(&tmp, index);
            let bytes = complete_tar(&[("bin/alternate", target)]);
            let spec = fixture_spec(&bytes, Format::TarGz);
            assert_eq!(
                message(extract(&spec, &bytes, &home)),
                UNSUPPORTED_ENTRY.to_string(),
                "accepted symlink target {target}"
            );
        }

        let home = fresh_home(&tmp, 2);
        let bytes = complete_tar(&[("legal/java.sql/LICENSE", "../java.base/ASSEMBLY_EXCEPTION")]);
        let spec = fixture_spec(&bytes, Format::TarGz);
        assert_eq!(
            message(extract(&spec, &bytes, &home)),
            UNSUPPORTED_ENTRY.to_string()
        );

        let home = fresh_home(&tmp, 3);
        let target = format!("{}/release", archive_root());
        let bytes = complete_tar_with(tar::EntryType::Link, "lib/hardlink", 0o644, Some(&target));
        let spec = fixture_spec(&bytes, Format::TarGz);
        assert_eq!(
            message(extract(&spec, &bytes, &home)),
            UNSUPPORTED_ENTRY.to_string()
        );

        let home = fresh_home(&tmp, 4);
        let bytes = complete_tar_with(tar::EntryType::Char, "lib/device", 0o644, None);
        let spec = fixture_spec(&bytes, Format::TarGz);
        assert_eq!(
            message(extract(&spec, &bytes, &home)),
            UNSUPPORTED_ENTRY.to_string()
        );

        let home = fresh_home(&tmp, 5);
        let bytes = complete_tar_with(tar::EntryType::Regular, "lib/setuid", 0o4755, None);
        let spec = fixture_spec(&bytes, Format::TarGz);
        assert_eq!(
            message(extract(&spec, &bytes, &home)),
            UNSUPPORTED_ENTRY.to_string()
        );
    }

    #[test]
    fn tar_recreates_allowlisted_legal_links_as_regular_files() {
        let tmp = fixture_root();
        let home = fresh_home(&tmp, 0);
        let bytes = complete_tar(&[("legal/java.sql/LICENSE", "../java.base/LICENSE")]);
        let spec = fixture_spec(&bytes, Format::TarGz);
        extract(&spec, &bytes, &home).unwrap();
        let copy = home.join("legal/java.sql/LICENSE");
        assert_eq!(fs::read(&copy).unwrap(), b"license witness");
        assert!(!storage::is_link(&fs::symlink_metadata(&copy).unwrap()));
    }

    #[test]
    fn refuses_archives_with_missing_required_files_or_conflicting_layout() {
        let tmp = fixture_root();
        let root = archive_root();

        let home = fresh_home(&tmp, 0);
        let bytes = zip_archive([(format!("{root}/release"), b"release only".to_vec(), 0o644)]);
        let spec = fixture_spec(&bytes, Format::Zip);
        assert_eq!(message(extract(&spec, &bytes, &home)), INVALID.to_string());

        let home = fresh_home(&tmp, 1);
        let bytes = complete_zip([(
            format!("{root}/lib/modules/child"),
            b"child".to_vec(),
            0o644,
        )]);
        let spec = fixture_spec(&bytes, Format::Zip);
        assert_eq!(
            message(extract(&spec, &bytes, &home)),
            UNSAFE_PATH.to_string()
        );
    }

    #[test]
    fn failed_extraction_is_confined_to_a_disposable_stage_and_cleaned_up() {
        let tmp = fixture_root();
        let stage = tempfile::Builder::new()
            .prefix(".stage-java-17-")
            .rand_bytes(12)
            .tempdir_in(tmp.path())
            .unwrap();
        let stage_path = stage.path().to_path_buf();
        let home = stage_path.join("candidate").join("home");
        fs::create_dir_all(&home).unwrap();

        let bytes = complete_zip([(
            format!("{}/../escape", archive_root()),
            b"bad".to_vec(),
            0o644,
        )]);
        let spec = fixture_spec(&bytes, Format::Zip);
        assert_eq!(
            message(extract(&spec, &bytes, &home)),
            UNSAFE_PATH.to_string()
        );

        // Files written before the refusal stay inside the disposable stage.
        assert_eq!(
            fs::read(home.join("bin/java.exe")).unwrap(),
            b"inert java witness"
        );
        assert!(!tmp.path().join("escape").exists());
        assert!(!tmp.path().join("candidate").exists());

        drop(stage);
        assert!(!stage_path.exists());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn cancellation_during_extraction_stays_inside_the_disposable_stage() {
        let tmp = fixture_root();
        let stage = tempfile::Builder::new()
            .prefix(".stage-java-17-")
            .rand_bytes(12)
            .tempdir_in(tmp.path())
            .unwrap();
        let stage_path = stage.path().to_path_buf();
        let home = stage_path.join("candidate").join("home");
        fs::create_dir_all(&home).unwrap();

        let bytes = complete_zip(std::iter::empty());
        let spec = fixture_spec(&bytes, Format::Zip);
        let mut checks = 0;
        let result = check_or_extract(&spec, &bytes, &home, true, &mut || {
            checks += 1;
            if checks < 3 {
                Ok(())
            } else {
                Err(RuntimeError::Cancelled)
            }
        });
        assert!(matches!(result, Err(RuntimeError::Cancelled)));
        drop(stage);
        assert!(!stage_path.exists());
    }
}
