/* SPDX-License-Identifier: MPL-2.0 */
//! Preview and confirmation for one Prism or MultiMC instance selected from
//! Home.
//!
//! The dialog is a thin view over `carbon_migrate`: discovery already
//! validated the source, and the pure plan owns every mapped, omitted or
//! refused value. Changing a personal-data option re-plans locally. Nothing is
//! written until the player chooses Import instance, and then the profile
//! service publishes through its own journal.
use super::*;
use carbon_migrate::{
    CategoryCounts, Decision, MigrationPlan, PlanField, PlanOptions, PlanReason, SourceInstance,
};
use carbon_profiles::NewProfile;
use carbon_profiles::migration::{MigrationTree, source_digest};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};

/// Personal data the player can choose to carry with the instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MigrationOption {
    World(usize),
    Screenshots,
    ServerAddress,
}

impl MigrationOption {
    fn id(self) -> gpui::ElementId {
        match self {
            Self::World(index) => ("migration-option-world", index).into(),
            Self::Screenshots => "migration-option-screenshots".into(),
            Self::ServerAddress => "migration-option-server".into(),
        }
    }
}

/// The reviewed source and the current plan for it.
pub(crate) struct MigrationDialog {
    source_path: PathBuf,
    source: SourceInstance,
    /// [`carbon_profiles::migration::source_digest`] taken when this preview
    /// was opened. Publication is bound to it, so a source that changes while
    /// the player is deciding refuses instead of importing unreviewed files.
    reviewed_digest: String,
    options: PlanOptions,
    plan: MigrationPlan,
}

impl MigrationDialog {
    /// Validate the selected path before reading file contents. The discovery
    /// used for display must be bracketed by matching whole-source digests.
    pub(crate) fn review(path: PathBuf) -> Result<Self, String> {
        let initial = carbon_migrate::discover(&path).map_err(|error| error.to_string())?;
        let before = source_digest(&path)?;
        Self::finish_review(path, initial, before)
    }

    fn finish_review(
        path: PathBuf,
        initial: SourceInstance,
        before: String,
    ) -> Result<Self, String> {
        let source = carbon_migrate::discover(&path).map_err(|error| error.to_string())?;
        if initial != source || before != source_digest(&path)? {
            return Err("The source changed while preparing the preview. Select it again to review the changes.".into());
        }
        Ok(Self::new(path, source, before))
    }

    fn new(source_path: PathBuf, source: SourceInstance, reviewed_digest: String) -> Self {
        let options = PlanOptions::default();
        let plan = carbon_migrate::plan(&source, options.clone());
        Self {
            source_path,
            source,
            reviewed_digest,
            options,
            plan,
        }
    }

    fn option(&self, option: MigrationOption) -> bool {
        match option {
            MigrationOption::World(index) => self
                .source
                .world_names
                .get(index)
                .is_some_and(|name| self.options.worlds.contains(name)),
            MigrationOption::Screenshots => self.options.include_screenshots,
            MigrationOption::ServerAddress => self.options.include_server_address,
        }
    }

    fn toggle(&mut self, option: MigrationOption, importing: bool) {
        // A queued activation can arrive after confirmation has frozen the
        // request, even if the next frame already shows disabled controls.
        if importing {
            return;
        }
        let included = !self.option(option);
        match option {
            MigrationOption::World(index) => {
                let Some(world) = self.source.world_names.get(index) else {
                    return;
                };
                if included {
                    self.options.worlds.push(world.clone());
                } else {
                    self.options.worlds.retain(|name| name != world);
                }
            }
            MigrationOption::Screenshots => self.options.include_screenshots = included,
            MigrationOption::ServerAddress => self.options.include_server_address = included,
        }
        // Planning is pure and reads only the discovered record, so the
        // preview follows the toggle without touching the source again.
        self.plan = carbon_migrate::plan(&self.source, self.options.clone());
    }

    pub(super) fn publishable(&self) -> bool {
        self.plan.publishable()
    }

    fn record(&self) -> Option<NewProfile> {
        self.plan.record.clone()
    }

    fn trees(&self) -> Vec<MigrationTree> {
        self.plan.trees.clone()
    }

    fn summary(&self) -> String {
        format!(
            "{} mapped · {} omitted · {} refused",
            self.plan.mapped, self.plan.omitted, self.plan.refused
        )
    }

    fn shape(&self) -> &'static str {
        match self.source.shape {
            carbon_migrate::LauncherShape::Prism => "Prism instance",
            carbon_migrate::LauncherShape::MultiMc => "MultiMC instance",
        }
    }

    fn counts(&self) -> CategoryCounts {
        self.source.categories
    }

    fn address(&self) -> Option<&str> {
        self.source.settings.server_address.as_deref()
    }
}

/// One preview row reduced to text, so the render mapping and its tests share
/// one source of truth.
struct PreviewRow {
    id: String,
    label: &'static str,
    decision: Decision,
    value: String,
    reason: String,
}

impl PreviewRow {
    fn accessibility(&self) -> String {
        format!("{}: {}. {}", self.label, self.value, self.reason)
    }
}

fn preview_rows(plan: &MigrationPlan) -> Vec<PreviewRow> {
    plan.rows
        .iter()
        .enumerate()
        .map(|(position, row)| {
            let value = if row.selected == row.effective {
                row.selected.clone()
            } else {
                format!("{} → {}", row.selected, row.effective)
            };
            PreviewRow {
                id: format!("migration-row-{position}"),
                label: field_label(row.field),
                decision: row.decision,
                value,
                reason: reason_text(&row.reason),
            }
        })
        .collect()
}

fn field_label(field: PlanField) -> &'static str {
    match field {
        PlanField::Name => "Instance name",
        PlanField::Version => "Minecraft version",
        PlanField::Memory => "Maximum memory",
        PlanField::Window => "Window size",
        PlanField::Maximize => "Launch maximized",
        PlanField::ServerAddress => "Server address",
        PlanField::Loader => "Loader requirement",
        PlanField::Mods => "Mods",
        PlanField::Config => "Config",
        PlanField::DefaultConfigs => "Default configs",
        PlanField::Kubejs => "KubeJS",
        PlanField::ResourcePacks => "Resource packs",
        PlanField::ShaderPacks => "Shader packs",
        PlanField::Worlds => "Worlds",
        PlanField::Screenshots => "Screenshots",
        PlanField::Options => "options.txt",
        PlanField::Source => "Source files",
    }
}

fn reason_text(reason: &PlanReason) -> String {
    match reason {
        PlanReason::Mapped => "Mapped exactly.".to_owned(),
        PlanReason::SourceDidNotOverride => "The instance did not override this.".to_owned(),
        PlanReason::Empty => "Nothing to copy.".to_owned(),
        PlanReason::VersionUnsupported { declared } => {
            format!("{declared} is not a supported version.")
        }
        PlanReason::OptInNotSelected => "Not imported; opt in to include it.".to_owned(),
        PlanReason::AdditionalLoaderRequirement => {
            "Only one loader requirement fits the record.".to_owned()
        }
        PlanReason::NotCarried => "Not carried in this slice.".to_owned(),
        PlanReason::MemoryOutsideRange { selected } => {
            format!("{selected} MiB is outside 512 to 16384 MiB.")
        }
        PlanReason::WindowOutsideRange { width, height } => {
            format!("{width}x{height} is outside width 320 to 7680, height 240 to 4320.")
        }
        PlanReason::NameRejected { detail } => detail.clone(),
        PlanReason::AddressRejected { detail } => detail.clone(),
        PlanReason::CaseCollision { paths } => {
            format!("Case-only aliases: {}.", paths.join(", "))
        }
        PlanReason::WorldMissing { names } => {
            format!("Not in the source: {}.", names.join(", "))
        }
    }
}

fn decision_word(decision: Decision) -> &'static str {
    match decision {
        Decision::Mapped => "Mapped",
        Decision::Omitted => "Omitted",
        Decision::Refused => "Refused",
    }
}

/// Publish the reviewed plan on the background executor.
///
/// A refusal or a publication error stays in this window as an honest error;
/// the popup never closes on a failed import, so there is no silent partial
/// state to reopen.
pub(super) fn confirm(popup: &mut Popup, window: &mut Window, cx: &mut Context<Popup>) {
    if popup.importing {
        return;
    }
    let Some(dialog) = &popup.migration else {
        return;
    };
    if !dialog.publishable() {
        return;
    }
    let Some(record) = dialog.record() else {
        return;
    };
    let trees = dialog.trees();
    let source = dialog.source_path.clone();
    let reviewed_digest = dialog.reviewed_digest.clone();
    popup.importing = true;
    popup.error = None;
    let root = popup.root_path.clone();
    let _ = popup.owner.update(cx, |launcher, cx| {
        launcher.picker_open = true;
        cx.notify();
    });
    let work = cx.background_executor().spawn(async move {
        carbon_profiles::migration::publish_migration(
            &root,
            record,
            &source,
            &trees,
            &reviewed_digest,
        )
        .map(|profile| (profile, carbon_profiles::list(&root)))
    });
    cx.spawn_in(window, async move |this, cx| {
        let result = work.await;
        let _ = this.update_in(cx, |this, window, cx| {
            this.importing = false;
            let _ = this.owner.update(cx, |launcher, cx| {
                launcher.picker_open = false;
                cx.notify();
            });
            match result {
                Ok((profile, profiles)) => {
                    let _ = this.owner.update(cx, |launcher, cx| {
                        launcher.migration_imported(profile, profiles, cx);
                        cx.notify();
                    });
                    window.remove_window();
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            }
        });
    })
    .detach();
    cx.notify();
}

fn option_toggle(
    popup: &Popup,
    dialog: &MigrationDialog,
    option: MigrationOption,
    name: String,
    detail: String,
    cx: &Context<Popup>,
) -> super::super::accessibility::Semantic {
    let p = popup.palette;
    let checked = dialog.option(option);
    let id = option.id();
    let button = Button::new(id.clone())
        .ghost()
        .disabled(popup.importing)
        .w_full()
        .justify_start()
        .px_2()
        .h(px(34.))
        .when(checked, |button| button.bg(p.selected))
        .child(
            div()
                .flex()
                .w_full()
                .gap_2()
                .child(div().w(px(12.)).child(if checked { "✓" } else { "" }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .child(div().truncate().child(name.clone()))
                        .child(div().text_xs().text_color(p.muted).child(detail)),
                ),
        );
    popup
        .control(
            button,
            id,
            &name,
            Role::CheckBox,
            popup.importing,
            Some(checked),
            cx,
            move |this, _, cx| {
                if let Some(dialog) = this.migration.as_mut() {
                    dialog.toggle(option, this.importing);
                }
                cx.notify();
            },
        )
        .within_scroller(&popup.migration_scroll)
}

/// The scrollable body of the migration preview.
pub(super) fn content(popup: &Popup, dialog: &MigrationDialog, cx: &Context<Popup>) -> gpui::Div {
    let p = popup.palette;
    let counts = dialog.counts();
    let mut content = div().flex().flex_col().gap_3().w_full();
    content = content
        .child(
            popup.accessibility.text(
                div()
                    .text_lg()
                    .font_semibold()
                    .child(dialog.source.display_name.clone()),
                "migration-source-name",
                dialog.source.display_name.clone(),
                Role::Heading,
            ),
        )
        .child(popup.accessibility.text(
            div().text_sm().text_color(p.muted).child(format!(
                "{} · {}",
                dialog.shape(),
                dialog.source.version
            )),
            "migration-source-shape",
            format!("{} · {}", dialog.shape(), dialog.source.version),
            Role::Label,
        ))
        .child(popup.accessibility.text(
            div().text_sm().child(dialog.summary()),
            "migration-summary",
            dialog.summary(),
            Role::Label,
        ));
    let scope = "Preview only. The source instance is read and copied, never changed. Choose Import instance to create a separate Carbon instance.";
    content = content.child(popup.accessibility.text(
        div().text_sm().text_color(p.muted).child(scope),
        "migration-scope",
        scope,
        Role::Label,
    ));

    let mut options = div().flex().flex_col().gap_1().w_full();
    options = options.child(popup.accessibility.text(
        div().text_sm().font_semibold().child("Personal data"),
        "migration-options-heading",
        "Personal data",
        Role::Heading,
    ));
    for (index, world) in dialog.source.world_names.iter().enumerate() {
        options = options.child(option_toggle(
            popup,
            dialog,
            MigrationOption::World(index),
            format!("Include world {world}"),
            "Copy this save into the new instance.".to_owned(),
            cx,
        ));
    }
    if counts.screenshots > 0 {
        let unit = if counts.screenshots == 1 {
            "file"
        } else {
            "files"
        };
        options = options.child(option_toggle(
            popup,
            dialog,
            MigrationOption::Screenshots,
            format!("Include screenshots ({} {unit})", counts.screenshots),
            "Copies the source screenshots into the new instance.".to_owned(),
            cx,
        ));
    }
    if let Some(address) = dialog.address() {
        options = options.child(option_toggle(
            popup,
            dialog,
            MigrationOption::ServerAddress,
            format!("Include server address ({address})"),
            "Binds the new instance to this saved address.".to_owned(),
            cx,
        ));
    }
    content = content.child(options);

    content = content.child(popup.accessibility.text(
        div().text_sm().font_semibold().child("Plan"),
        "migration-plan-heading",
        "Plan",
        Role::Heading,
    ));
    for row in preview_rows(&dialog.plan) {
        let tone = match row.decision {
            Decision::Mapped => p.ink(),
            Decision::Omitted => p.muted.into(),
            Decision::Refused => p.warning.into(),
        };
        let entry = div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .py_2()
            .border_b_1()
            .border_color(p.stroke)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .child(div().text_sm().font_semibold().child(row.label))
                    .child(
                        div()
                            .text_xs()
                            .text_color(tone)
                            .child(decision_word(row.decision)),
                    ),
            )
            .child(div().text_xs().text_color(p.muted).child(row.value.clone()))
            .when(row.decision != Decision::Mapped, |entry| {
                entry.child(div().text_xs().text_color(tone).child(row.reason.clone()))
            });
        content = content.child(popup.accessibility.text(
            entry,
            row.id.clone(),
            row.accessibility(),
            Role::Label,
        ));
    }
    if !dialog.publishable() {
        let blocked = "Import is unavailable until the refused rows are resolved. Cancel keeps the source unchanged.";
        content = content.child(popup.accessibility.text(
            div().text_sm().text_color(p.warning).child(blocked),
            "migration-blocked",
            blocked,
            Role::Alert,
        ));
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_migrate::{
        CategoryCounts, GameDirectory, LauncherShape, SourceComponent, SourceSettings, WindowSize,
    };

    fn forest_source() -> SourceInstance {
        SourceInstance {
            shape: LauncherShape::Prism,
            display_name: "Forest Migration".to_owned(),
            version: "1.20.1".to_owned(),
            components: vec![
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
            ],
            game_directory: GameDirectory::Minecraft,
            categories: CategoryCounts {
                mods: 2,
                config: 1,
                default_configs: 1,
                kubejs: 1,
                resource_packs: 1,
                shader_packs: 1,
                worlds: 2,
                screenshots: 1,
            },
            mod_files: vec!["alpha.jar".to_owned(), "beta.jar".to_owned()],
            world_names: vec!["Alpha".to_owned(), "Beta".to_owned()],
            case_collisions: Vec::new(),
            settings: SourceSettings {
                memory_mib: Some(4096),
                window: Some(WindowSize {
                    width: 1280,
                    height: 720,
                }),
                launch_maximized: false,
                server_address: Some("play.example.invalid".to_owned()),
                options_file: true,
            },
        }
    }

    #[test]
    fn default_preview_keeps_personal_data_with_the_source() {
        let dialog = MigrationDialog::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        assert!(dialog.publishable());
        assert_eq!(dialog.summary(), "12 mapped · 5 omitted · 0 refused");
        assert_eq!(dialog.trees().len(), 6);
        assert!(dialog.trees().iter().all(
            |tree| !tree.destination.starts_with("saves") && tree.destination != "screenshots"
        ));
        let record = dialog.record().expect("publishable record");
        assert_eq!(record.memory_mib, 4096);
        assert_eq!((record.window_width, record.window_height), (1280, 720));
        assert_eq!(record.server_address, None);
        assert!(record.imported_pack.is_some());
    }

    #[test]
    fn opt_ins_reach_the_record_and_the_trees() {
        let mut dialog = MigrationDialog::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        for option in [
            MigrationOption::World(0),
            MigrationOption::World(1),
            MigrationOption::Screenshots,
            MigrationOption::ServerAddress,
        ] {
            dialog.toggle(option, false);
        }
        // The world affordance carries the discovered names, not a flag, so
        // each selected world is its own tree.
        assert_eq!(dialog.options.worlds, ["Alpha", "Beta"]);
        assert_eq!(dialog.trees().len(), 9);
        for world in ["saves/Alpha", "saves/Beta"] {
            assert!(
                dialog.trees().iter().any(|tree| tree.destination == world),
                "{world}"
            );
        }
        assert!(
            !dialog
                .trees()
                .iter()
                .any(|tree| tree.destination == "saves")
        );
        assert!(
            dialog
                .trees()
                .iter()
                .any(|tree| tree.destination == "screenshots")
        );
        let record = dialog.record().expect("publishable record");
        assert_eq!(
            record.server_address.as_ref().map(ServerAddress::as_str),
            Some("play.example.invalid")
        );
        assert_eq!(
            dialog.plan.row(PlanField::Worlds).map(|row| row.decision),
            Some(Decision::Mapped)
        );
        assert_eq!(
            dialog
                .plan
                .row(PlanField::ServerAddress)
                .map(|row| row.decision),
            Some(Decision::Mapped)
        );
    }

    #[test]
    fn refusal_blocks_publication_and_names_the_reason() {
        let mut source = forest_source();
        source.settings.memory_mib = Some(128);
        source.settings.window = Some(WindowSize {
            width: 8000,
            height: 300,
        });
        let dialog = MigrationDialog::new(PathBuf::from("source"), source, "reviewed".to_owned());
        assert!(!dialog.publishable());
        assert_eq!(dialog.record(), None);
        assert!(dialog.trees().is_empty());
        let memory = dialog.plan.row(PlanField::Memory).expect("memory row");
        assert_eq!(memory.decision, Decision::Refused);
        assert_eq!(
            memory.reason,
            PlanReason::MemoryOutsideRange { selected: 128 }
        );
        assert!(reason_text(&memory.reason).contains("512 to 16384"));
        let window = dialog.plan.row(PlanField::Window).expect("window row");
        assert_eq!(window.decision, Decision::Refused);
        assert!(reason_text(&window.reason).contains("320 to 7680"));
    }

    #[test]
    fn preview_lists_every_plan_row_once() {
        let dialog = MigrationDialog::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        let rows = preview_rows(&dialog.plan);
        assert_eq!(rows.len(), dialog.plan.rows.len());
        assert!(rows.iter().all(|row| !row.accessibility().is_empty()));
        let fields: Vec<_> = dialog.plan.rows.iter().map(|row| row.field).collect();
        for field in fields {
            assert!(!field_label(field).is_empty());
        }
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        use crate::dev_fixtures::{Set, prepare};
        let temp = tempfile::tempdir().unwrap();
        // Resolve the system temp parent (not the user-selected source).
        let root = temp.path().canonicalize().unwrap().join("migration");
        prepare(&root, Set::Migration, false).unwrap();
        (temp, root)
    }

    #[test]
    fn preview_does_not_write_the_destination_or_the_source() {
        let (_temp, root) = fixture();
        let source = root.join("source/forest-prism");
        let before = source_digest(&source).unwrap();
        let mut dialog = MigrationDialog::review(source.clone()).unwrap();
        dialog.toggle(MigrationOption::World(0), false);
        dialog.toggle(MigrationOption::ServerAddress, false);
        assert!(carbon_profiles::list(&root).unwrap().is_empty());
        assert!(!root.join("instances-v1").exists());
        assert_eq!(source_digest(&source).unwrap(), before);
    }

    #[test]
    fn queued_changes_are_ignored_until_import_finishes() {
        let mut dialog = MigrationDialog::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        dialog.toggle(MigrationOption::World(0), false);
        let submitted = dialog.plan.clone();
        for option in [
            MigrationOption::World(0),
            MigrationOption::World(1),
            MigrationOption::Screenshots,
            MigrationOption::ServerAddress,
        ] {
            dialog.toggle(option, true);
        }
        assert_eq!(dialog.plan, submitted);
        assert_eq!(dialog.options.worlds, ["Alpha"]);
        assert!(!dialog.options.include_screenshots);
        assert!(!dialog.options.include_server_address);
        // On a failed import, the same dialog is editable again.
        dialog.toggle(MigrationOption::World(1), false);
        dialog.toggle(MigrationOption::World(0), false);
        assert_eq!(dialog.options.worlds, ["Beta"]);
    }

    #[test]
    fn confirm_publishes_only_alpha_and_the_address_for_both_layouts() {
        for instance in ["forest-prism", "forest-multimc"] {
            let (_temp, root) = fixture();
            let source = root.join("source").join(instance);
            let before = source_digest(&source).unwrap();
            let mut dialog = MigrationDialog::review(source.clone()).unwrap();
            assert_eq!(dialog.source.world_names, ["Alpha", "Beta"]);
            dialog.toggle(MigrationOption::World(0), false);
            dialog.toggle(MigrationOption::ServerAddress, false);
            assert!(dialog.option(MigrationOption::World(0)));
            assert!(!dialog.option(MigrationOption::World(1)));
            assert_eq!(
                dialog.plan.row(PlanField::Worlds).unwrap().selected,
                "Alpha"
            );
            let profile = carbon_profiles::migration::publish_migration(
                &root,
                dialog.record().expect("publishable record"),
                &dialog.source_path,
                &dialog.trees(),
                &dialog.reviewed_digest,
            )
            .unwrap();
            assert_eq!(profile.id.get_version_num(), 4);
            let game = root
                .join("instances-v1")
                .join(profile.id.to_string())
                .join("game");
            assert!(game.join("saves/Alpha/level.dat").is_file());
            assert!(!game.join("saves/Beta").exists());
            assert!(game.join("mods/alpha.jar").is_file());
            assert!(!game.join("screenshots").exists());
            assert!(!game.join("options.txt").exists());
            let listed = carbon_profiles::list(&root).unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(
                listed[0].server_address.as_ref().map(ServerAddress::as_str),
                Some("play.example.invalid")
            );
            assert_eq!(
                (listed[0].window_width, listed[0].window_height),
                (1280, 720)
            );
            assert_eq!(listed[0].memory_mib, 4096);
            assert!(listed[0].imported_pack.is_some());
            assert_eq!(source_digest(&source).unwrap(), before);
        }
    }

    #[test]
    fn review_refuses_drift_before_or_during_the_preview_scan() {
        let (_temp, root) = fixture();
        let source = root.join("source/forest-prism");
        let initial = carbon_migrate::discover(&source).unwrap();
        // An inventory change between discovery and the first digest.
        std::fs::write(source.join("minecraft/mods/new.jar"), "synthetic").unwrap();
        let digest = source_digest(&source).unwrap();
        assert!(MigrationDialog::finish_review(source.clone(), initial, digest.clone()).is_err());

        // Same inventory and lengths, different content between the hashes.
        let current = carbon_migrate::discover(&source).unwrap();
        std::fs::write(source.join("minecraft/mods/new.jar"), "different").unwrap();
        assert_eq!(carbon_migrate::discover(&source).unwrap(), current);
        assert!(MigrationDialog::finish_review(source, current, digest).is_err());
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn publication_refuses_a_source_changed_after_review() {
        let (_temp, root) = fixture();
        let source = root.join("source/forest-prism");
        let dialog = MigrationDialog::review(source.clone()).unwrap();
        std::fs::write(source.join("minecraft/added.txt"), "new").unwrap();
        let error = carbon_profiles::migration::publish_migration(
            &root,
            dialog.record().expect("publishable record"),
            &dialog.source_path,
            &dialog.trees(),
            &dialog.reviewed_digest,
        )
        .unwrap_err();
        assert!(error.contains("changed since it was reviewed"), "{error}");
        assert!(carbon_profiles::list(&root).unwrap().is_empty());
        assert!(!root.join("instances-v1").exists());
    }
}
