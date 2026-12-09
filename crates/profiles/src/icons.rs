// SPDX-License-Identifier: MPL-2.0
//! Original Carbon instance artwork for the desktop launcher.
use super::{storage, Profile};
use std::path::Path;
use uuid::Uuid;

pub struct InstanceIcon {
    pub id: &'static str,
    pub label: &'static str,
    pub png: &'static [u8],
}

macro_rules! icon {
    ($id:literal, $label:literal) => {
        InstanceIcon {
            id: $id,
            label: $label,
            png: include_bytes!(concat!(
                "../../../design-system/instance-icons/",
                $id,
                ".png"
            )),
        }
    };
}

pub fn catalog() -> &'static [InstanceIcon] {
    &[
        icon!("block", "Meadow block"),
        icon!("fox", "Red fox"),
        icon!("frog", "Pond frog"),
        icon!("pack", "Field pack"),
        icon!("pine", "Pine"),
        icon!("golem", "Copper golem"),
        icon!("pickaxe", "Prism pick"),
        icon!("beacon", "Beacon"),
        icon!("ember", "Campfire"),
        icon!("potion", "Elixir"),
        icon!("gear", "Copper gear"),
        icon!("crystal", "Amethyst"),
        icon!("summit", "Alpine peak"),
        icon!("compass", "Compass"),
        icon!("tome", "Spellbook"),
        icon!("mooncap", "Mooncap"),
    ]
}

fn known(id: &str) -> Option<&'static InstanceIcon> {
    catalog().iter().find(|icon| icon.id == id)
}

fn automatic(profile: &Profile) -> &'static InstanceIcon {
    let id = if profile.server_address.is_some() {
        "beacon"
    } else if profile.imported_pack.is_some() {
        "pack"
    } else {
        "block"
    };
    known(id).expect("required automatic icon")
}

pub fn displayed(profile: &Profile) -> &'static InstanceIcon {
    profile
        .icon_id
        .as_deref()
        .and_then(known)
        .unwrap_or_else(|| automatic(profile))
}

/// A picker owns its draft until Save. Unknown future IDs survive opening and cancelling the picker.
#[derive(Clone)]
pub struct IconDraft {
    profile_id: Uuid,
    automatic: &'static InstanceIcon,
    original: Option<String>,
    selected: Option<String>,
}

impl IconDraft {
    pub fn new(profile: &Profile) -> Self {
        Self {
            profile_id: profile.id,
            automatic: automatic(profile),
            original: profile.icon_id.clone(),
            selected: profile.icon_id.clone(),
        }
    }

    pub fn selected_index(&self) -> usize {
        catalog()
            .iter()
            .position(|icon| Some(icon.id) == self.selected.as_deref())
            .map_or(0, |index| index + 1)
    }

    pub fn choose(&mut self, index: usize) {
        if index == 0 {
            self.selected = None;
        } else if let Some(icon) = catalog().get(index - 1) {
            self.selected = Some(icon.id.to_owned());
        }
    }

    pub fn preview(&self) -> &'static InstanceIcon {
        self.selected
            .as_deref()
            .and_then(known)
            .unwrap_or(self.automatic)
    }

    pub fn unavailable_choice(&self) -> bool {
        self.selected
            .as_deref()
            .is_some_and(|id| known(id).is_none())
    }

    pub fn changed(&self) -> bool {
        self.original != self.selected
    }

    pub fn save(&self, root: &Path) -> Result<Profile, String> {
        set_icon(
            root,
            self.profile_id,
            self.original.as_deref(),
            self.selected.as_deref(),
        )
    }
}

/// Compare only this preference under the existing library write lock. Preserve newer unrelated edits.
pub fn set_icon(
    root: &Path,
    id: Uuid,
    expected: Option<&str>,
    choice: Option<&str>,
) -> Result<Profile, String> {
    let (_lock, mut library) = storage::open(root)?;
    let index = library.position(id)?;
    let original = &library.profiles[index];
    if original.icon_id.as_deref() != expected {
        return Err("This instance’s icon changed in another window. Reopen the picker to use the latest choice.".into());
    }
    if choice == expected {
        return Ok(original.clone());
    }
    if choice.is_some_and(|id| known(id).is_none()) {
        return Err("Choose an icon from the built-in collection.".into());
    }
    library.profiles[index].icon_id = choice.map(str::to_owned);
    storage::save(&root.join("personal"), &library)?;
    Ok(library.profiles[index].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{change, list, ImportedPack, ProfileAction, ServerAddress, VanillaVersion};
    use std::{collections::HashSet, fs, path::Path};
    use uuid::Uuid;

    fn synthetic_profile() -> Profile {
        Profile {
            icon_id: None,
            imported_pack: None,
            server_address: None,
            id: Uuid::new_v4(),
            name: "Synthetic survival".into(),
            version: VanillaVersion::Release26_3,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    fn synthetic_pack(name: &str) -> ImportedPack {
        ImportedPack {
            name: name.into(),
            loader: None,
            pending_files: 0,
        }
    }

    fn create_profile(root: &Path) -> Profile {
        change(
            root,
            ProfileAction::Create {
                name: "Synthetic survival".into(),
                version: VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )
        .unwrap()
        .remove(0)
    }

    fn catalog_index(id: &str) -> usize {
        catalog()
            .iter()
            .position(|icon| icon.id == id)
            .unwrap_or_else(|| panic!("missing catalog icon {id}"))
            + 1
    }

    /// Rewrite the persisted preference directly so tests can model records written by
    /// another launcher version, including IDs this build no longer knows.
    fn write_icon_id(root: &Path, id: Uuid, value: Option<&str>) {
        let path = root.join("personal").join("profiles.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let wanted = id.to_string();
        let profile = json["profiles"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|profile| profile["id"].as_str() == Some(wanted.as_str()))
            .expect("profile row");
        match value {
            Some(icon) => profile["iconId"] = serde_json::Value::String(icon.into()),
            None => {
                profile.as_object_mut().unwrap().remove("iconId");
            }
        }
        fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    }

    fn assert_bounded_png(id: &str, png: &[u8]) {
        const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
        assert!(png.len() >= 33, "{id} PNG is truncated");
        assert!(png.len() <= 64 * 1024, "{id} PNG exceeds the asset budget");
        assert_eq!(&png[..8], SIGNATURE, "{id} PNG signature");
        assert_eq!(
            u32::from_be_bytes(png[8..12].try_into().unwrap()),
            13,
            "{id} IHDR length"
        );
        assert_eq!(&png[12..16], b"IHDR", "{id} first chunk");
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert_eq!(width, height, "{id} icons are square");
        assert!((16..=512).contains(&width), "{id} width {width}");
        assert!((16..=512).contains(&height), "{id} height {height}");
    }

    #[test]
    fn catalog_ids_are_unique_portable_stems_and_pngs_have_bounded_headers() {
        let icons = catalog();
        assert_eq!(icons.len(), 16);
        let mut ids = HashSet::new();
        let mut labels = HashSet::new();
        for icon in icons {
            assert!(ids.insert(icon.id), "duplicate icon ID {}", icon.id);
            assert!(
                labels.insert(icon.label),
                "duplicate icon label {}",
                icon.label
            );
            assert!(!icon.id.is_empty());
            assert!(
                icon.id.chars().all(|c| c.is_ascii_lowercase()),
                "{} is not a portable asset stem",
                icon.id
            );
            assert!(!icon.label.trim().is_empty());
            assert_bounded_png(icon.id, icon.png);
        }
    }

    #[test]
    fn only_exact_catalog_ids_resolve_to_builtin_artwork() {
        for icon in catalog() {
            assert_eq!(known(icon.id).map(|found| found.id), Some(icon.id));
        }
        for id in [
            "",
            "block.png",
            "../block",
            "..\\block",
            "instances/block",
            "C:\\block.png",
            "Block",
            " block",
            "block ",
            "future-icon",
        ] {
            assert!(known(id).is_none(), "{id:?} must not resolve");
        }
    }

    #[test]
    fn automatic_icon_follows_server_binding_then_imported_pack_then_default() {
        let mut profile = synthetic_profile();
        assert_eq!(automatic(&profile).id, "block");
        profile.imported_pack = Some(synthetic_pack("Synthetic pack"));
        assert_eq!(automatic(&profile).id, "pack");
        profile.server_address = Some(ServerAddress::parse("play.example.org").unwrap());
        assert_eq!(automatic(&profile).id, "beacon");
        profile.imported_pack = None;
        assert_eq!(automatic(&profile).id, "beacon");
        profile.server_address = None;
        assert_eq!(automatic(&profile).id, "block");
    }

    #[test]
    fn displayed_prefers_known_choices_and_falls_back_for_unknown_or_blank() {
        let mut profile = synthetic_profile();
        for icon in catalog() {
            profile.icon_id = Some(icon.id.to_owned());
            assert_eq!(displayed(&profile).id, icon.id);
        }
        profile.server_address = Some(ServerAddress::parse("play.example.org").unwrap());
        for choice in ["future-icon", "block.png", "", "Block"] {
            profile.icon_id = Some(choice.to_owned());
            assert_eq!(displayed(&profile).id, "beacon", "{choice:?}");
        }
        profile.icon_id = None;
        assert_eq!(displayed(&profile).id, "beacon");
        profile.imported_pack = Some(synthetic_pack("Synthetic pack"));
        assert_eq!(displayed(&profile).id, "beacon");
        profile.server_address = None;
        assert_eq!(displayed(&profile).id, "pack");
    }

    #[test]
    fn draft_index_covers_automatic_choices_and_ignores_out_of_range_choices() {
        let mut draft = IconDraft::new(&synthetic_profile());
        assert_eq!(draft.selected_index(), 0);
        assert_eq!(draft.preview().id, "block");
        for (offset, icon) in catalog().iter().enumerate() {
            draft.choose(offset + 1);
            assert_eq!(draft.selected_index(), offset + 1);
            assert_eq!(draft.preview().id, icon.id);
            assert!(draft.changed());
        }
        let last = catalog().last().unwrap().id;
        draft.choose(catalog().len() + 1);
        assert_eq!(draft.selected_index(), catalog().len());
        assert_eq!(draft.preview().id, last);
        draft.choose(usize::MAX);
        assert_eq!(draft.selected_index(), catalog().len());
        assert_eq!(draft.preview().id, last);
        draft.choose(0);
        assert_eq!(draft.selected_index(), 0);
        assert_eq!(draft.preview().id, "block");
        assert!(!draft.changed());
    }

    #[test]
    fn draft_marks_future_icons_unavailable_without_losing_them_until_changed() {
        let mut profile = synthetic_profile();
        profile.icon_id = Some("future-icon".into());
        let mut draft = IconDraft::new(&profile);
        assert_eq!(draft.selected_index(), 0);
        assert!(draft.unavailable_choice());
        assert!(!draft.changed());
        assert_eq!(draft.preview().id, "block");
        draft.choose(catalog_index("fox"));
        assert!(!draft.unavailable_choice());
        assert!(draft.changed());
        assert_eq!(draft.preview().id, "fox");
        draft.choose(0);
        assert!(!draft.unavailable_choice());
        assert!(draft.changed());
        assert_eq!(draft.preview().id, "block");
    }

    #[test]
    fn draft_preview_snapshots_the_automatic_icon_when_opened() {
        let mut profile = synthetic_profile();
        let draft = IconDraft::new(&profile);
        profile.server_address = Some(ServerAddress::parse("play.example.org").unwrap());
        assert_eq!(draft.preview().id, "block");
        assert_eq!(IconDraft::new(&profile).preview().id, "beacon");
        profile.server_address = None;
        profile.imported_pack = Some(synthetic_pack("Synthetic pack"));
        assert_eq!(draft.preview().id, "block");
        assert_eq!(IconDraft::new(&profile).preview().id, "pack");
    }

    #[test]
    fn draft_save_preserves_an_unchanged_future_icon() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root);
        write_icon_id(&root, profile.id, Some("future-icon"));
        let stored = list(&root).unwrap().remove(0);
        assert_eq!(stored.icon_id.as_deref(), Some("future-icon"));
        let draft = IconDraft::new(&stored);
        assert!(!draft.changed());
        assert!(draft.unavailable_choice());
        let saved = draft.save(&root).unwrap();
        assert_eq!(saved, stored);
        assert_eq!(
            list(&root).unwrap()[0].icon_id.as_deref(),
            Some("future-icon")
        );
    }

    #[test]
    fn draft_save_reports_a_concurrent_icon_change_and_keeps_the_newer_choice() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root);
        let mut draft = IconDraft::new(&profile);
        draft.choose(catalog_index("pine"));
        let newer = set_icon(&root, profile.id, None, Some("crystal")).unwrap();
        assert_eq!(newer.icon_id.as_deref(), Some("crystal"));
        let error = draft.save(&root).unwrap_err();
        assert!(error.contains("changed in another window"), "{error}");
        assert_eq!(list(&root).unwrap()[0].icon_id.as_deref(), Some("crystal"));
    }

    #[test]
    fn set_icon_refuses_non_catalog_choices_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root);
        for choice in [
            "",
            "future-icon",
            "block.png",
            "../block",
            "..\\block",
            "instances/block",
            "C:\\icon.png",
            "Block",
            " block",
            "block ",
        ] {
            let error = set_icon(&root, profile.id, None, Some(choice)).unwrap_err();
            assert_eq!(
                error, "Choose an icon from the built-in collection.",
                "{choice:?}"
            );
            assert_eq!(list(&root).unwrap()[0].icon_id, None);
        }
    }

    #[test]
    fn set_icon_checks_the_expected_choice_before_validating_the_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root);
        for choice in [Some("future-icon"), Some("fox"), None] {
            let error = set_icon(&root, profile.id, Some("fox"), choice).unwrap_err();
            assert!(error.contains("changed in another window"), "{error}");
        }
        assert_eq!(list(&root).unwrap()[0].icon_id, None);
        let saved = set_icon(&root, profile.id, None, Some("fox")).unwrap();
        assert_eq!(saved.icon_id.as_deref(), Some("fox"));
    }

    #[test]
    fn set_icon_sets_replaces_and_clears_a_builtin_choice() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root);
        let fox = set_icon(&root, profile.id, None, Some("fox")).unwrap();
        assert_eq!(fox.icon_id.as_deref(), Some("fox"));
        assert_eq!(displayed(&fox).id, "fox");
        let same = set_icon(&root, profile.id, Some("fox"), Some("fox")).unwrap();
        assert_eq!(same, fox);
        let pine = set_icon(&root, profile.id, Some("fox"), Some("pine")).unwrap();
        assert_eq!(pine.icon_id.as_deref(), Some("pine"));
        let cleared = set_icon(&root, profile.id, Some("pine"), None).unwrap();
        assert_eq!(cleared.icon_id, None);
        assert_eq!(displayed(&cleared).id, "block");
        assert_eq!(list(&root).unwrap(), vec![cleared]);
    }

    #[test]
    fn set_icon_can_clear_a_future_icon_without_accepting_a_new_unknown_choice() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root);
        write_icon_id(&root, profile.id, Some("future-icon"));
        let preserved =
            set_icon(&root, profile.id, Some("future-icon"), Some("future-icon")).unwrap();
        assert_eq!(preserved.icon_id.as_deref(), Some("future-icon"));
        let cleared = set_icon(&root, profile.id, Some("future-icon"), None).unwrap();
        assert_eq!(cleared.icon_id, None);
        assert_eq!(list(&root).unwrap()[0].icon_id, None);
    }

    #[test]
    fn set_icon_refuses_a_missing_profile_and_keeps_the_library_intact() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root);
        let error = set_icon(&root, Uuid::new_v4(), None, Some("fox")).unwrap_err();
        assert!(error.contains("unavailable"), "{error}");
        assert_eq!(list(&root).unwrap(), vec![profile]);
    }

    #[test]
    fn set_icon_publishes_atomically_and_clears_interrupted_staging() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("library");
        let profile = create_profile(&root);
        let stage = root.join("personal").join("profiles.next");
        fs::write(&stage, b"{\"interrupted\":true}").unwrap();
        let saved = set_icon(&root, profile.id, None, Some("fox")).unwrap();
        assert_eq!(saved.icon_id.as_deref(), Some("fox"));
        assert!(!stage.exists(), "stale staging must be removed");
        let entries: Vec<_> = fs::read_dir(parent.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1, "only the library root may be created");
        assert_eq!(entries[0].to_string_lossy(), "library");
        assert_eq!(list(&root).unwrap()[0].icon_id.as_deref(), Some("fox"));
    }

    #[cfg(unix)]
    fn link_directory(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[cfg(windows)]
    fn link_directory(target: &Path, link: &Path) {
        use std::process::{Command, Stdio};
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return;
        }
        let status = Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run mklink for the reparse-point fixture");
        assert!(status.success(), "create a directory junction fixture");
    }

    #[cfg(not(any(unix, windows)))]
    fn link_directory(_target: &Path, _link: &Path) {
        panic!("linked-directory fixture is unsupported on this platform");
    }

    #[test]
    fn set_icon_refuses_a_linked_library_root_without_writing_through_it() {
        let outside = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("library");
        link_directory(outside.path(), &root);
        let error = set_icon(&root, Uuid::new_v4(), None, Some("fox")).unwrap_err();
        assert!(error.contains("Linked directories are refused"), "{error}");
        assert_eq!(
            fs::read_dir(outside.path()).unwrap().count(),
            0,
            "the outside target must stay untouched"
        );
        assert!(!outside.path().join("personal").exists());
    }
}
