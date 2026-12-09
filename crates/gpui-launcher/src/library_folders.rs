/* SPDX-License-Identifier: MPL-2.0 */
//! Native folder grouping for the library rail.
//!
//! Folders are app-owned metadata from `carbon_profiles::folders`. This module
//! only decides which existing rail row belongs under which heading. Filing,
//! renaming, moving and removing a folder never renames a profile or world
//! directory, moves a save, copies world data or changes a launch preference.
use crate::{Launcher, popup};
use carbon_profiles::{
    FolderAction, FolderMember, FolderScope, FolderSnapshot, FolderView, LibraryMode, LibraryWorld,
    MemberResolution, Profile, WorldBacking, change_folders, folders as read_folders,
};
use gpui::{App, Context, FocusHandle, Window};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// One heading in the folder rail. The ungrouped section has no stored folder.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum FolderKey {
    Folder(Uuid),
    Ungrouped,
}

impl FolderKey {
    pub(super) fn folder_id(self) -> Option<Uuid> {
        match self {
            Self::Folder(id) => Some(id),
            Self::Ungrouped => None,
        }
    }
}

pub(super) fn scope_of(mode: LibraryMode) -> FolderScope {
    match mode {
        LibraryMode::Worlds => FolderScope::Worlds,
        LibraryMode::Instances => FolderScope::Instances,
    }
}

pub(super) fn scope_label(scope: FolderScope) -> &'static str {
    match scope {
        FolderScope::Worlds => "Worlds",
        FolderScope::Instances => "Instances",
    }
}

/// An existing library row, addressed by the same identity a folder member
/// stores. The label and subtitle are presentation only and never become keys.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct LibraryItem {
    pub member: FolderMember,
    pub name: String,
    pub detail: String,
    /// Lowercased fields searched independently, matching the Enter handler.
    search: Vec<String>,
}

impl LibraryItem {
    pub(super) fn matches(&self, query: &str) -> bool {
        query.is_empty() || self.search.iter().any(|field| field.contains(query))
    }
}

/// The instance rows the rail already paints, addressed by stable UUID.
pub(super) fn instance_items(profiles: &[Profile]) -> Vec<LibraryItem> {
    profiles
        .iter()
        .map(|profile| LibraryItem {
            member: FolderMember::Instance { id: profile.id },
            name: profile.name.clone(),
            detail: format!(
                "{} {}",
                if profile.imported_pack.is_some() {
                    "Modpack · Minecraft"
                } else {
                    "Vanilla"
                },
                profile.version.id()
            ),
            search: vec![
                profile.name.to_lowercase(),
                profile.version.id().to_lowercase(),
            ],
        })
        .collect()
}

/// The projected worlds the rail already paints, addressed by the shared
/// composite identity from `docs/instance-launch-targets.md`.
pub(super) fn world_items(worlds: &[LibraryWorld]) -> Vec<LibraryItem> {
    worlds
        .iter()
        .map(|world| {
            let source = match world.backing {
                WorldBacking::Local => "Local",
                WorldBacking::Imported => "Imported",
                WorldBacking::ServerBound => "Server-bound",
                WorldBacking::Managed => "Managed",
            };
            let mut detail = format!(
                "{} · {} · Minecraft {}{}",
                world.instance_name,
                source,
                world.version,
                world
                    .loader
                    .as_ref()
                    .map_or_else(String::new, |loader| format!(" · {loader}"))
            );
            if world.issue.is_some() {
                detail.push_str(" · Save scan needs attention");
            }
            LibraryItem {
                member: FolderMember::World {
                    instance: world.id.instance,
                    directory: world.id.directory.clone(),
                },
                name: world.display_name.clone(),
                detail,
                search: vec![
                    world.display_name.to_lowercase(),
                    world.instance_name.to_lowercase(),
                ],
            }
        })
        .collect()
}

/// A stored reference the rail could not paint as an ordinary row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RecoveryRef {
    pub member: FolderMember,
    pub resolution: MemberResolution,
    pub label: String,
}

/// One folder section, resolved against the current library snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Section {
    pub key: FolderKey,
    pub label: String,
    /// The stored collapse choice.
    pub collapsed: bool,
    /// Whether the body paints this frame. A global search opens a collapsed
    /// folder that holds a match without discarding the stored choice.
    pub expanded: bool,
    /// Indexes into the caller's item slice, in library order.
    pub items: Vec<usize>,
    pub references: Vec<RecoveryRef>,
    /// Every stored member, resolved or not, so an edited folder still counts.
    pub members: usize,
}

impl Section {
    pub(super) fn is_ungrouped(&self) -> bool {
        self.key == FolderKey::Ungrouped
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct GroupedLibrary {
    pub scope: FolderScope,
    pub query: String,
    pub sections: Vec<Section>,
}

impl GroupedLibrary {
    /// Matching rows across every section, whether or not the section paints.
    pub(super) fn matches(&self) -> usize {
        self.sections
            .iter()
            .map(|section| section.items.len())
            .sum()
    }

    /// The accessible heading: the label plus the mode, or "Ungrouped".
    pub(super) fn heading(&self, section: &Section) -> String {
        let mode = scope_label(self.scope);
        if section.is_ungrouped() {
            format!("Ungrouped folder, {mode}")
        } else {
            format!("{} folder, {mode}", section.label)
        }
    }
}

fn recovery_label(member: &FolderMember) -> String {
    match member {
        FolderMember::World { directory, .. } => directory.clone(),
        FolderMember::Instance { id } => format!("Instance {id}"),
    }
}

/// Group the current mode's rows by its folders. Folders always render, the
/// ungrouped section always renders last, and a global search never hides a
/// matching row inside a collapsed folder.
pub(super) fn group(
    items: &[LibraryItem],
    folders: &[FolderView],
    scope: FolderScope,
    collapsed: &HashSet<FolderKey>,
    query: &str,
) -> GroupedLibrary {
    let query = query.trim().to_lowercase();
    let searching = !query.is_empty();
    let index: HashMap<&FolderMember, usize> = items
        .iter()
        .enumerate()
        .map(|(position, item)| (&item.member, position))
        .collect();
    let mut filed: HashSet<FolderMember> = HashSet::new();
    let mut sections = Vec::new();
    for folder in folders.iter().filter(|folder| folder.scope == scope) {
        let mut positions = Vec::new();
        let mut references = Vec::new();
        for entry in &folder.members {
            // A well-formed snapshot files an item at most once. Keep the first
            // occurrence so an unexpected duplicate cannot paint two rows.
            if !filed.insert(entry.member.clone()) {
                continue;
            }
            match index.get(&entry.member) {
                Some(position) => positions.push(*position),
                // A resolved reference without a painted row is a transient
                // mismatch between the folder read and the library read, not
                // evidence that the item is gone.
                None if entry.resolution != MemberResolution::Resolved => {
                    references.push(RecoveryRef {
                        member: entry.member.clone(),
                        resolution: entry.resolution,
                        label: recovery_label(&entry.member),
                    });
                }
                None => {}
            }
        }
        let collapsed = collapsed.contains(&FolderKey::Folder(folder.id));
        let positions: Vec<usize> = positions
            .into_iter()
            .filter(|position| !searching || items[*position].matches(&query))
            .collect();
        sections.push(Section {
            key: FolderKey::Folder(folder.id),
            label: folder.label.clone(),
            collapsed,
            expanded: !collapsed || (searching && !positions.is_empty()),
            items: positions,
            // Search returns matching rows; recovery rows return with browsing.
            references: if searching { Vec::new() } else { references },
            members: folder.members.len(),
        });
    }
    let unfiled: Vec<usize> = (0..items.len())
        .filter(|position| !filed.contains(&items[*position].member))
        .collect();
    let matching: Vec<usize> = unfiled
        .iter()
        .copied()
        .filter(|position| !searching || items[*position].matches(&query))
        .collect();
    let collapsed = collapsed.contains(&FolderKey::Ungrouped);
    sections.push(Section {
        key: FolderKey::Ungrouped,
        label: "Ungrouped".to_owned(),
        collapsed,
        expanded: !collapsed || (searching && !matching.is_empty()),
        members: unfiled.len(),
        items: matching,
        references: Vec::new(),
    });
    GroupedLibrary {
        scope,
        query,
        sections,
    }
}

/// Which folder currently holds each item in one scope. An item is filed in at
/// most one folder per mode, so the first match is the only match.
pub(super) fn filed_folders(
    folders: &[FolderView],
    scope: FolderScope,
) -> HashMap<FolderMember, (Uuid, String)> {
    let mut filed = HashMap::new();
    for folder in folders.iter().filter(|folder| folder.scope == scope) {
        for entry in &folder.members {
            filed
                .entry(entry.member.clone())
                .or_insert_with(|| (folder.id, folder.label.clone()));
        }
    }
    filed
}

/// The destination position for a one-step reorder, or `None` at an edge.
pub(super) fn reorder_target(index: usize, len: usize, delta: isize) -> Option<usize> {
    if len == 0 || index >= len {
        return None;
    }
    let target = usize::try_from(index as isize + delta).ok()?;
    (target < len).then_some(target)
}

/// Store or clear one section's collapse choice. Returns whether it changed.
pub(super) fn set_collapsed(
    collapsed: &mut HashSet<FolderKey>,
    key: FolderKey,
    is_collapsed: bool,
) -> bool {
    if is_collapsed {
        collapsed.insert(key)
    } else {
        collapsed.remove(&key)
    }
}

/// Drop collapse choices for folders that no longer exist. The ungrouped
/// section always survives.
pub(super) fn retain_collapsed(collapsed: &mut HashSet<FolderKey>, folders: &[FolderView]) {
    let live: HashSet<FolderKey> = folders
        .iter()
        .map(|folder| FolderKey::Folder(folder.id))
        .collect();
    collapsed.retain(|key| *key == FolderKey::Ungrouped || live.contains(key));
}

/// A rail or menu request for the folder dialog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FolderRequest {
    Create,
    Manage(Option<Uuid>),
    Rename(Uuid),
}

fn stale_revision(error: &str) -> bool {
    error.starts_with("Folders changed in another window")
}

impl Launcher {
    /// The folder scope for the current presentation. Review fixtures have no
    /// folders.
    pub(super) fn folder_scope(&self) -> Option<FolderScope> {
        (!self.review).then(|| scope_of(self.library_mode))
    }

    /// The rail rows for the current mode, in library order.
    pub(super) fn folder_items(&self) -> Vec<LibraryItem> {
        match self.library_mode {
            LibraryMode::Worlds => world_items(
                self.worlds
                    .as_ref()
                    .map_or([].as_slice(), |worlds| worlds.worlds.as_slice()),
            ),
            LibraryMode::Instances => instance_items(&self.profiles),
        }
    }

    /// Group the current rail. `None` in Review tools, which stays flat.
    pub(super) fn grouped_library(
        &self,
        query: &str,
    ) -> Option<(Vec<LibraryItem>, GroupedLibrary)> {
        let scope = self.folder_scope()?;
        let items = self.folder_items();
        let folders = self
            .folders
            .as_ref()
            .map_or([].as_slice(), |snapshot| snapshot.folders.as_slice());
        let grouped = group(&items, folders, scope, &self.collapsed_folders, query);
        Some((items, grouped))
    }

    /// Read the folder snapshot off the UI thread. A missing file is no
    /// folders; a corrupt file keeps the flat list and reports the service's
    /// preserve message. A read that started before a newer snapshot was
    /// adopted is discarded so it cannot repaint older state.
    pub(super) fn load_folders(&mut self, cx: &mut Context<Self>) {
        let request = Uuid::new_v4();
        self.folders_request = Some(request);
        let epoch = self.folders_epoch;
        let path = self.root.path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { read_folders(&path) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                if this.folders_request != Some(request) || this.folders_epoch != epoch {
                    return;
                }
                match result {
                    Ok(snapshot) => this.apply_folders(snapshot, cx),
                    Err(error) => {
                        this.folders_issue = Some(error);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Adopt one authoritative service snapshot. Reads leave the revision
    /// unchanged, so this never guesses the next one. Every adopted snapshot
    /// advances the epoch so an older in-flight read is discarded.
    pub(super) fn apply_folders(&mut self, snapshot: FolderSnapshot, cx: &mut Context<Self>) {
        self.folders_issue = None;
        self.folders_epoch = self.folders_epoch.wrapping_add(1);
        retain_collapsed(&mut self.collapsed_folders, &snapshot.folders);
        self.folder_focus
            .borrow_mut()
            .retain(|key, _| match key.folder_id() {
                None => true,
                Some(id) => snapshot.folders.iter().any(|folder| folder.id == id),
            });
        self.folders = Some(snapshot);
        cx.notify();
    }

    /// Store or clear a heading's collapse choice.
    pub(super) fn expand_folder(&mut self, key: FolderKey, expanded: bool, cx: &mut Context<Self>) {
        if set_collapsed(&mut self.collapsed_folders, key, !expanded) {
            cx.notify();
        }
    }

    /// Stable focus handle for one heading so Home/End and Left can keep focus
    /// on the folder list without a second navigation stack.
    pub(super) fn heading_focus(&self, key: FolderKey, cx: &App) -> FocusHandle {
        let handle = self
            .folder_focus
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| cx.focus_handle())
            .clone();
        handle.tab_stop(true)
    }

    pub(super) fn open_folder_dialog(
        &mut self,
        request: FolderRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popup.is_some()
            || self.picker_open
            || self.review
            || self.folders.is_none()
            || self.folders_issue.is_some()
        {
            return;
        }
        let Some(snapshot) = popup::FoldersSnapshot::read(self) else {
            return;
        };
        popup::open(self, popup::Kind::Folders(snapshot, request), window, cx);
    }

    /// Send one folder change at the revision this window observed. A stale
    /// write reports the service's message verbatim and refreshes so the user
    /// can retry; a revision is never guessed. Only one rail change is in
    /// flight at a time, and a corrupt or unreadable file disables writes.
    fn change_folders(&mut self, action: FolderAction, cx: &mut Context<Self>) {
        if self.folders_write || self.folders_issue.is_some() {
            return;
        }
        let Some(revision) = self.folders.as_ref().map(|snapshot| snapshot.revision) else {
            return;
        };
        self.folders_write = true;
        let path = self.root.path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { change_folders(&path, revision, action) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.folders_write = false;
                match result {
                    Ok(snapshot) => this.apply_folders(snapshot, cx),
                    Err(error) => {
                        let stale = stale_revision(&error);
                        this.message = error;
                        if stale {
                            this.load_folders(cx);
                        }
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Remove one reference a complete scan confirmed missing. The service
    /// rechecks that it is still missing at the observed revision, so a
    /// reference that became valid again is kept.
    pub(super) fn prune_member(
        &mut self,
        folder: Uuid,
        member: FolderMember,
        cx: &mut Context<Self>,
    ) {
        self.change_folders(
            FolderAction::PruneMissing {
                id: folder,
                members: vec![member],
            },
            cx,
        );
    }

    /// Move a folder one position within its own scope.
    pub(super) fn reorder_folder(&mut self, id: Uuid, index: usize, cx: &mut Context<Self>) {
        self.change_folders(FolderAction::Reorder { id, index }, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::{FolderEntry, ImportedPack, VanillaVersion, WorldId};

    fn profile(id: Uuid, name: &str) -> Profile {
        Profile {
            icon_id: None,
            imported_pack: None,
            server_address: None,
            id,
            name: name.to_owned(),
            version: VanillaVersion::Release26_3,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    fn world(instance: Uuid, directory: &str, display: &str) -> LibraryWorld {
        LibraryWorld {
            id: WorldId::new(instance, directory),
            display_name: display.to_owned(),
            backing: WorldBacking::Local,
            instance_name: "Host".to_owned(),
            version: "26.3".to_owned(),
            loader: None,
            selected: false,
            issue: None,
            launch: carbon_profiles::WorldLaunch::Unavailable,
        }
    }

    fn world_member(instance: Uuid, directory: &str) -> FolderMember {
        FolderMember::World {
            instance,
            directory: directory.to_owned(),
        }
    }

    fn entry(member: FolderMember, resolution: MemberResolution) -> FolderEntry {
        FolderEntry { member, resolution }
    }

    fn folder(id: Uuid, label: &str, scope: FolderScope, members: Vec<FolderEntry>) -> FolderView {
        FolderView {
            id,
            label: label.to_owned(),
            scope,
            members,
        }
    }

    fn none() -> HashSet<FolderKey> {
        HashSet::new()
    }

    #[test]
    fn an_empty_library_has_no_folders_and_one_empty_ungrouped_section() {
        let grouped = group(&[], &[], FolderScope::Instances, &none(), "");
        assert_eq!(grouped.sections.len(), 1);
        let section = &grouped.sections[0];
        assert!(section.is_ungrouped());
        assert_eq!(section.members, 0);
        assert!(section.items.is_empty());
        assert!(section.expanded);
        assert_eq!(grouped.matches(), 0);
        assert_eq!(section.label, "Ungrouped");
        assert_eq!(grouped.heading(section), "Ungrouped folder, Instances");
    }

    #[test]
    fn every_item_is_ungrouped_until_it_is_filed() {
        let items = instance_items(&[
            profile(Uuid::new_v4(), "One"),
            profile(Uuid::new_v4(), "Two"),
        ]);
        let grouped = group(&items, &[], FolderScope::Instances, &none(), "");
        let section = &grouped.sections[0];
        assert_eq!(section.items, vec![0, 1]);
        assert_eq!(section.members, 2);
    }

    #[test]
    fn folders_and_the_ungrouped_section_keep_one_row_per_item() {
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let items = instance_items(&[profile(first, "One"), profile(second, "Two")]);
        let folder_id = Uuid::new_v4();
        let folders = [folder(
            folder_id,
            "Survival",
            FolderScope::Instances,
            vec![entry(
                FolderMember::Instance { id: second },
                MemberResolution::Resolved,
            )],
        )];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "");
        assert_eq!(grouped.sections.len(), 2);
        assert_eq!(grouped.sections[0].items, vec![1]);
        assert_eq!(grouped.sections[1].items, vec![0]);
        assert_eq!(grouped.sections[1].members, 1);
        assert_eq!(
            grouped.heading(&grouped.sections[0]),
            "Survival folder, Instances"
        );
    }

    #[test]
    fn a_duplicate_stored_member_paints_once() {
        let id = Uuid::new_v4();
        let items = instance_items(&[profile(id, "One")]);
        let member = FolderMember::Instance { id };
        let folders = [
            folder(
                Uuid::new_v4(),
                "First",
                FolderScope::Instances,
                vec![entry(member.clone(), MemberResolution::Resolved)],
            ),
            folder(
                Uuid::new_v4(),
                "Second",
                FolderScope::Instances,
                vec![entry(member, MemberResolution::Resolved)],
            ),
        ];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "");
        assert_eq!(grouped.matches(), 1);
        assert_eq!(grouped.sections[0].items, vec![0]);
        assert!(grouped.sections[1].items.is_empty());
        assert!(grouped.sections[2].items.is_empty());
    }

    #[test]
    fn duplicate_display_names_stay_distinct_by_identity() {
        let instance = Uuid::new_v4();
        let items = world_items(&[
            world(instance, "First", "Shared"),
            world(instance, "Second", "Shared"),
        ]);
        let folder_id = Uuid::new_v4();
        let folders = [folder(
            folder_id,
            "Sorted",
            FolderScope::Worlds,
            vec![entry(
                world_member(instance, "Second"),
                MemberResolution::Resolved,
            )],
        )];
        let grouped = group(&items, &folders, FolderScope::Worlds, &none(), "");
        assert_eq!(grouped.sections[0].items, vec![1]);
        assert_eq!(grouped.sections[1].items, vec![0]);
    }

    #[test]
    fn folders_never_apply_to_the_other_mode() {
        let instance = Uuid::new_v4();
        let items = instance_items(&[profile(instance, "One")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Worlds only",
            FolderScope::Worlds,
            vec![entry(
                world_member(instance, "Home"),
                MemberResolution::Resolved,
            )],
        )];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "");
        assert_eq!(grouped.sections.len(), 1);
        assert_eq!(grouped.sections[0].items, vec![0]);
    }

    #[test]
    fn a_collapsed_folder_hides_rows_but_a_global_search_returns_them() {
        let instance = Uuid::new_v4();
        let items = instance_items(&[profile(instance, "Alpha")]);
        let folder_id = Uuid::new_v4();
        let folders = [folder(
            folder_id,
            "Survival",
            FolderScope::Instances,
            vec![entry(
                FolderMember::Instance { id: instance },
                MemberResolution::Resolved,
            )],
        )];
        let mut collapsed = none();
        set_collapsed(&mut collapsed, FolderKey::Folder(folder_id), true);
        let hidden = group(&items, &folders, FolderScope::Instances, &collapsed, "");
        assert!(hidden.sections[0].collapsed);
        assert!(!hidden.sections[0].expanded);
        assert_eq!(hidden.sections[0].items, vec![0]);
        assert_eq!(hidden.matches(), 1);

        let found = group(
            &items,
            &folders,
            FolderScope::Instances,
            &collapsed,
            "alpha",
        );
        assert!(found.sections[0].collapsed);
        assert!(found.sections[0].expanded);
        assert_eq!(found.sections[0].items, vec![0]);
        let missed = group(&items, &folders, FolderScope::Instances, &collapsed, "beta");
        assert!(!missed.sections[0].expanded);
        assert!(missed.sections[0].items.is_empty());
        assert_eq!(missed.matches(), 0);
    }

    #[test]
    fn a_search_does_not_return_an_unfiled_row_twice() {
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let items = instance_items(&[profile(first, "Shared"), profile(second, "Shared copy")]);
        let folder_id = Uuid::new_v4();
        let folders = [folder(
            folder_id,
            "Filed",
            FolderScope::Instances,
            vec![entry(
                FolderMember::Instance { id: first },
                MemberResolution::Resolved,
            )],
        )];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "shared");
        assert_eq!(grouped.sections[0].items, vec![0]);
        assert_eq!(grouped.sections[1].items, vec![1]);
        assert_eq!(grouped.matches(), 2);
    }

    #[test]
    fn missing_and_unknown_references_stay_visible_and_are_never_dropped() {
        let instance = Uuid::new_v4();
        let items = instance_items(&[profile(instance, "One")]);
        let folder_id = Uuid::new_v4();
        let folders = [folder(
            folder_id,
            "Survival",
            FolderScope::Worlds,
            vec![
                entry(world_member(instance, "Gone"), MemberResolution::Missing),
                entry(
                    world_member(instance, "Unreadable"),
                    MemberResolution::Unknown,
                ),
            ],
        )];
        let grouped = group(&items, &folders, FolderScope::Worlds, &none(), "");
        let section = &grouped.sections[0];
        assert_eq!(section.members, 2);
        assert_eq!(section.references.len(), 2);
        assert_eq!(section.references[0].resolution, MemberResolution::Missing);
        assert_eq!(section.references[0].label, "Gone");
        assert_eq!(section.references[1].resolution, MemberResolution::Unknown);
        assert_eq!(section.references[1].label, "Unreadable");
    }

    #[test]
    fn a_resolved_reference_without_a_painted_row_is_not_called_missing() {
        let instance = Uuid::new_v4();
        let items = instance_items(&[profile(instance, "One")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Waiting",
            FolderScope::Worlds,
            vec![entry(
                world_member(instance, "Home"),
                MemberResolution::Resolved,
            )],
        )];
        let grouped = group(&items, &folders, FolderScope::Worlds, &none(), "");
        assert!(grouped.sections[0].references.is_empty());
        assert_eq!(
            group(&items, &folders, FolderScope::Worlds, &none(), "one").sections[0]
                .references
                .len(),
            0
        );
    }

    #[test]
    fn search_hides_recovery_rows_until_the_query_is_cleared() {
        let instance = Uuid::new_v4();
        let items = instance_items(&[profile(instance, "Alpha")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Care",
            FolderScope::Worlds,
            vec![
                entry(world_member(instance, "Gone"), MemberResolution::Missing),
                entry(world_member(instance, "Home"), MemberResolution::Resolved),
            ],
        )];
        assert_eq!(
            group(&items, &folders, FolderScope::Worlds, &none(), "").sections[0]
                .references
                .len(),
            1
        );
        assert!(
            group(&items, &folders, FolderScope::Worlds, &none(), "alpha").sections[0]
                .references
                .is_empty()
        );
    }

    #[test]
    fn an_empty_folder_still_renders_and_counts_no_members() {
        let items = instance_items(&[profile(Uuid::new_v4(), "One")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Empty",
            FolderScope::Instances,
            Vec::new(),
        )];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "");
        assert_eq!(grouped.sections.len(), 2);
        assert_eq!(grouped.sections[0].members, 0);
        assert!(grouped.sections[0].expanded);
        assert_eq!(grouped.sections[1].items, vec![0]);
    }

    #[test]
    fn filed_folders_report_the_owning_folder_per_mode() {
        let instance = Uuid::new_v4();
        let folder_id = Uuid::new_v4();
        let folders = [
            folder(
                folder_id,
                "Survival",
                FolderScope::Instances,
                vec![entry(
                    FolderMember::Instance { id: instance },
                    MemberResolution::Resolved,
                )],
            ),
            folder(
                Uuid::new_v4(),
                "Other",
                FolderScope::Worlds,
                vec![entry(
                    world_member(instance, "Home"),
                    MemberResolution::Resolved,
                )],
            ),
        ];
        let instances = filed_folders(&folders, FolderScope::Instances);
        assert_eq!(
            instances
                .get(&FolderMember::Instance { id: instance })
                .map(|(id, label)| (*id, label.as_str())),
            Some((folder_id, "Survival"))
        );
        assert_eq!(instances.len(), 1);
        let worlds = filed_folders(&folders, FolderScope::Worlds);
        assert_eq!(worlds.len(), 1);
    }

    #[test]
    fn reorder_target_stays_inside_the_scope() {
        assert_eq!(reorder_target(0, 3, -1), None);
        assert_eq!(reorder_target(0, 3, 1), Some(1));
        assert_eq!(reorder_target(1, 3, -1), Some(0));
        assert_eq!(reorder_target(2, 3, 1), None);
        assert_eq!(reorder_target(0, 0, 1), None);
        assert_eq!(reorder_target(3, 3, -1), None);
    }

    #[test]
    fn collapse_choices_survive_reloads_only_for_live_folders() {
        let kept = Uuid::new_v4();
        let removed = Uuid::new_v4();
        let mut collapsed = HashSet::new();
        assert!(set_collapsed(&mut collapsed, FolderKey::Folder(kept), true));
        assert!(!set_collapsed(
            &mut collapsed,
            FolderKey::Folder(kept),
            true
        ));
        set_collapsed(&mut collapsed, FolderKey::Folder(removed), true);
        set_collapsed(&mut collapsed, FolderKey::Ungrouped, true);
        retain_collapsed(
            &mut collapsed,
            &[folder(kept, "Kept", FolderScope::Instances, Vec::new())],
        );
        assert!(collapsed.contains(&FolderKey::Folder(kept)));
        assert!(collapsed.contains(&FolderKey::Ungrouped));
        assert!(!collapsed.contains(&FolderKey::Folder(removed)));
        assert!(set_collapsed(
            &mut collapsed,
            FolderKey::Folder(kept),
            false
        ));
        assert!(!collapsed.contains(&FolderKey::Folder(kept)));
    }

    #[test]
    fn headings_name_the_mode_and_the_ungrouped_section() {
        let grouped = group(&[], &[], FolderScope::Worlds, &none(), "");
        assert_eq!(
            grouped.heading(&grouped.sections[0]),
            "Ungrouped folder, Worlds"
        );
        let folders = [folder(
            Uuid::new_v4(),
            "Survival",
            FolderScope::Worlds,
            Vec::new(),
        )];
        let grouped = group(&[], &folders, FolderScope::Worlds, &none(), "");
        assert_eq!(
            grouped.heading(&grouped.sections[0]),
            "Survival folder, Worlds"
        );
    }

    #[test]
    fn imported_instance_detail_and_search_match_the_existing_rail() {
        let id = Uuid::new_v4();
        let mut pack = profile(id, "Fabric Kit");
        pack.imported_pack = Some(ImportedPack {
            name: "Kit".to_owned(),
            loader: Some(carbon_profiles::LoaderSpec::from_provider("fabric", "0.16.10").unwrap()),
            pending_files: 0,
        });
        let items = instance_items(&[pack]);
        assert_eq!(items[0].detail, "Modpack · Minecraft 26.3");
        assert!(items[0].matches("fabric"));
        assert!(items[0].matches("26.3"));
        assert!(!items[0].matches("vanilla"));
    }

    #[test]
    fn vanilla_instance_detail_and_search_stay_on_the_rail_text() {
        let items = instance_items(&[profile(Uuid::new_v4(), "Plain")]);
        assert_eq!(items[0].detail, "Vanilla 26.3");
        assert!(items[0].matches("plain"));
        assert!(!items[0].matches("modpack"));
    }

    #[test]
    fn world_detail_names_backing_loader_and_scan_issue() {
        let instance = Uuid::new_v4();
        let mut imported = world(instance, "Home", "Overworld");
        imported.backing = WorldBacking::Imported;
        imported.loader = Some("Fabric".to_owned());
        imported.issue = Some("missing level.dat".to_owned());
        let mut managed = world(instance, "Other", "Nether");
        managed.backing = WorldBacking::Managed;
        managed.loader = None;
        let items = world_items(&[imported, managed]);
        assert_eq!(
            items[0].detail,
            "Host · Imported · Minecraft 26.3 · Fabric · Save scan needs attention"
        );
        assert_eq!(items[1].detail, "Host · Managed · Minecraft 26.3");
    }

    #[test]
    fn folder_keys_expose_only_real_folder_ids() {
        let id = Uuid::new_v4();
        assert_eq!(FolderKey::Folder(id).folder_id(), Some(id));
        assert_eq!(FolderKey::Ungrouped.folder_id(), None);
    }

    #[test]
    fn each_library_mode_maps_to_its_own_folder_scope() {
        assert_eq!(scope_of(LibraryMode::Worlds), FolderScope::Worlds);
        assert_eq!(scope_of(LibraryMode::Instances), FolderScope::Instances);
        assert_eq!(scope_label(FolderScope::Worlds), "Worlds");
        assert_eq!(scope_label(FolderScope::Instances), "Instances");
    }

    #[test]
    fn a_query_is_trimmed_and_lowercased_before_matching() {
        let items = instance_items(&[profile(Uuid::new_v4(), "Alpha")]);
        let grouped = group(&items, &[], FolderScope::Instances, &none(), "  ALPHA \t");
        assert_eq!(grouped.query, "alpha");
        assert_eq!(grouped.scope, FolderScope::Instances);
        assert_eq!(grouped.sections[0].items, vec![0]);
        assert_eq!(grouped.matches(), 1);
    }

    #[test]
    fn a_whitespace_query_is_not_a_search_and_leaves_collapse_alone() {
        let id = Uuid::new_v4();
        let items = instance_items(&[profile(id, "Alpha")]);
        let folder_id = Uuid::new_v4();
        let folders = [folder(
            folder_id,
            "Survival",
            FolderScope::Instances,
            vec![entry(
                FolderMember::Instance { id },
                MemberResolution::Resolved,
            )],
        )];
        let mut collapsed = none();
        set_collapsed(&mut collapsed, FolderKey::Folder(folder_id), true);
        let grouped = group(&items, &folders, FolderScope::Instances, &collapsed, "   ");
        assert_eq!(grouped.query, "");
        assert!(grouped.sections[0].collapsed);
        assert!(!grouped.sections[0].expanded);
        assert_eq!(grouped.sections[0].items, vec![0]);
        assert_eq!(grouped.matches(), 1);
    }

    #[test]
    fn search_matches_a_single_field_and_never_joins_fields() {
        let id = Uuid::new_v4();
        let items = instance_items(&[profile(id, "Alpha")]);
        assert!(items[0].matches(""));
        assert!(items[0].matches("alpha"));
        assert!(items[0].matches("26.3"));
        assert!(!items[0].matches("alpha 26.3"));
        assert!(!items[0].matches("alpha beta"));

        let mut item = world(id, "Home", "Overworld");
        item.instance_name = "Host Alpha".to_owned();
        let worlds = world_items(&[item]);
        assert!(worlds[0].matches("host"));
        assert!(worlds[0].matches("overworld"));
        // The directory and the detail line are presentation, not search keys.
        assert!(!worlds[0].matches("home"));
        assert!(!worlds[0].matches("local"));
    }

    #[test]
    fn sections_follow_folder_order_and_ungrouped_is_always_last() {
        let id = Uuid::new_v4();
        let items = instance_items(&[profile(id, "One")]);
        let beta = Uuid::new_v4();
        let alpha = Uuid::new_v4();
        let folders = [
            folder(beta, "Beta", FolderScope::Instances, Vec::new()),
            folder(alpha, "Alpha", FolderScope::Instances, Vec::new()),
        ];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "");
        assert_eq!(grouped.sections.len(), 3);
        assert_eq!(grouped.sections[0].key, FolderKey::Folder(beta));
        assert_eq!(grouped.sections[0].label, "Beta");
        assert_eq!(grouped.sections[1].key, FolderKey::Folder(alpha));
        assert_eq!(grouped.sections[1].label, "Alpha");
        assert!(grouped.sections[2].is_ungrouped());
        assert_eq!(grouped.sections[2].items, vec![0]);
    }

    #[test]
    fn a_collapsed_ungrouped_section_opens_only_for_a_matching_search() {
        let items = instance_items(&[profile(Uuid::new_v4(), "Alpha")]);
        let mut collapsed = none();
        set_collapsed(&mut collapsed, FolderKey::Ungrouped, true);

        let hidden = group(&items, &[], FolderScope::Instances, &collapsed, "");
        assert!(hidden.sections[0].collapsed);
        assert!(!hidden.sections[0].expanded);
        assert_eq!(hidden.sections[0].items, vec![0]);

        let found = group(&items, &[], FolderScope::Instances, &collapsed, "ALPHA");
        assert!(found.sections[0].collapsed);
        assert!(found.sections[0].expanded);
        assert_eq!(found.sections[0].items, vec![0]);

        let missed = group(&items, &[], FolderScope::Instances, &collapsed, "beta");
        assert!(!missed.sections[0].expanded);
        assert!(missed.sections[0].items.is_empty());
        assert_eq!(missed.matches(), 0);
    }

    #[test]
    fn a_search_keeps_stored_member_counts_and_hides_recovery_rows() {
        let instance = Uuid::new_v4();
        let items = world_items(&[world(instance, "Home", "Overworld")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Care",
            FolderScope::Worlds,
            vec![
                entry(world_member(instance, "Home"), MemberResolution::Resolved),
                entry(world_member(instance, "Gone"), MemberResolution::Missing),
            ],
        )];
        let browsing = group(&items, &folders, FolderScope::Worlds, &none(), "");
        assert_eq!(browsing.sections[0].items.len(), 1);
        assert_eq!(browsing.sections[0].references.len(), 1);
        assert_eq!(browsing.sections[0].members, 2);
        // A recovery row is not a search result.
        assert_eq!(browsing.matches(), 1);

        let searching = group(&items, &folders, FolderScope::Worlds, &none(), "over");
        assert_eq!(searching.sections[0].items.len(), 1);
        assert!(searching.sections[0].references.is_empty());
        assert_eq!(searching.sections[0].members, 2);

        let nothing = group(&items, &folders, FolderScope::Worlds, &none(), "zzz");
        assert!(nothing.sections[0].items.is_empty());
        assert!(nothing.sections[0].references.is_empty());
        assert_eq!(nothing.sections[0].members, 2);
        assert_eq!(nothing.matches(), 0);
        // Every heading still renders; only the rows are filtered.
        assert_eq!(nothing.sections.len(), 2);
        assert!(nothing.sections[1].is_ungrouped());
    }

    #[test]
    fn a_duplicate_member_inside_one_folder_paints_once_but_counts_each_entry() {
        let id = Uuid::new_v4();
        let items = instance_items(&[profile(id, "One")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Twice",
            FolderScope::Instances,
            vec![
                entry(FolderMember::Instance { id }, MemberResolution::Resolved),
                entry(FolderMember::Instance { id }, MemberResolution::Resolved),
            ],
        )];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "");
        assert_eq!(grouped.sections[0].items, vec![0]);
        assert_eq!(grouped.sections[0].members, 2);
        assert_eq!(grouped.matches(), 1);
    }

    #[test]
    fn a_missing_instance_reference_is_labelled_by_id() {
        let id = Uuid::new_v4();
        let folders = [folder(
            Uuid::new_v4(),
            "Lost",
            FolderScope::Instances,
            vec![entry(
                FolderMember::Instance { id },
                MemberResolution::Missing,
            )],
        )];
        let grouped = group(&[], &folders, FolderScope::Instances, &none(), "");
        let section = &grouped.sections[0];
        assert!(section.items.is_empty());
        assert_eq!(section.references.len(), 1);
        assert_eq!(section.references[0].member, FolderMember::Instance { id });
        assert_eq!(section.references[0].resolution, MemberResolution::Missing);
        assert_eq!(section.references[0].label, format!("Instance {id}"));
        assert_eq!(section.members, 1);
        assert_eq!(grouped.matches(), 0);
    }

    #[test]
    fn folders_from_the_other_scope_are_invisible_in_both_directions() {
        let instance = Uuid::new_v4();
        let items = instance_items(&[profile(instance, "One")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Worlds",
            FolderScope::Worlds,
            vec![entry(
                world_member(instance, "Gone"),
                MemberResolution::Missing,
            )],
        )];
        let grouped = group(&items, &folders, FolderScope::Instances, &none(), "");
        assert_eq!(grouped.sections.len(), 1);
        assert!(grouped.sections[0].is_ungrouped());
        assert_eq!(grouped.sections[0].items, vec![0]);

        let worlds = world_items(&[world(instance, "Home", "Overworld")]);
        let folders = [folder(
            Uuid::new_v4(),
            "Instances",
            FolderScope::Instances,
            vec![entry(
                FolderMember::Instance { id: instance },
                MemberResolution::Missing,
            )],
        )];
        let grouped = group(&worlds, &folders, FolderScope::Worlds, &none(), "");
        assert_eq!(grouped.sections.len(), 1);
        assert!(grouped.sections[0].is_ungrouped());
        assert_eq!(grouped.sections[0].items, vec![0]);
        assert!(grouped.sections[0].references.is_empty());
    }

    #[test]
    fn filed_folders_keeps_the_first_folder_and_includes_unresolved_members() {
        let instance = Uuid::new_v4();
        let first_folder = Uuid::new_v4();
        let second_folder = Uuid::new_v4();
        let missing = world_member(instance, "Gone");
        let folders = [
            folder(
                first_folder,
                "First",
                FolderScope::Worlds,
                vec![
                    entry(
                        FolderMember::Instance { id: instance },
                        MemberResolution::Resolved,
                    ),
                    entry(missing.clone(), MemberResolution::Missing),
                ],
            ),
            folder(
                second_folder,
                "Second",
                FolderScope::Worlds,
                vec![entry(
                    FolderMember::Instance { id: instance },
                    MemberResolution::Resolved,
                )],
            ),
        ];
        let filed = filed_folders(&folders, FolderScope::Worlds);
        assert_eq!(filed.len(), 2);
        assert_eq!(
            filed
                .get(&FolderMember::Instance { id: instance })
                .map(|(id, label)| (*id, label.as_str())),
            Some((first_folder, "First"))
        );
        assert_eq!(
            filed.get(&missing).map(|(id, label)| (*id, label.as_str())),
            Some((first_folder, "First"))
        );
        assert!(filed_folders(&folders, FolderScope::Instances).is_empty());
        assert!(filed_folders(&[], FolderScope::Worlds).is_empty());
    }

    #[test]
    fn reorder_target_handles_zero_steps_and_offsets_past_both_edges() {
        assert_eq!(reorder_target(0, 3, 0), Some(0));
        assert_eq!(reorder_target(2, 3, 0), Some(2));
        assert_eq!(reorder_target(0, 3, 2), Some(2));
        assert_eq!(reorder_target(1, 3, -2), None);
        assert_eq!(reorder_target(1, 1, -1), None);
        assert_eq!(reorder_target(1, 1, 1), None);
        assert_eq!(reorder_target(0, 0, -1), None);
        assert_eq!(reorder_target(4, 3, 0), None);
    }

    #[test]
    fn clearing_an_unset_collapse_choice_reports_no_change() {
        let mut collapsed = none();
        assert!(!set_collapsed(&mut collapsed, FolderKey::Ungrouped, false));
        assert!(collapsed.is_empty());
        assert!(set_collapsed(&mut collapsed, FolderKey::Ungrouped, true));
        assert!(!set_collapsed(&mut collapsed, FolderKey::Ungrouped, true));
        assert!(set_collapsed(&mut collapsed, FolderKey::Ungrouped, false));
        assert!(collapsed.is_empty());
    }

    #[test]
    fn retain_collapsed_keeps_ungrouped_and_every_live_scope() {
        let live_worlds = Uuid::new_v4();
        let removed = Uuid::new_v4();
        let mut collapsed = none();
        set_collapsed(&mut collapsed, FolderKey::Ungrouped, true);
        set_collapsed(&mut collapsed, FolderKey::Folder(live_worlds), true);
        set_collapsed(&mut collapsed, FolderKey::Folder(removed), true);
        retain_collapsed(
            &mut collapsed,
            &[folder(
                live_worlds,
                "Worlds",
                FolderScope::Worlds,
                Vec::new(),
            )],
        );
        assert_eq!(collapsed.len(), 2);
        assert!(collapsed.contains(&FolderKey::Ungrouped));
        assert!(collapsed.contains(&FolderKey::Folder(live_worlds)));
        retain_collapsed(&mut collapsed, &[]);
        assert_eq!(collapsed.len(), 1);
        assert!(collapsed.contains(&FolderKey::Ungrouped));
    }

    #[test]
    fn only_the_service_stale_revision_prefix_requests_a_refresh() {
        assert!(stale_revision("Folders changed in another window"));
        assert!(stale_revision(
            "Folders changed in another window; reloading"
        ));
        assert!(!stale_revision("folders changed in another window"));
        assert!(!stale_revision("Folders changed"));
        assert!(!stale_revision(""));
    }
}
