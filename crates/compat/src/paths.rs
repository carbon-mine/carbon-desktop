//! Shared instance path vocabulary.
//!
//! Pack import and instance migration both copy untrusted relative paths into
//! one instance's `game` directory. They must agree on which leaves are safe and
//! on how a set of prospective paths is checked for file/directory and
//! case-alias collisions, so the same hostile source cannot be accepted by one
//! entry point and refused by another. This module is the single implementation;
//! callers keep their own content allowlists.

use crate::is_safe_path_component;
use std::collections::BTreeMap;

/// Maximum byte length of one relative instance path.
const MAX_PATH_BYTES: usize = 240;

/// Whether a relative `/`-separated instance path is safe to join to `game`.
///
/// Every component must be a safe ASCII leaf: non-empty, at most 240 bytes,
/// separated by `/` only, without control or bidirectional text, reserved DOS
/// device names, trailing dots or spaces, or non-ASCII bytes. The rule is
/// deliberately conservative because the same name becomes a filesystem leaf.
pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH_BYTES
        && path.is_ascii()
        && path.split('/').all(is_safe_path_component)
}

/// Register one relative path and every directory prefix it implies.
///
/// The registrar refuses an exact duplicate leaf, a pin that first appears as a
/// file and later as a directory, and case-only aliases. `paths` maps the
/// lowercase prefix to the original prefix and whether it is the full path.
/// Entries already inserted stay in `paths` when a later conflict is refused;
/// callers must treat the error as terminal for the whole source.
pub fn register_path(
    paths: &mut BTreeMap<String, (String, bool)>,
    path: &str,
) -> Result<(), String> {
    let mut prefix = String::new();
    for part in path.split('/') {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        let entry = (prefix.clone(), prefix == path);
        if let Some(old) = paths.insert(prefix.to_ascii_lowercase(), entry.clone()) {
            if old != entry || entry.1 {
                return Err("Client paths collide as files, directories or case aliases.".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn paths() -> BTreeMap<String, (String, bool)> {
        BTreeMap::new()
    }

    #[test]
    fn paths_accept_ordinary_relative_leaves_and_refuse_hostile_shapes() {
        for path in [
            "mods/forest.jar",
            "config/forest 1.2.0 (1).json",
            "resourcepacks/a_b-c.d/pack.mcmeta",
        ] {
            assert!(valid_path(path), "{path}");
        }
        for path in [
            "",
            ".",
            "..",
            "/z",
            "a/",
            "a//x",
            "a/../x",
            "a/./x",
            "a\\b",
            "C:/config",
            "x:y",
            "saves/wörld/level.dat",
            "mods/forest.",
            "mods/forest ",
            "mods/CON.jar",
            "mods/com1",
            "mods/forest\u{202e}.jar",
        ] {
            assert!(!valid_path(path), "{path}");
        }
        assert!(valid_path(&"a".repeat(MAX_PATH_BYTES)));
        assert!(!valid_path(&"a".repeat(MAX_PATH_BYTES + 1)));
    }

    #[test]
    fn registrar_accepts_disjoint_files_and_shared_directories() {
        let mut tree = paths();
        register_path(&mut tree, "mods/a.jar").unwrap();
        register_path(&mut tree, "mods/b.jar").unwrap();
        register_path(&mut tree, "mods/nested/c.jar").unwrap();
        register_path(&mut tree, "config/forest.json").unwrap();
        assert_eq!(tree["mods"], ("mods".to_owned(), false));
        assert_eq!(tree["mods/a.jar"], ("mods/a.jar".to_owned(), true));
        assert_eq!(
            tree["mods/nested/c.jar"],
            ("mods/nested/c.jar".to_owned(), true)
        );
    }

    #[test]
    fn registrar_refuses_file_directory_duplicates_and_case_aliases() {
        let mut tree = paths();
        register_path(&mut tree, "mods/a.jar").unwrap();
        assert!(register_path(&mut tree, "mods/a.jar").is_err());
        assert!(register_path(&mut tree, "mods/a.jar/b.txt").is_err());
        assert!(register_path(&mut tree, "mods/A.JAR").is_err());
        assert!(register_path(&mut tree, "mods/A.jar/b.txt").is_err());

        let mut tree = paths();
        register_path(&mut tree, "mods/nested").unwrap();
        assert!(register_path(&mut tree, "mods/nested/a.jar").is_err());
    }
}
