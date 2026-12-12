/* SPDX-License-Identifier: MPL-2.0 */
//! Native folder management for the library rail.
//!
//! Every write goes through `carbon_profiles::change_folders` with the revision
//! this window observed. The dialog never invents a revision, a member or a
//! folder action the service cannot perform.
use super::*;
use crate::Launcher;
use crate::library_folders::{FolderRequest, filed_folders, reorder_target, scope_label};
use crate::theme::Palette;
use crate::view::{col, row};
use carbon_profiles::{
    FolderAction, FolderEntry, FolderMember, FolderScope, FolderSnapshot, FolderView, LibraryMode,
    MemberResolution,
};
use gpui::{AnyElement, SharedString, Subscription};
use gpui_component::button::{Button, ButtonVariants};
use std::collections::HashSet;

/// One current-mode row the picker can file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ItemRow {
    member: FolderMember,
    name: String,
    detail: String,
    folder: Option<Uuid>,
    folder_label: Option<String>,
}

impl ItemRow {
    fn folder_text(&self) -> String {
        self.folder_label
            .clone()
            .unwrap_or_else(|| "Ungrouped".to_owned())
    }
}

/// A comparable copy of the owner's folder state. The dialog reads this once
/// and follows the owner afterwards, so a change made elsewhere refreshes the
/// revision before the next write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FoldersSnapshot {
    mode: LibraryMode,
    scope: FolderScope,
    issue: Option<String>,
    folders: Option<FolderSnapshot>,
    items: Vec<ItemRow>,
}

impl FoldersSnapshot {
    pub(crate) fn read(launcher: &Launcher) -> Option<Self> {
        let scope = launcher.folder_scope()?;
        let folders = launcher.folders.clone();
        let filed = folders
            .as_ref()
            .map(|snapshot| filed_folders(&snapshot.folders, scope))
            .unwrap_or_default();
        let items = launcher
            .folder_items()
            .into_iter()
            .map(|item| {
                let (folder, folder_label) = filed
                    .get(&item.member)
                    .map(|(id, label)| (Some(*id), Some(label.clone())))
                    .unwrap_or((None, None));
                ItemRow {
                    member: item.member,
                    name: item.name,
                    detail: item.detail,
                    folder,
                    folder_label,
                }
            })
            .collect();
        Some(Self {
            mode: launcher.library_mode,
            scope,
            issue: launcher.folders_issue.clone(),
            folders,
            items,
        })
    }

    /// Folders in the current mode, in stored display order.
    fn scoped(&self) -> Vec<&FolderView> {
        self.folders
            .as_ref()
            .map(|snapshot| {
                snapshot
                    .folders
                    .iter()
                    .filter(|folder| folder.scope == self.scope)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn folder(&self, id: Uuid) -> Option<&FolderView> {
        self.folders
            .as_ref()?
            .folders
            .iter()
            .find(|folder| folder.id == id && folder.scope == self.scope)
    }

    fn item(&self, member: &FolderMember) -> Option<&ItemRow> {
        self.items.iter().find(|item| &item.member == member)
    }

    fn mode_label(&self) -> &'static str {
        scope_label(self.scope)
    }
}

enum Stage {
    Browse,
    Name {
        id: Option<Uuid>,
        input: Entity<InputState>,
    },
    Picker {
        id: Uuid,
        checked: HashSet<FolderMember>,
    },
}

impl Stage {
    /// The control that opened this stage, or `None` on the folder list.
    fn opener(&self) -> Option<StageTarget> {
        match self {
            Stage::Browse => None,
            Stage::Name { id, .. } => Some(StageTarget::for_name(*id)),
            Stage::Picker { .. } => Some(StageTarget::Picker),
        }
    }
}

/// The control a cancelled folder stage returns focus to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageTarget {
    Create,
    Rename,
    Picker,
}

impl StageTarget {
    fn for_name(id: Option<Uuid>) -> Self {
        if id.is_some() {
            StageTarget::Rename
        } else {
            StageTarget::Create
        }
    }

    fn id(self) -> &'static str {
        match self {
            StageTarget::Create => "folders-new",
            StageTarget::Rename => "folder-rename",
            StageTarget::Picker => "folder-file",
        }
    }
}

/// Focus is only queued for a control that is still enabled and addressable.
fn stage_focus(
    target: StageTarget,
    pending: bool,
    issue: bool,
    has_selection: bool,
) -> Option<&'static str> {
    let focusable = !pending && !issue && (target == StageTarget::Create || has_selection);
    focusable.then_some(target.id())
}

/// What Escape does in the folder dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StageCancel {
    /// No stage is open; Escape may close the dialog.
    CloseDialog,
    /// A stage was cancelled and the folder list is showing. Focus the opener
    /// when it can still accept focus; otherwise leave focus on the popup.
    ReturnToBrowse { focus: Option<&'static str> },
}

pub(super) struct FolderDialog {
    snapshot: FoldersSnapshot,
    selected: Option<Uuid>,
    stage: Stage,
    notice: Option<String>,
    error: Option<String>,
    pending: bool,
    _changes: Option<Subscription>,
}

impl FolderDialog {
    pub(super) fn new(
        snapshot: FoldersSnapshot,
        request: FolderRequest,
        owner: Option<Entity<Launcher>>,
        window: &mut Window,
        cx: &mut Context<Popup>,
    ) -> Self {
        let selected = match request {
            FolderRequest::Manage(Some(id)) | FolderRequest::Rename(id) => Some(id),
            FolderRequest::Create | FolderRequest::Manage(None) => {
                snapshot.scoped().first().map(|folder| folder.id)
            }
        };
        let mut dialog = Self {
            snapshot,
            selected,
            stage: Stage::Browse,
            notice: None,
            error: None,
            pending: false,
            _changes: None,
        };
        match request {
            FolderRequest::Create => dialog.begin_name(None, String::new(), window, cx),
            FolderRequest::Rename(id) => {
                let label = dialog
                    .snapshot
                    .folder(id)
                    .map(|folder| folder.label.clone())
                    .unwrap_or_default();
                dialog.begin_name(Some(id), label, window, cx);
            }
            FolderRequest::Manage(_) => {}
        }
        dialog._changes = owner.map(|owner| {
            cx.observe(&owner, |this, owner, cx| {
                let next = FoldersSnapshot::read(owner.read(cx));
                if this
                    .folders
                    .as_mut()
                    .is_some_and(|dialog| dialog.refresh(next))
                {
                    cx.notify();
                }
            })
        });
        dialog
    }

    /// Follow the owner's authoritative snapshot. A folder removed in another
    /// window drops out of the stage instead of offering a stale write.
    fn refresh(&mut self, next: Option<FoldersSnapshot>) -> bool {
        let Some(next) = next else {
            return false;
        };
        if self.snapshot == next {
            return false;
        }
        // A rename in another window must not be overwritten by a draft that
        // opened with the old label. Return to the list and let the user
        // choose Rename again, which re-reads the current name.
        let renamed = match &self.stage {
            Stage::Name { id: Some(id), .. } => {
                let before = self.snapshot.folder(*id).map(|folder| folder.label.clone());
                let after = next.folder(*id).map(|folder| folder.label.clone());
                before.is_some() && after.is_some() && before != after
            }
            _ => false,
        };
        self.snapshot = next;
        if renamed {
            self.stage = Stage::Browse;
            self.error = Some(
                "This folder was renamed in another window. Choose Rename to edit its current name."
                    .to_owned(),
            );
        }
        if self
            .selected
            .is_some_and(|id| self.snapshot.folder(id).is_none())
        {
            self.selected = self.snapshot.scoped().first().map(|folder| folder.id);
        }
        let live = match &self.stage {
            Stage::Name { id: Some(id), .. } | Stage::Picker { id, .. } => {
                self.snapshot.folder(*id).is_some()
            }
            _ => true,
        };
        if !live {
            self.stage = Stage::Browse;
        }
        true
    }

    fn begin_name(
        &mut self,
        id: Option<Uuid>,
        label: String,
        window: &mut Window,
        cx: &mut Context<Popup>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Folder name")
                .default_value(label)
        });
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_folder_name(window, cx);
            }
        })
        .detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.stage = Stage::Name { id, input };
        self.error = None;
        self.notice = None;
    }

    fn begin_picker(&mut self, id: Uuid) {
        self.stage = Stage::Picker {
            id,
            checked: HashSet::new(),
        };
        self.error = None;
        self.notice = None;
    }

    /// The current validation message. The popup renders it in the shared
    /// alert band above the footer so it stays visible at the minimum height.
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Escape returns to the folder list before it closes the dialog. Only the
    /// folder list itself closes the dialog: a cancelled stage always returns
    /// to Browse, and focus is queued separately when its opener still exists.
    pub(super) fn cancel_stage(&mut self) -> StageCancel {
        let Some(target) = self.stage.opener() else {
            return StageCancel::CloseDialog;
        };
        self.stage = Stage::Browse;
        self.error = None;
        StageCancel::ReturnToBrowse {
            focus: stage_focus(
                target,
                self.pending,
                self.snapshot.issue.is_some(),
                self.selected
                    .is_some_and(|id| self.snapshot.folder(id).is_some()),
            ),
        }
    }

    fn missing_members(&self, id: Uuid) -> Vec<FolderMember> {
        self.snapshot
            .folder(id)
            .map(|folder| {
                folder
                    .members
                    .iter()
                    .filter(|entry| entry.resolution == MemberResolution::Missing)
                    .map(|entry| entry.member.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Popup {
    /// Send one folder change at the observed revision. Success adopts the
    /// service snapshot; a stale revision reports the service message verbatim
    /// and refreshes so the retry uses the current revision.
    fn change_folders(
        &mut self,
        action: FolderAction,
        notice: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.folders.as_mut() else {
            return;
        };
        if dialog.pending {
            return;
        }
        if dialog.snapshot.issue.is_some() {
            dialog.error = Some(
                "Refresh the library before changing folders. The saved folder file needs attention."
                    .to_owned(),
            );
            cx.notify();
            return;
        }
        let Some(revision) = dialog
            .snapshot
            .folders
            .as_ref()
            .map(|snapshot| snapshot.revision)
        else {
            dialog.error = Some("Refresh the library before changing folders.".to_owned());
            cx.notify();
            return;
        };
        dialog.pending = true;
        dialog.error = None;
        let owner = self.owner.clone();
        let path = self.root_path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { carbon_profiles::change_folders(&path, revision, action) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, _, cx| {
                let Some(dialog) = this.folders.as_mut() else {
                    return;
                };
                dialog.pending = false;
                match result {
                    Ok(snapshot) => {
                        dialog.notice = Some(notice.to_owned());
                        dialog.stage = Stage::Browse;
                        let next = owner.update(cx, |launcher, cx| {
                            launcher.apply_folders(snapshot, cx);
                            FoldersSnapshot::read(launcher)
                        });
                        if let Ok(next) = next {
                            dialog.refresh(next);
                        }
                    }
                    Err(error) => {
                        let stale = error.starts_with("Folders changed in another window");
                        dialog.error = Some(error);
                        if stale {
                            let _ = owner.update(cx, |launcher, cx| launcher.load_folders(cx));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Enter in the name field, or the dialog's primary command.
    pub(super) fn submit_folder_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.folders.as_ref() else {
            return;
        };
        let Stage::Name { id, input } = &dialog.stage else {
            return;
        };
        let id = *id;
        let label = input.read(cx).value().to_string();
        let (action, notice) = match id {
            Some(id) => (
                FolderAction::Rename { id, label },
                "Folder renamed. Its members keep their places.",
            ),
            None => (
                FolderAction::Create {
                    scope: dialog.snapshot.scope,
                    label,
                },
                "Folder created in this mode.",
            ),
        };
        self.change_folders(action, notice, window, cx);
    }

    fn file_selected(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.folders.as_ref() else {
            return;
        };
        let Stage::Picker { checked, .. } = &dialog.stage else {
            return;
        };
        let members: Vec<FolderMember> = dialog
            .snapshot
            .items
            .iter()
            .filter(|item| checked.contains(&item.member))
            .map(|item| item.member.clone())
            .collect();
        self.change_folders(
            FolderAction::File { id, members },
            "Selected items filed in this folder.",
            window,
            cx,
        );
    }

    fn unfile(
        &mut self,
        id: Uuid,
        member: FolderMember,
        notice: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_folders(
            FolderAction::Unfile {
                id,
                members: vec![member],
            },
            notice,
            window,
            cx,
        );
    }

    /// Remove only references a complete scan confirmed missing, at the
    /// observed revision. Unknown references are never guessed at. The service
    /// rechecks each reference, so one that became valid again is kept.
    fn prune_missing(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.folders.as_ref() else {
            return;
        };
        let members = dialog.missing_members(id);
        self.prune_missing_members(id, members, window, cx);
    }

    fn prune_missing_members(
        &mut self,
        id: Uuid,
        members: Vec<FolderMember>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if members.is_empty() {
            return;
        }
        self.change_folders(
            FolderAction::PruneMissing { id, members },
            "Missing references removed from the folder.",
            window,
            cx,
        );
    }

    fn reorder(&mut self, id: Uuid, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.change_folders(
            FolderAction::Reorder { id, index },
            "Folder order saved for this mode.",
            window,
            cx,
        );
    }

    fn remove(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.change_folders(
            FolderAction::Remove { id },
            "Folder removed. Its members returned to Ungrouped.",
            window,
            cx,
        );
    }

    pub(super) fn folder_content(&self, dialog: &FolderDialog, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let mode = dialog.snapshot.mode_label();
        let mut content = col()
            .gap_3()
            .child(div().font_semibold().child(format!("Folders · {mode}")))
            .child(div().text_sm().text_color(p.muted).child(
                "Folders group the library. Filing, renaming, reordering or removing one never renames a world directory, moves a save or changes a launch preference.",
            ));
        if let Some(issue) = &dialog.snapshot.issue {
            content = content.child(self.folders_alert(issue.clone(), "folders-file-issue", p));
        }
        let stage = match &dialog.stage {
            Stage::Browse => self.folder_browse(dialog, p, cx),
            Stage::Name { id, input } => self.folder_name(*id, input, dialog, p, cx),
            Stage::Picker { id, checked } => self.folder_picker(*id, checked, dialog, p, cx),
        };
        content = content.child(stage);
        if let Some(notice) = &dialog.notice {
            content = content.child(self.accessibility.text(
                div().text_sm().text_color(p.muted).child(notice.clone()),
                "folders-notice",
                notice.clone(),
                Role::Status,
            ));
        }
        content.into_any_element()
    }

    fn folders_alert(&self, message: String, id: &'static str, p: Palette) -> AnyElement {
        self.accessibility
            .text(
                div()
                    .bg(p.layer)
                    .p_2()
                    .text_sm()
                    .text_color(p.warning)
                    .child(message.clone()),
                id,
                message,
                Role::Alert,
            )
            .into_any_element()
    }

    fn folder_browse(&self, dialog: &FolderDialog, p: Palette, cx: &Context<Self>) -> AnyElement {
        let mode = dialog.snapshot.mode_label();
        let disabled = dialog.pending || dialog.snapshot.issue.is_some();
        let mut content = col().gap_2().child(row().gap_2().child(self.control(
            label(
                compact_action("folders-new", p, Partition::Neutral, disabled, cx),
                "New folder",
                p,
                Partition::Neutral,
                disabled,
            ),
            "folders-new",
            "New folder",
            Role::Button,
            disabled,
            None,
            cx,
            |this, window, cx| {
                if let Some(dialog) = this.folders.as_mut() {
                    dialog.begin_name(None, String::new(), window, cx);
                }
                cx.notify();
            },
        )));
        let folders = dialog.snapshot.scoped();
        if folders.is_empty() {
            content = content.child(div().text_sm().text_color(p.muted).child(format!(
                "No folders in {mode}. Library items stay in Ungrouped."
            )));
        }
        for folder in &folders {
            let id = folder.id;
            let selected = dialog.selected == Some(id);
            let heading = format!("{} folder, {mode}", folder.label);
            let count = folder.members.len();
            let entry = Button::new(SharedString::from(format!("folder-row-{id}")))
                .ghost()
                .w_full()
                .justify_start()
                .px_2()
                .h(px(30.))
                .when(selected, |button| button.bg(p.selected))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(div().truncate().child(folder.label.clone()))
                        .child(div().text_xs().text_color(p.muted).child(count.to_string())),
                );
            content = content.child(self.control(
                entry,
                SharedString::from(format!("folder-row-{id}")),
                &heading,
                Role::ListBoxOption,
                disabled,
                Some(selected),
                cx,
                move |this, _, cx| {
                    if let Some(dialog) = this.folders.as_mut() {
                        dialog.selected = Some(id);
                    }
                    cx.notify();
                },
            ));
        }
        let Some(selected) = dialog.selected.and_then(|id| dialog.snapshot.folder(id)) else {
            return content.into_any_element();
        };
        let id = selected.id;
        let index = folders
            .iter()
            .position(|folder| folder.id == id)
            .unwrap_or(0);
        let len = folders.len();
        let up = reorder_target(index, len, -1);
        let down = reorder_target(index, len, 1);
        let missing = dialog.missing_members(id);
        let folder_label = selected.label.clone();
        let rename_label = format!("Rename {folder_label} folder");
        content = content.child(
            row()
                .flex_wrap()
                .gap_2()
                .child(self.control(
                    label(
                        compact_action("folder-rename", p, Partition::Neutral, disabled, cx),
                        "Rename",
                        p,
                        Partition::Neutral,
                        disabled,
                    ),
                    "folder-rename",
                    &rename_label,
                    Role::Button,
                    disabled,
                    None,
                    cx,
                    move |this, window, cx| {
                        if let Some(dialog) = this.folders.as_mut() {
                            let label = dialog
                                .snapshot
                                .folder(id)
                                .map(|folder| folder.label.clone())
                                .unwrap_or_default();
                            dialog.begin_name(Some(id), label, window, cx);
                        }
                        cx.notify();
                    },
                ))
                .child(self.control(
                    label(
                        compact_action("folder-file", p, Partition::Neutral, disabled, cx),
                        "File items…",
                        p,
                        Partition::Neutral,
                        disabled,
                    ),
                    "folder-file",
                    "File items in this folder",
                    Role::Button,
                    disabled,
                    None,
                    cx,
                    move |this, _, cx| {
                        if let Some(dialog) = this.folders.as_mut() {
                            dialog.begin_picker(id);
                        }
                        cx.notify();
                    },
                ))
                .child(self.control(
                    label(
                        compact_action(
                            "folder-up",
                            p,
                            Partition::Neutral,
                            disabled || up.is_none(),
                            cx,
                        ),
                        "Move up",
                        p,
                        Partition::Neutral,
                        disabled || up.is_none(),
                    ),
                    "folder-up",
                    "Move folder up",
                    Role::Button,
                    disabled || up.is_none(),
                    None,
                    cx,
                    move |this, window, cx| {
                        if let Some(target) = up {
                            this.reorder(id, target, window, cx);
                        }
                    },
                ))
                .child(self.control(
                    label(
                        compact_action(
                            "folder-down",
                            p,
                            Partition::Neutral,
                            disabled || down.is_none(),
                            cx,
                        ),
                        "Move down",
                        p,
                        Partition::Neutral,
                        disabled || down.is_none(),
                    ),
                    "folder-down",
                    "Move folder down",
                    Role::Button,
                    disabled || down.is_none(),
                    None,
                    cx,
                    move |this, window, cx| {
                        if let Some(target) = down {
                            this.reorder(id, target, window, cx);
                        }
                    },
                ))
                .child(self.control(
                    label(
                        compact_action("folder-remove", p, Partition::Neutral, disabled, cx),
                        "Remove folder",
                        p,
                        Partition::Neutral,
                        disabled,
                    ),
                    "folder-remove",
                    &format!("Remove {folder_label} folder"),
                    Role::Button,
                    disabled,
                    None,
                    cx,
                    move |this, window, cx| this.remove(id, window, cx),
                )),
        );
        content = content.child(
            div()
                .pt_2()
                .font_semibold()
                .child(format!("{} members", selected.members.len())),
        );
        if selected.members.is_empty() {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("This folder is empty."),
            );
        }
        for entry in &selected.members {
            content = content.child(self.folder_member(entry, dialog, id, p, cx));
        }
        if !missing.is_empty() {
            content = content.child(self.control(
                label(
                    compact_action("folder-prune", p, Partition::Neutral, disabled, cx),
                    "Remove missing references",
                    p,
                    Partition::Neutral,
                    disabled,
                ),
                "folder-prune",
                "Remove missing references from this folder",
                Role::Button,
                disabled,
                None,
                cx,
                move |this, window, cx| this.prune_missing(id, window, cx),
            ));
        }
        content
            .child(div().text_sm().text_color(p.muted).child(
                "An item leaves its previous folder when filed. Removing a folder returns every member to Ungrouped and deletes nothing.",
            ))
            .into_any_element()
    }

    fn folder_member(
        &self,
        entry: &FolderEntry,
        dialog: &FolderDialog,
        id: Uuid,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = dialog
            .snapshot
            .item(&entry.member)
            .map(|item| item.name.clone())
            .unwrap_or_else(|| match &entry.member {
                FolderMember::World { directory, .. } => directory.clone(),
                FolderMember::Instance { id } => format!("Instance {id}"),
            });
        let (note, enabled) = match entry.resolution {
            MemberResolution::Resolved => ("Valid now", true),
            MemberResolution::Missing => ("Missing", true),
            MemberResolution::Unknown => ("Unknown · Refresh to check", false),
        };
        let missing = entry.resolution == MemberResolution::Missing;
        let action = if missing {
            "Remove from folder"
        } else {
            "Unfile"
        };
        let notice = if missing {
            "Missing reference removed from the folder."
        } else {
            "Item returned to Ungrouped."
        };
        let mut body = col()
            .w_full()
            .gap_1()
            .py_1()
            .border_t_1()
            .border_color(p.stroke)
            .child(div().truncate().text_sm().child(name.clone()))
            .child(div().text_xs().text_color(p.muted).child(note));
        let member = entry.member.clone();
        let action_label = format!("{action} {name}");
        let member_id = member_key(&entry.member);
        let action_id = SharedString::from(format!("folder-member-{id}-{member_id}"));
        body = body.child(self.control(
            label(
                compact_action(action_id.clone(), p, Partition::Neutral, !enabled, cx),
                action,
                p,
                Partition::Neutral,
                !enabled,
            ),
            action_id,
            &action_label,
            Role::Button,
            !enabled,
            None,
            cx,
            move |this, window, cx| {
                if missing {
                    this.prune_missing_members(id, vec![member.clone()], window, cx);
                } else {
                    this.unfile(id, member.clone(), notice, window, cx);
                }
            },
        ));
        self.accessibility
            .group(
                body,
                format!("folder-member-{id}-{member_id}"),
                name,
                Role::Group,
            )
            .into_any_element()
    }

    fn folder_name(
        &self,
        id: Option<Uuid>,
        input: &Entity<InputState>,
        dialog: &FolderDialog,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let disabled = dialog.pending || dialog.snapshot.issue.is_some();
        let primary = if id.is_some() {
            "Rename folder"
        } else {
            "Create folder"
        };
        col()
            .gap_2()
            .child(div().text_sm().child(match id {
                Some(_) => "Folder name. Only the label changes; members keep their places.",
                None => "New folder name. Labels are unique within this mode.",
            }))
            .child(self.accessibility.input(
                Input::new(input).small().bordered(true),
                "Folder name",
                Role::TextInput,
                input,
                disabled,
                cx,
            ))
            .child(
                row()
                    .gap_2()
                    .child(self.control(
                        label(
                            compact_action("folder-save", p, Partition::Primary, disabled, cx),
                            primary,
                            p,
                            Partition::Primary,
                            disabled,
                        ),
                        "folder-save",
                        primary,
                        Role::Button,
                        disabled,
                        None,
                        cx,
                        |this, window, cx| this.submit_folder_name(window, cx),
                    ))
                    .child(self.control(
                        label(
                            compact_action("folder-cancel", p, Partition::Neutral, false, cx),
                            "Cancel",
                            p,
                            Partition::Neutral,
                            false,
                        ),
                        "folder-cancel",
                        "Cancel folder change",
                        Role::Button,
                        false,
                        None,
                        cx,
                        |this, _, cx| {
                            if let Some(dialog) = this.folders.as_mut() {
                                dialog.stage = Stage::Browse;
                                dialog.error = None;
                            }
                            cx.notify();
                        },
                    )),
            )
            .into_any_element()
    }

    fn folder_picker(
        &self,
        id: Uuid,
        checked: &HashSet<FolderMember>,
        dialog: &FolderDialog,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let disabled = dialog.pending || dialog.snapshot.issue.is_some();
        let target = dialog
            .snapshot
            .folder(id)
            .map(|folder| folder.label.clone())
            .unwrap_or_default();
        let mut content = col()
            .gap_2()
            .child(div().font_semibold().child(format!("File items into “{target}”")))
            .child(div().text_sm().text_color(p.muted).child(
                "Choose one or more items. Filing moves an item out of its previous folder. Only items that resolve now are listed.",
            ));
        if dialog.snapshot.items.is_empty() {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("No items to file in this mode."),
            );
        }
        for item in &dialog.snapshot.items {
            let member = item.member.clone();
            let checked_now = checked.contains(&member);
            let already = item.folder == Some(id);
            let item_label = format!(
                "{}, {}{}",
                item.name,
                item.folder_text(),
                if already {
                    ", already in this folder"
                } else {
                    ""
                }
            );
            let pick_id =
                SharedString::from(format!("folder-pick-{id}-{}", member_key(&item.member)));
            let button = Button::new(pick_id.clone())
                .ghost()
                .w_full()
                .justify_start()
                .px_2()
                .h(px(34.))
                .when(checked_now, |button| button.bg(p.selected))
                .child(
                    row()
                        .w_full()
                        .gap_2()
                        .child(div().w(px(12.)).child(if checked_now { "✓" } else { "" }))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .items_start()
                                .child(div().truncate().child(item.name.clone()))
                                .child(div().text_xs().text_color(p.muted).child(format!(
                                    "{} · {}",
                                    item.detail,
                                    item.folder_text()
                                ))),
                        ),
                );
            content = content.child(self.control(
                button,
                pick_id,
                &item_label,
                Role::CheckBox,
                disabled || already,
                Some(checked_now),
                cx,
                move |this, _, cx| {
                    if let Some(dialog) = this.folders.as_mut()
                        && let Stage::Picker { checked, .. } = &mut dialog.stage
                        && !checked.remove(&member)
                    {
                        checked.insert(member.clone());
                    }
                    cx.notify();
                },
            ));
        }
        content = content.child(
            row()
                .gap_2()
                .child(self.control(
                    label(
                        compact_action("folder-file-save", p, Partition::Primary, disabled, cx),
                        "File selected",
                        p,
                        Partition::Primary,
                        disabled,
                    ),
                    "folder-file-save",
                    "File selected items in this folder",
                    Role::Button,
                    disabled,
                    None,
                    cx,
                    move |this, window, cx| this.file_selected(id, window, cx),
                ))
                .child(self.control(
                    label(
                        compact_action("folder-file-cancel", p, Partition::Neutral, false, cx),
                        "Cancel",
                        p,
                        Partition::Neutral,
                        false,
                    ),
                    "folder-file-cancel",
                    "Cancel filing items",
                    Role::Button,
                    false,
                    None,
                    cx,
                    |this, _, cx| {
                        if let Some(dialog) = this.folders.as_mut() {
                            dialog.stage = Stage::Browse;
                            dialog.error = None;
                        }
                        cx.notify();
                    },
                )),
        );
        content.into_any_element()
    }
}

fn member_key(member: &FolderMember) -> String {
    match member {
        FolderMember::Instance { id } => format!("instance-{id}"),
        FolderMember::World {
            instance,
            directory,
        } => format!("world-{instance}-{directory}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(issue: Option<&str>, known: &[Uuid]) -> FoldersSnapshot {
        FoldersSnapshot {
            mode: LibraryMode::Worlds,
            scope: FolderScope::Worlds,
            issue: issue.map(str::to_owned),
            folders: Some(FolderSnapshot {
                revision: Some(Uuid::new_v4()),
                folders: known
                    .iter()
                    .map(|id| FolderView {
                        id: *id,
                        label: format!("Folder {id}"),
                        scope: FolderScope::Worlds,
                        members: Vec::new(),
                    })
                    .collect(),
            }),
            items: Vec::new(),
        }
    }

    fn dialog(
        stage: Stage,
        selected: Option<Uuid>,
        known: &[Uuid],
        pending: bool,
        issue: Option<&str>,
    ) -> FolderDialog {
        FolderDialog {
            snapshot: snapshot(issue, known),
            selected,
            stage,
            notice: None,
            error: Some("stale folder error".to_owned()),
            pending,
            _changes: None,
        }
    }

    fn picker() -> Stage {
        Stage::Picker {
            id: Uuid::new_v4(),
            checked: HashSet::new(),
        }
    }

    #[test]
    fn cancel_stage_maps_each_opener_to_its_control() {
        assert_eq!(Stage::Browse.opener(), None);
        assert_eq!(
            StageTarget::for_name(Some(Uuid::new_v4())),
            StageTarget::Rename
        );
        assert_eq!(StageTarget::for_name(None), StageTarget::Create);
        assert_eq!(picker().opener(), Some(StageTarget::Picker));
        for (target, id) in [
            (StageTarget::Create, "folders-new"),
            (StageTarget::Rename, "folder-rename"),
            (StageTarget::Picker, "folder-file"),
        ] {
            assert_eq!(target.id(), id);
            assert_eq!(stage_focus(target, false, false, true), Some(id));
        }
        // Only Create reaches its control without a selected folder.
        assert_eq!(
            stage_focus(StageTarget::Create, false, false, false),
            Some("folders-new")
        );
        assert_eq!(stage_focus(StageTarget::Rename, false, false, false), None);
        assert_eq!(stage_focus(StageTarget::Picker, false, false, false), None);
        // A pending change or a snapshot issue disables every control.
        for target in [
            StageTarget::Create,
            StageTarget::Rename,
            StageTarget::Picker,
        ] {
            assert_eq!(stage_focus(target, true, false, true), None);
            assert_eq!(stage_focus(target, false, true, true), None);
        }
    }

    #[test]
    fn cancel_stage_returns_to_the_list_even_without_a_focus_target() {
        let id = Uuid::new_v4();
        for (pending, issue) in [(true, None), (false, Some("needs attention"))] {
            let mut dialog = dialog(picker(), Some(id), &[id], pending, issue);
            assert_eq!(
                dialog.cancel_stage(),
                StageCancel::ReturnToBrowse { focus: None }
            );
            assert!(matches!(dialog.stage, Stage::Browse));
            assert_eq!(dialog.error, None);
        }
    }

    #[test]
    fn cancel_stage_queues_focus_only_for_a_live_opener() {
        let id = Uuid::new_v4();
        let mut live = dialog(picker(), Some(id), &[id], false, None);
        assert_eq!(
            live.cancel_stage(),
            StageCancel::ReturnToBrowse {
                focus: Some("folder-file")
            }
        );
        assert!(matches!(live.stage, Stage::Browse));

        let mut missing = dialog(picker(), Some(id), &[], false, None);
        assert_eq!(
            missing.cancel_stage(),
            StageCancel::ReturnToBrowse { focus: None }
        );
        assert!(matches!(missing.stage, Stage::Browse));
    }

    #[test]
    fn cancel_stage_on_the_list_closes_the_dialog() {
        let mut dialog = dialog(Stage::Browse, None, &[], false, None);
        assert_eq!(dialog.cancel_stage(), StageCancel::CloseDialog);
        assert!(matches!(dialog.stage, Stage::Browse));
        assert_eq!(dialog.error.as_deref(), Some("stale folder error"));
    }
}
