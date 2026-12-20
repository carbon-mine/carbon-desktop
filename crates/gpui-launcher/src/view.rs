/* SPDX-License-Identifier: MPL-2.0 */
use super::*;
use crate::layout::{CONTEXT_WIDTH, LayoutStage, layout_stage, main_column_width};
use accesskit::Role;
use carbon_content::ContentState as ModState;
use carbon_profiles::{
    ContentCategory, ContentFolder, ContentFolderState, ContentRootState, FolderMember,
    MemberResolution,
};
use carbon_runtime::RuntimeStatus;
use carbon_store::{Generation, Phase};
use carbon_vanilla::{GameFileStoreState, GameFileStoreSummary};
use gpui::{AnyElement, SharedString, div};
use gpui_component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    input::Input,
};
use icons::Icon;
use library_folders::{
    FolderKey, FolderRequest, GroupedLibrary, LibraryItem, RecoveryRef, Section, reorder_target,
    scope_label,
};
use std::{borrow::Cow, rc::Rc};
use theme::{
    Palette, Partition, compact_action, label as control_label, partition, partition_strip,
};

pub(super) fn col() -> gpui::Div {
    div().flex().flex_col()
}
pub(super) fn row() -> gpui::Div {
    div().flex().items_center()
}
fn mod_inventory_status(state: ModState, enabled: bool) -> Cow<'static, str> {
    let recorded = if enabled { "Enabled" } else { "Disabled" };
    let issue = match state {
        ModState::Ready => return Cow::Borrowed(recorded),
        ModState::Untracked => return Cow::Borrowed("Untracked file"),
        ModState::Missing => "Missing file",
        ModState::Damaged => "Size changed",
        ModState::NameConflict => "Name conflict",
        ModState::UnsupportedKind => "Unsupported type",
        ModState::Interrupted => "Change interrupted",
    };
    Cow::Owned(format!("{recorded}, {issue}"))
}

/// Keep detail content mounted while softening only its first paint. The
/// wrapper adds no id, focus handle or hit area, so selection, scroll and
/// accessibility nodes are unchanged.
fn content_fade(body: AnyElement, opacity: f32) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .w_full()
        .when(opacity < 1.0, |wrapper| wrapper.opacity(opacity))
        .child(body)
        .into_any_element()
}
/// Below this main-column width the instance task row stacks its action under
/// the copy. It is independent of where the context column sits.
const TASK_STACK_MIN_WIDTH: f32 = 620.;
/// The resolved library stage and the width left for the main detail column.
#[derive(Clone, Copy)]
struct StagedDetail {
    stage: LayoutStage,
    main_width: f32,
}

impl StagedDetail {
    /// Context is beside the main detail only in the wide split.
    fn context_below(self) -> bool {
        self.stage != LayoutStage::Wide
    }

    /// A single-pane detail keeps the original stacked task row even when its
    /// width alone would fit the inline form.
    fn stack_task(self) -> bool {
        self.stage == LayoutStage::Single || self.main_width < TASK_STACK_MIN_WIDTH
    }
}
/// Shown instead of the backing instance's Play control when an instance is
/// embedded in a world detail. The staged foundation must never present the
/// instance's launch action as a way to play the selected world.
const WORLD_BACKING_ACTIONS: &str =
    "This screen does not launch a world. Launch the backing instance from Instances mode.";
fn command_row(p: Palette) -> gpui::Div {
    row()
        .w_full()
        .flex_wrap()
        .gap_2()
        .px_5()
        .py_3()
        .border_b_1()
        .border_color(p.stroke)
}

/// One command in a ranked detail surface. A primary command is always shown
/// inline; a secondary may move into the `More actions` overflow.
#[derive(Clone, Debug)]
pub(crate) struct DetailAction {
    pub(crate) id: &'static str,
    pub(crate) label: SharedString,
    pub(crate) primary: bool,
    /// A command is disabled exactly when it carries a reason, so an overflow
    /// row can never lose the explanation that makes it unavailable.
    pub(crate) disabled_reason: Option<SharedString>,
}

impl DetailAction {
    pub(crate) fn primary(id: &'static str, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            label: label.into(),
            primary: true,
            disabled_reason: None,
        }
    }

    pub(crate) fn secondary(id: &'static str, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            label: label.into(),
            primary: false,
            disabled_reason: None,
        }
    }

    pub(crate) fn disabled_if(mut self, disabled: bool, reason: impl Into<SharedString>) -> Self {
        if disabled {
            self.disabled_reason = Some(reason.into());
        }
        self
    }

    pub(crate) fn is_disabled(&self) -> bool {
        self.disabled_reason.is_some()
    }
}

/// How many secondary commands stay inline at this stage. The rest move into
/// the overflow, so widening never squeezes or clips a label.
fn inline_budget(stage: LayoutStage, width: f32) -> usize {
    let cap = match stage {
        LayoutStage::Wide => 3,
        LayoutStage::Standard => 2,
        LayoutStage::Compact | LayoutStage::Single => 1,
    };
    // One command needs about 150 px. Only shrink below the stage cap when the
    // detail column cannot seat the whole inline set.
    cap.min((width / 150.).floor().max(1.) as usize)
}

/// Split a ranked list into stable inline and overflow sets. Primaries never
/// overflow; secondary order is preserved in both sets.
pub(crate) fn inline_actions(
    stage: LayoutStage,
    width: f32,
    actions: &[DetailAction],
) -> (Vec<&DetailAction>, Vec<&DetailAction>) {
    let budget = inline_budget(stage, width);
    let mut inline = Vec::new();
    let mut overflow = Vec::new();
    let mut secondaries = 0;
    for action in actions {
        if action.primary || secondaries < budget {
            inline.push(action);
            if !action.primary {
                secondaries += 1;
            }
        } else {
            overflow.push(action);
        }
    }
    (inline, overflow)
}

/// The header's secondary `Targets…` command. A direct-server instance has no
/// targets to choose, and an open dialog or file picker owns the screen until
/// it closes. The command stays available in a world detail, which embeds the
/// backing instance without its Play control.
fn launch_targets_actions(
    server_address_present: bool,
    dialog_open: bool,
    profile_issue: Option<&str>,
) -> Vec<DetailAction> {
    if server_address_present {
        return Vec::new();
    }
    let reason =
        profile_issue.map_or_else(|| "Close the open dialog first.".to_owned(), str::to_owned);
    vec![
        DetailAction::secondary("launch-targets", "Targets…")
            .disabled_if(dialog_open || profile_issue.is_some(), reason),
    ]
}

impl Launcher {
    #[expect(
        clippy::too_many_arguments,
        reason = "A command binds styling, availability, and one action."
    )]
    pub(super) fn command<F>(
        &self,
        p: Palette,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        primary: bool,
        disabled: bool,
        cx: &Context<Self>,
        action: F,
    ) -> accessibility::Semantic
    where
        F: Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    {
        let treatment = if primary {
            Partition::Primary
        } else {
            Partition::Neutral
        };
        let id = id.into();
        let label = label.into();
        let button = control_label(
            compact_action(id.clone(), p, treatment, disabled, cx),
            label.clone(),
            p,
            treatment,
            disabled,
        );
        self.control(
            button,
            id,
            label.as_ref(),
            Role::Button,
            disabled,
            None,
            cx,
            action,
        )
    }

    /// Render a ranked command set: the inline prefix plus, when needed, one
    /// `More actions` command that owns the overflow popup. The same ranked
    /// list backs both places, so labels, order and disabled reasons agree.
    fn ranked_actions(
        &self,
        p: Palette,
        stage: LayoutStage,
        width: f32,
        actions: Vec<DetailAction>,
        opener: &'static str,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let (inline, overflow) = inline_actions(stage, width, &actions);
        let mut ranked = row().items_start().gap_2();
        for action in inline {
            ranked = ranked.child(self.detail_action_control(p, action, cx));
        }
        if !overflow.is_empty() {
            let overflow_actions: Vec<DetailAction> = overflow.into_iter().cloned().collect();
            ranked = ranked.child(self.command(
                p,
                opener,
                "More actions",
                false,
                false,
                cx,
                move |this, window, cx| {
                    this.open_more_actions(overflow_actions.clone(), opener, window, cx);
                },
            ));
        }
        ranked
    }

    fn detail_action_control(
        &self,
        p: Palette,
        action: &DetailAction,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let id = action.id;
        let disabled = action.is_disabled();
        let mut control = col().gap_1().child(self.command(
            p,
            id,
            action.label.clone(),
            action.primary,
            disabled,
            cx,
            move |this, window, cx| this.perform_detail_action(id, window, cx),
        ));
        if let Some(reason) = &action.disabled_reason {
            control = control.child(self.accessibility.text(
                div().text_xs().text_color(p.muted).child(reason.clone()),
                format!("{id}-reason"),
                reason.clone(),
                Role::Label,
            ));
        }
        control
    }

    pub(crate) fn open_more_actions(
        &mut self,
        actions: Vec<DetailAction>,
        opener: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popup.is_some() || self.picker_open {
            return;
        }
        popup::open(
            self,
            popup::Kind::Actions(popup::ActionsDialog::new(opener, actions)),
            window,
            cx,
        );
        cx.notify();
    }

    /// Run a detail command chosen inline or from the `More actions` popup.
    pub(crate) fn perform_detail_action(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            "play" => self.activate_primary(window, cx),
            "launch-targets" => self.open_targets(window, cx),
            "edit-profile" => self.editor(popup::Mode::Edit, window, cx),
            "change-icon" => self.open_icon_picker(window, cx),
            "clone-profile" => self.editor(popup::Mode::Clone, window, cx),
            "open-game-folder" => self.open_game_folder(cx),
            "reimport-pack" => self.pick(Picker::Pack, window, cx),
            "world-open-instance" => {
                if let Some(instance) = self.selected_world().map(|world| world.id.instance) {
                    self.apply_library_mode(LibraryMode::Instances, cx);
                    self.select_personal(instance, cx);
                }
            }
            _ => {}
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The toolbar binds its independent icon, text, and command state in one call."
    )]
    pub(super) fn toolbar_command(
        &self,
        p: Palette,
        id: &'static str,
        text: &'static str,
        icon: Icon,
        disabled: bool,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> accessibility::Semantic {
        let ink = if disabled { p.muted } else { p.ink };
        let button = compact_action(id, p, Partition::Neutral, disabled, cx).child(
            row()
                .gap_2()
                .text_color(ink)
                .child(icon.render(px(14.), ink))
                .child(text),
        );
        self.control(button, id, text, Role::Button, disabled, None, cx, action)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn control<F>(
        &self,
        button: Button,
        id: impl Into<gpui::ElementId>,
        label: &str,
        role: Role,
        disabled: bool,
        selected: Option<bool>,
        cx: &Context<Self>,
        action: F,
    ) -> accessibility::Semantic
    where
        F: Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    {
        let action = Rc::new(action);
        let click = action.clone();
        let weak = cx.weak_entity();
        let button = button.on_click(cx.listener(move |this, _, window, cx| {
            click(this, window, cx);
            cx.notify();
        }));
        self.accessibility.button(
            button,
            id.into(),
            label,
            role,
            disabled,
            selected,
            move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    action(this, window, cx);
                    cx.notify();
                });
            },
        )
    }

    fn sidebar(&self, p: Palette, narrow: bool, cx: &Context<Self>) -> AnyElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let (entries, empty_label, empty) = if self.review {
            let entries: Vec<AnyElement> = self
                .fixtures
                .iter()
                .flat_map(|store| &store.instances)
                .filter(|profile| profile.name.to_lowercase().contains(&query))
                .map(|item| {
                    let id = item.id;
                    self.entry(
                        format!("fixture-{id:?}"),
                        item.name.into(),
                        format!(
                            "Generation {:?} · {}",
                            item.generation,
                            fixture_status(item)
                        ),
                        id == self.fixture,
                        Icon::Instance,
                        p,
                        cx,
                        move |this, _, _| this.choose_fixture(id),
                    )
                })
                .collect();
            let empty = entries.is_empty();
            (entries, "No fixtures", empty)
        } else {
            self.library_rail(&query, p, cx)
        };
        let count = if self.review {
            self.fixtures
                .as_ref()
                .map_or(0, |items| items.instances.len())
        } else if self.library_mode == LibraryMode::Worlds {
            self.worlds.as_ref().map_or(0, |worlds| worlds.worlds.len())
        } else {
            self.profiles.len()
        };
        let list_title = if self.review {
            "Review fixtures"
        } else if self.library_mode == LibraryMode::Worlds {
            "Local worlds"
        } else {
            "Local instances"
        };
        let sidebar = col()
            .relative()
            .flex_none()
            .h_full()
            .w(if narrow {
                gpui::relative(1.)
            } else {
                px(self.rail_width).into()
            })
            .when(narrow, |rail| rail.min_w(px(0.)))
            .bg(p.frame)
            .border_r_1()
            .border_color(p.stroke)
            .child(
                row()
                    .px_3()
                    .py_3()
                    .justify_between()
                    .font_semibold()
                    .child(list_title)
                    .child(div().text_xs().text_color(p.muted).child(count.to_string())),
            )
            .child(div().px_3().child(self.accessibility.input(
                Input::new(&self.search).small(),
                if self.library_mode == LibraryMode::Worlds && !self.review {
                    "Find a world"
                } else {
                    "Find an instance"
                },
                Role::SearchInput,
                &self.search,
                false,
                cx,
            )))
            .when(!self.review, |rail| rail.child(self.folders_command(p, cx)))
            .child(
                self.accessibility.group(
                    col()
                        .id("instance-list")
                        .flex_1()
                        .min_h_0()
                        .px_3()
                        .py_2()
                        .gap(px(2.))
                        .overflow_y_scroll()
                        .track_scroll(&self.library_scroll)
                        .children(entries)
                        .when(empty, |list| {
                            list.child(div().px_2().py_2().text_color(p.muted).child(empty_label))
                        }),
                    "instances",
                    list_title,
                    Role::ListBox,
                ),
            )
            .child(
                self.accessibility.group(
                    partition_strip(p)
                        .border_t_1()
                        .border_color(p.stroke)
                        .child(
                            self.control(
                                partition(
                                    "library-nav",
                                    p,
                                    if !self.review {
                                        Partition::Selected
                                    } else {
                                        Partition::Neutral
                                    },
                                    self.popup.is_some(),
                                    cx,
                                )
                                .min_w_0()
                                .label("Library"),
                                "library-nav",
                                "Library",
                                Role::Button,
                                self.popup.is_some(),
                                None,
                                cx,
                                |this, window, cx| {
                                    this.switch_view(false, window, cx);
                                },
                            ),
                        )
                        .child(
                            self.control(
                                partition(
                                    "fixture-nav",
                                    p,
                                    if self.review {
                                        Partition::Selected
                                    } else {
                                        Partition::Neutral
                                    },
                                    self.popup.is_some(),
                                    cx,
                                )
                                .min_w_0()
                                .label("Review tools"),
                                "fixture-nav",
                                "Review tools",
                                Role::Button,
                                self.popup.is_some(),
                                None,
                                cx,
                                |this, window, cx| {
                                    this.switch_view(true, window, cx);
                                },
                            ),
                        ),
                    "navigation",
                    "Launcher sections",
                    Role::Group,
                ),
            )
            .when(!narrow, |rail| rail.child(self.rail_resizer(p, cx)));
        self.accessibility
            .group(sidebar, "library", "Instance library", Role::Pane)
            .into_any_element()
    }

    /// A bounded splitter at the rail edge. Dragging adjusts the width, and the
    /// focused handle supports arrow keys, Home/End, and Enter to reset.
    fn rail_resizer(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let resize = self.rail_resize_focus.clone();
        let handle = div()
            .id("rail-resizer")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-3.))
            .w(px(6.))
            .cursor_col_resize()
            .track_focus(&resize)
            .hover(|style| style.bg(p.stroke))
            .focus(|style| style.bg(p.muted))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.rail_drag = Some(RailDrag {
                        start_x: f32::from(event.position.x),
                        start_width: this.rail_width,
                    });
                    resize.focus(window);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let Some(width) = rail_width_for_key(
                    this.rail_width,
                    &event.keystroke.key,
                    event.keystroke.modifiers.shift,
                ) else {
                    return;
                };
                this.set_rail_width(width);
                cx.stop_propagation();
                cx.notify();
            }));
        self.accessibility
            .splitter(
                handle,
                "rail-resizer",
                "Resize instance library",
                RAIL_MIN_WIDTH,
                RAIL_MAX_WIDTH,
                self.rail_width,
                self.rail_resize_focus.clone(),
            )
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Each rendered library row has distinct text, selection, icon, and action."
    )]
    fn entry<F>(
        &self,
        id: String,
        name: String,
        subtitle: String,
        selected: bool,
        icon: Icon,
        p: Palette,
        cx: &Context<Self>,
        f: F,
    ) -> AnyElement
    where
        F: Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    {
        let id = SharedString::from(id);
        let label = format!("{name}, {subtitle}");
        let button = Button::new(id.clone())
            .ghost()
            .rounded(px(0.))
            .w_full()
            .h(px(45.))
            .justify_start()
            .px_2()
            .border_0()
            .border_l_2()
            .border_color(if selected { p.accent } else { p.frame })
            .when(selected, |button| button.bg(p.selected))
            .child(
                row().gap_2().min_w_0().child(mark(p, icon, false)).child(
                    col()
                        .min_w_0()
                        .items_start()
                        .child(div().truncate().font_semibold().child(name))
                        .child(div().text_xs().text_color(p.muted).child(subtitle)),
                ),
            );
        self.control(
            button,
            id,
            &label,
            Role::ListBoxOption,
            false,
            Some(selected),
            cx,
            move |this, win, cx| {
                f(this, win, cx);
                this.focus_detail(win);
            },
        )
        .within_scroller(&self.library_scroll)
        .into_any_element()
    }

    /// Create and manage controls above the library list. A corrupt folder
    /// file keeps the flat list and disables writes that could not preserve it.
    fn folders_command(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let available = self.folders.is_some() && self.folders_issue.is_none();
        let any = self
            .folders
            .as_ref()
            .is_some_and(|snapshot| !snapshot.folders.is_empty());
        row()
            .w_full()
            .flex_wrap()
            .gap_2()
            .px_3()
            .pb_2()
            .child(self.control(
                control_label(
                    compact_action("new-folder", p, Partition::Neutral, !available, cx),
                    "New folder",
                    p,
                    Partition::Neutral,
                    !available,
                ),
                "new-folder",
                "New folder",
                Role::Button,
                !available,
                None,
                cx,
                |this, window, cx| this.open_folder_dialog(FolderRequest::Create, window, cx),
            ))
            .when(any, |rail| {
                rail.child(self.control(
                    control_label(
                        compact_action("manage-folders", p, Partition::Neutral, !available, cx),
                        "Folders…",
                        p,
                        Partition::Neutral,
                        !available,
                    ),
                    "manage-folders",
                    "Manage folders",
                    Role::Button,
                    !available,
                    None,
                    cx,
                    |this, window, cx| {
                        this.open_folder_dialog(FolderRequest::Manage(None), window, cx)
                    },
                ))
            })
            .into_any_element()
    }

    /// The grouped library rail. Folder headings always paint, the ungrouped
    /// section is always last, and every stored reference stays reachable.
    fn library_rail(
        &self,
        query: &str,
        p: Palette,
        cx: &Context<Self>,
    ) -> (Vec<AnyElement>, &'static str, bool) {
        let searching = !query.trim().is_empty();
        let empty_label = library_status_label(self.library_mode, self.worlds_loading, query);
        let Some((items, grouped)) = self.grouped_library(query) else {
            return (Vec::new(), empty_label, true);
        };
        let library_empty = grouped.matches() == 0;
        let heads: Vec<FocusHandle> = grouped
            .sections
            .iter()
            .map(|section| self.heading_focus(section.key, cx))
            .collect();
        let icons: std::collections::HashMap<Uuid, Icon> = self
            .profiles
            .iter()
            .map(|profile| {
                (
                    profile.id,
                    Icon::Builtin(carbon_profiles::icons::displayed(profile)),
                )
            })
            .collect();
        let mut entries = Vec::new();
        if let Some(issue) = &self.folders_issue {
            entries.push(
                self.accessibility
                    .text(
                        div()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(p.warning)
                            .child(issue.clone()),
                        "folders-issue",
                        issue.clone(),
                        Role::Alert,
                    )
                    .into_any_element(),
            );
        }
        for (position, section) in grouped.sections.iter().enumerate() {
            entries.push(self.folder_heading(&grouped, section, &heads, position, p, cx));
            if !section.expanded {
                continue;
            }
            if let Some((label, role)) = section_empty_row(
                section,
                searching,
                self.library_mode,
                self.worlds_loading,
                library_empty,
                empty_label,
            ) {
                entries.push(
                    self.accessibility
                        .text(
                            div()
                                .px_2()
                                .py_1()
                                .text_xs()
                                .text_color(p.muted)
                                .child(label),
                            format!("folder-empty-{}", folder_key_id(section.key)),
                            label,
                            role,
                        )
                        .into_any_element(),
                );
                continue;
            }
            for index in &section.items {
                entries.push(self.library_row(&items[*index], &icons, p, cx));
            }
            for reference in &section.references {
                entries.push(self.recovery_row(section, reference, p, cx));
            }
        }
        if let Some((id, label)) = library_rail_status(
            self.library_mode,
            self.worlds_loading,
            searching,
            library_empty,
            empty_label,
        ) {
            entries.push(
                self.accessibility
                    .text(
                        div().px_2().py_2().text_color(p.muted).child(label),
                        id,
                        label,
                        Role::Status,
                    )
                    .into_any_element(),
            );
        }
        // Headings always paint, so the flat empty placeholder is not repeated.
        (entries, empty_label, false)
    }

    fn library_row(
        &self,
        item: &LibraryItem,
        icons: &std::collections::HashMap<Uuid, Icon>,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        match &item.member {
            FolderMember::World {
                instance,
                directory,
            } => {
                let selected = self
                    .selected_world
                    .as_ref()
                    .is_some_and(|id| id.instance == *instance && id.directory == *directory);
                let icon = icons.get(instance).copied().unwrap_or(Icon::Instance);
                let world_id = WorldId::new(*instance, directory.clone());
                let element_id = format!("world-{}", world_id.key());
                self.entry(
                    element_id,
                    item.name.clone(),
                    item.detail.clone(),
                    selected,
                    icon,
                    p,
                    cx,
                    move |this, _, cx| this.select_world(world_id.clone(), cx),
                )
            }
            FolderMember::Instance { id } => {
                let id = *id;
                let icon = icons.get(&id).copied().unwrap_or(Icon::Instance);
                self.entry(
                    format!("profile-{id}"),
                    item.name.clone(),
                    item.detail.clone(),
                    Some(id) == self.personal,
                    icon,
                    p,
                    cx,
                    move |this, _, cx| this.select_personal(id, cx),
                )
            }
        }
    }

    /// A disclosure heading. Enter or Space toggles, Left collapses, Right
    /// expands, Home/End move within the folder list, F2 renames, and
    /// Ctrl+Up/Ctrl+Down reorder. Focus never leaves the heading.
    fn folder_heading(
        &self,
        grouped: &GroupedLibrary,
        section: &Section,
        heads: &[FocusHandle],
        position: usize,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = section.key;
        let expanded = section.expanded;
        let label = grouped.heading(section);
        let count = section.items.len() + section.references.len();
        let available = self.folders.is_some() && self.folders_issue.is_none();
        let focus = heads[position].clone();
        let first = heads.first().cloned();
        let last = heads.last().cloned();
        let folder = key.folder_id();
        let order = self.scope_order(key);
        let caret = if expanded { "▾" } else { "▸" };
        let head = row()
            .id(SharedString::from(format!(
                "folder-head-{}",
                folder_key_id(key)
            )))
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .gap_2()
            .px_2()
            .cursor_pointer()
            .track_focus(&focus)
            .hover(|style| style.bg(p.layer))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus(|style| style.border_color(p.accent))
            .on_click(cx.listener({
                let focus = focus.clone();
                move |this, _, window, cx| {
                    this.expand_folder(key, !expanded, cx);
                    focus.focus(window);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "enter" | "space" => this.expand_folder(key, !expanded, cx),
                        "left" => this.expand_folder(key, false, cx),
                        "right" => this.expand_folder(key, true, cx),
                        "home" => {
                            if let Some(target) = &first {
                                target.focus(window);
                            }
                        }
                        "end" => {
                            if let Some(target) = &last {
                                target.focus(window);
                            }
                        }
                        "f2" => {
                            if let Some(id) = folder {
                                this.open_folder_dialog(FolderRequest::Rename(id), window, cx);
                            }
                        }
                        "up" | "down" if event.keystroke.modifiers.control => {
                            let Some(id) = folder else { return };
                            let Some((index, len)) = order else { return };
                            let delta = if event.keystroke.key == "up" { -1 } else { 1 };
                            if let Some(target) = reorder_target(index, len, delta) {
                                this.reorder_folder(id, target, cx);
                            }
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .child(div().w(px(10.)).text_color(p.muted).child(caret))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_semibold()
                    .child(section.label.clone()),
            )
            .child(div().text_xs().text_color(p.muted).child(count.to_string()));
        let weak = cx.weak_entity();
        let toggle = {
            let focus = focus.clone();
            move |expand: bool, window: &mut Window, cx: &mut gpui::App| {
                let _ = weak.update(cx, |this, cx| this.expand_folder(key, expand, cx));
                focus.focus(window);
            }
        };
        let heading = self.accessibility.disclosure(
            head,
            gpui::ElementId::Name(SharedString::from(format!(
                "folder-head-{}",
                folder_key_id(key)
            ))),
            label,
            expanded,
            focus,
            toggle,
        );
        row()
            .w_full()
            .gap_1()
            .pt_2()
            .child(heading)
            .when_some(folder, |heading, id| {
                let menu_id = SharedString::from(format!("folder-menu-{id}"));
                let menu_label = format!(
                    "{} folder menu, {}",
                    section.label,
                    scope_label(grouped.scope)
                );
                heading.child(self.control(
                    control_label(
                        compact_action(menu_id.clone(), p, Partition::Neutral, !available, cx),
                        "⋯",
                        p,
                        Partition::Neutral,
                        !available,
                    ),
                    menu_id,
                    &menu_label,
                    Role::Button,
                    !available,
                    None,
                    cx,
                    move |this, window, cx| {
                        this.open_folder_dialog(FolderRequest::Manage(Some(id)), window, cx)
                    },
                ))
            })
            .into_any_element()
    }

    /// A stored reference that could not be painted as an ordinary row. A
    /// missing reference can be removed from the folder; an unknown one waits
    /// for a complete refresh instead of guessing.
    fn recovery_row(
        &self,
        section: &Section,
        reference: &RecoveryRef,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let missing = reference.resolution == MemberResolution::Missing;
        let Some(folder) = section.key.folder_id() else {
            return div().into_any_element();
        };
        let note = if missing {
            "Missing"
        } else {
            "Unknown · Refresh to check"
        };
        let action_label = format!("Remove {} from folder", reference.label);
        let id = SharedString::from(format!(
            "folder-reference-{}-{}",
            folder_key_id(section.key),
            member_key_id(&reference.member)
        ));
        let member = reference.member.clone();
        let button = control_label(
            compact_action(id.clone(), p, Partition::Neutral, !missing, cx),
            "Remove from folder",
            p,
            Partition::Neutral,
            !missing,
        );
        let body = col()
            .w_full()
            .gap_1()
            .child(div().truncate().text_sm().child(reference.label.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(if missing { p.warning } else { p.muted })
                    .child(note),
            )
            .child(self.control(
                button,
                id.clone(),
                &action_label,
                Role::Button,
                !missing,
                None,
                cx,
                move |this, _, cx| this.prune_member(folder, member.clone(), cx),
            ));
        self.accessibility
            .group(
                div()
                    .w_full()
                    .px_2()
                    .py_1()
                    .border_l_2()
                    .border_color(if missing { p.warning } else { p.stroke })
                    .child(body),
                format!("folder-recovery-{id}"),
                format!("{}: {note}", reference.label),
                Role::Group,
            )
            .into_any_element()
    }

    /// The position of a folder within its own scope, for one-step reorder.
    fn scope_order(&self, key: FolderKey) -> Option<(usize, usize)> {
        let id = key.folder_id()?;
        let scope = self.folder_scope()?;
        let snapshot = self.folders.as_ref()?;
        let ids: Vec<Uuid> = snapshot
            .folders
            .iter()
            .filter(|folder| folder.scope == scope)
            .map(|folder| folder.id)
            .collect();
        let index = ids.iter().position(|candidate| *candidate == id)?;
        Some((index, ids.len()))
    }

    fn workspace(
        &self,
        p: Palette,
        narrow: bool,
        staged_detail: StagedDetail,
        detail_opacity: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut pane = col()
            .id("workspace")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .bg(p.surface)
            .track_focus(&self.detail_focus)
            .tab_stop(false);
        if narrow && self.show_detail {
            pane = pane.child(command_row(p).border_b_1().border_color(p.stroke).child(
                self.command(
                    p,
                    "back",
                    "‹  Back to library",
                    false,
                    false,
                    cx,
                    |this, window, cx| this.find(window, cx),
                ),
            ));
        }
        let issue = if self.review {
            self.fixture_issue.as_ref()
        } else {
            self.profile_issue.as_ref()
        };
        if let Some(issue) = issue {
            pane = pane.child(
                col()
                    .p_3()
                    .mx_3()
                    .mt_3()
                    .gap_2()
                    .bg(p.layer)
                    .child(self.accessibility.text(
                        div().text_color(p.warning).child(issue.clone()),
                        "load-error",
                        issue.clone(),
                        Role::Alert,
                    ))
                    .child(self.command(
                        p,
                        "reload-error",
                        "Reload library",
                        false,
                        if self.review {
                            self.fixture_busy()
                        } else {
                            self.busy()
                        },
                        cx,
                        |this, _, cx| this.reload(cx),
                    )),
            );
        }
        if !self.review
            && let Some(issue) = &self.library_mode_issue
        {
            pane = pane.child(
                col()
                    .p_3()
                    .mx_3()
                    .mt_3()
                    .gap_2()
                    .bg(p.layer)
                    .child(self.accessibility.text(
                        div().text_color(p.warning).child(issue.clone()),
                        "library-mode-error",
                        issue.clone(),
                        Role::Alert,
                    ))
                    .child(div().text_sm().text_color(p.muted).child(
                        match self.library_mode {
                            LibraryMode::Worlds => "Carbon is using Worlds for this run. Existing profiles and saves are unchanged; the mode preference could not be saved or restored. Choose a mode in Settings or restore the preference file.",
                            LibraryMode::Instances => "Carbon is using Instances for this run. Existing profiles and saves are unchanged; the mode preference could not be saved or restored. Choose a mode in Settings or restore the preference file.",
                        },
                    )),
            );
        }
        if !self.review
            && self.library_mode == LibraryMode::Worlds
            && let Some(issue) = &self.worlds_issue
        {
            pane = pane.child(
                col()
                    .p_3()
                    .mx_3()
                    .mt_3()
                    .gap_2()
                    .bg(p.layer)
                    .child(self.accessibility.text(
                        div().text_color(p.warning).child(issue.clone()),
                        "world-load-error",
                        issue.clone(),
                        Role::Alert,
                    ))
                    .child(self.command(
                        p,
                        "reload-worlds",
                        "Reload worlds",
                        false,
                        self.busy(),
                        cx,
                        |this, _, cx| this.load_worlds(cx),
                    )),
            );
        }
        if !self.review && self.library_mode == LibraryMode::Worlds {
            let scan_issues = self.worlds.as_ref().map_or(0, |worlds| worlds.issues.len());
            if scan_issues > 0 {
                let message = format!(
                    "{scan_issues} backing instance save scan{} could not be completed. Carbon keeps the readable worlds and does not guess, prune or delete the rest.",
                    if scan_issues == 1 { "" } else { "s" }
                );
                pane = pane.child(
                    div()
                        .p_3()
                        .mx_3()
                        .mt_3()
                        .bg(p.layer)
                        .text_sm()
                        .text_color(p.warning)
                        .child(message),
                );
            }
        }
        let pane = if self.review {
            let detail = self.accessibility.group(
                self.fixture_detail(p, detail_opacity, cx),
                format!("fixture-{:?}", self.fixture),
                self.selected_fixture()
                    .map_or("Review fixture", |item| item.name),
                Role::Group,
            );
            pane.child(detail).into_any_element()
        } else if self.library_mode == LibraryMode::Worlds {
            if let Some(world) = self.selected_world().cloned() {
                let profile = self
                    .profiles
                    .iter()
                    .find(|profile| profile.id == world.id.instance);
                let detail = profile.map_or_else(
                    || self.world_empty(p, cx),
                    |profile| {
                        col()
                            .child(self.world_summary(&world, p, cx))
                            .child(self.personal_detail(
                                profile,
                                p,
                                narrow,
                                staged_detail,
                                detail_opacity,
                                true,
                                cx,
                            ))
                            .into_any_element()
                    },
                );
                let detail = self.accessibility.group(
                    detail,
                    format!("world-{}", world.id.key()),
                    &world.display_name,
                    Role::Group,
                );
                pane.child(detail).into_any_element()
            } else {
                pane.child(self.world_empty(p, cx)).into_any_element()
            }
        } else if let Some(profile) = self.selected_profile() {
            let detail = self.accessibility.group(
                self.personal_detail(profile, p, narrow, staged_detail, detail_opacity, false, cx),
                format!("profile-{}", profile.id),
                &profile.name,
                Role::Group,
            );
            pane.child(detail).into_any_element()
        } else {
            pane.child(
                col()
                    .p_6()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .child("Set up your first instance"),
                    )
                    .child(
                        div().text_color(p.muted).child(
                            "Create a vanilla profile, then review its Java and game files.",
                        ),
                    )
                    .child(self.command(
                        p,
                        "empty-new",
                        "New vanilla instance",
                        true,
                        self.profile_issue.is_some(),
                        cx,
                        |this, window, cx| this.editor(popup::Mode::Create, window, cx),
                    )),
            )
            .into_any_element()
        };
        self.accessibility
            .focus_group(
                pane,
                "detail",
                if self.review {
                    "Review workspace"
                } else {
                    "Instance workspace"
                },
                Role::Main,
                &self.detail_focus,
            )
            .into_any_element()
    }

    fn world_summary(&self, world: &LibraryWorld, p: Palette, cx: &Context<Self>) -> AnyElement {
        let source = match world.backing {
            carbon_profiles::WorldBacking::Local => "Local",
            carbon_profiles::WorldBacking::Imported => "Imported",
            carbon_profiles::WorldBacking::ServerBound => "Server-bound",
            carbon_profiles::WorldBacking::Managed => "Managed",
        };
        let metadata = format!(
            "{} · {} · Minecraft {}{}",
            world.instance_name,
            source,
            world.version,
            world
                .loader
                .as_ref()
                .map_or_else(String::new, |loader| format!(" · {loader}"))
        );
        let mut status = if world.selected {
            "This world is the backing instance's saved launch target. ".to_owned()
        } else {
            String::new()
        };
        if let Some(issue) = &world.issue {
            status.push_str(&format!("Save scan needs attention. {issue} "));
        }
        status.push_str(
            "Direct world launch is unavailable until protected launch and confirmed entry are qualified.",
        );
        col()
            .px_5()
            .py_4()
            .gap_2()
            .bg(p.layer)
            .border_b_1()
            .border_color(p.stroke)
            .child(
                self.accessibility.text(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(p.muted)
                        .child("Selected world"),
                    "world-summary-eyebrow",
                    "Selected world",
                    Role::Label,
                ),
            )
            .child(
                self.accessibility.text(
                    div()
                        .text_size(px(22.))
                        .line_height(px(26.))
                        .font_semibold()
                        .truncate()
                        .child(world.display_name.clone()),
                    "world-summary-title",
                    world.display_name.clone(),
                    Role::Label,
                ),
            )
            .child(div().text_sm().text_color(p.muted).child(metadata))
            .child(detail_row("Save directory", world.id.directory.clone(), p))
            .child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(if world.issue.is_some() {
                            p.warning
                        } else {
                            p.muted
                        })
                        .child(status.clone()),
                    "world-launch-status",
                    status,
                    Role::Status,
                ),
            )
            .child(self.ranked_actions(
                p,
                LayoutStage::Wide,
                150.,
                vec![
                    DetailAction::secondary("world-open-instance", "Open in Instances mode")
                        .disabled_if(self.busy(), "Wait for the current task to finish."),
                ],
                "world-actions-more",
                cx,
            ))
            .into_any_element()
    }

    fn world_empty(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let recommended = self
            .worlds
            .as_ref()
            .and_then(WorldLibrary::recommended)
            .cloned();
        let has_worlds = self
            .worlds
            .as_ref()
            .is_some_and(|worlds| !worlds.worlds.is_empty());
        let issue_count = self.worlds.as_ref().map_or(0, |worlds| worlds.issues.len());
        let title = if self.worlds_loading {
            "Reading local worlds"
        } else if has_worlds {
            "Choose a world"
        } else {
            "No local worlds yet"
        };
        let description = if self.worlds_loading {
            "Carbon is scanning existing instance save folders without opening or changing them."
        } else if has_worlds {
            "Worlds are projected from existing instance save folders. Choosing one opens its backing instance without moving or copying saves."
        } else {
            "Worlds mode lists saves that already exist in a backing instance. Creating or copying a world is not available in this build, so create an instance first and populate a save through a qualified workflow."
        };
        col()
            .p_6()
            .gap_3()
            .child(div().text_xl().font_semibold().child(title))
            .child(div().text_color(p.muted).child(description))
            .when(issue_count > 0, |body| {
                let verb = if issue_count == 1 { "needs" } else { "need" };
                body.child(div().text_sm().text_color(p.warning).child(format!(
                    "{issue_count} instance save scan{} {verb} attention. The affected worlds remain listed with their issue.",
                    if issue_count == 1 { "" } else { "s" }
                )))
            })
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .when_some(recommended, |row, world| {
                        let id = world.id.clone();
                        row.child(self.command(
                            p,
                            "world-open-recommended",
                            "Open recommended world",
                            true,
                            self.busy(),
                            cx,
                            move |this, _, cx| this.select_world(id.clone(), cx),
                        ))
                    })
                    .child(self.command(
                        p,
                        "world-empty-new-instance",
                        "Create backing instance",
                        false,
                        self.busy() || self.profile_issue.is_some(),
                        cx,
                        |this, window, cx| this.editor(popup::Mode::Create, window, cx),
                    ))
                    .child(self.command(
                        p,
                        "world-empty-switch-instances",
                        "Switch to Instances mode",
                        false,
                        self.busy(),
                        cx,
                        |this, _, cx| this.apply_library_mode(LibraryMode::Instances, cx),
                    )),
            )
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "A world detail embeds the backing instance without its launch chrome."
    )]
    fn personal_detail(
        &self,
        profile: &Profile,
        p: Palette,
        narrow: bool,
        staged_detail: StagedDetail,
        detail_opacity: f32,
        world_backing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let setup = self.setup.get(&profile.id);
        let inspection = setup.and_then(|state| state.inspection.as_ref());
        let plan = setup.and_then(|state| state.plan.as_ref());
        let receipt = setup
            .and_then(|state| state.receipt.as_ref())
            .filter(|receipt| {
                inspection.is_some_and(|i| {
                    data::client_verified(i) && i.metadata.metadata_sha1 == receipt.metadata_sha1
                })
            });
        let storage = setup.and_then(|state| state.storage.as_ref());
        let just_prepared_jdk = inspection.and_then(|report| {
            self.task
                .as_ref()
                .filter(|task| task.profile == Some(profile.id))?
                .activity
                .prepared_jdk_release(&report.metadata.metadata_sha1)
        });
        let jdk_ready = just_prepared_jdk.is_some()
            || inspection.is_some_and(|i| i.managed_java.java_home().is_some());
        let jdk = just_prepared_jdk
            .map(|release| format!("Prepared in app storage · {release}"))
            .or_else(|| {
                inspection.map(|report| match &report.managed_java {
                    RuntimeStatus::Ready { release, .. } => {
                        format!("Prepared in app storage · {release}")
                    }
                    RuntimeStatus::Available { .. } => "Download required".to_owned(),
                    RuntimeStatus::RepairNeeded { .. } => "Repair required".to_owned(),
                    RuntimeStatus::Unsupported { .. } => "Unavailable on this platform".to_owned(),
                })
            })
            .unwrap_or_else(|| "Checked during review".to_owned());
        let settled = setup.is_some_and(Setup::game_files_prepared);
        let cache_only =
            !settled && inspection.is_some_and(|i| i.game_files_cached && data::client_verified(i));
        let client_needs_repair = inspection.is_some_and(|i| {
            i.client_file.status == carbon_vanilla::ClientState::RepairNeeded
                || (i.game_files_cached && !data::client_verified(i))
        });
        let inspected = inspection.is_some();
        let install_activity = self
            .task
            .as_ref()
            .filter(|task| task.profile == Some(profile.id));
        let setup_error = setup.and_then(|state| state.error.as_deref());
        let pack_blocked = pack_has_requirements(profile);
        let pack_summary = profile.imported_pack.as_ref().map(|pack| {
            let pending = match pack.pending_files {
                0 => "Local overrides imported".to_owned(),
                1 => "1 remote file pending".to_owned(),
                count => format!("{count} remote files pending"),
            };
            match &pack.loader {
                Some(loader) => format!("{} · Loader {loader} required · {pending}", pack.name),
                None => format!("{} · {pending}", pack.name),
            }
        });
        let can_change = !self.busy() && self.profile_issue.is_none();
        let (task_title, task_description, task_action) = if pack_blocked {
            (
                "Modpack requirements",
                pack_summary.unwrap_or_default(),
                None,
            )
        } else if let Some(task) = install_activity {
            let cancelling = task.activity.cancel.load(Ordering::Acquire);
            (
                task.label,
                if cancelling {
                    "Cancellation requested…".to_owned()
                } else {
                    task.meter.read(cx).target.label().to_owned()
                },
                task.can_cancel
                    .then(|| {
                        self.command(
                            p,
                            "cancel-install",
                            "Cancel",
                            false,
                            cancelling,
                            cx,
                            |this, _, _| this.cancel_task(),
                        )
                    })
                    .or_else(|| {
                        task.protects_session.then(|| {
                            self.command(
                                p,
                                "stop-sample",
                                "Stop sample",
                                false,
                                false,
                                cx,
                                |this, _, cx| {
                                    this.stop_sample(cx);
                                },
                            )
                        })
                    }),
            )
        } else if let Some(plan) = plan {
            let jdk_plan = inspection
                .map(|report| match report.managed_java {
                    RuntimeStatus::Available { download_bytes, .. }
                    | RuntimeStatus::RepairNeeded { download_bytes, .. } => {
                        format!(" · Temurin JDK up to {}", size_label(download_bytes))
                    }
                    RuntimeStatus::Ready { .. } => " · Managed JDK ready".to_owned(),
                    RuntimeStatus::Unsupported { .. } => " · Managed JDK unavailable".to_owned(),
                })
                .unwrap_or_default();
            (
                "Review installation",
                format!(
                    "Mojang · {} files · up to {}{}",
                    plan.unique_files,
                    size_label(plan.total_bytes),
                    jdk_plan
                ),
                Some(self.command(
                    p,
                    "install-confirm",
                    if setup_error.is_some() {
                        "Retry installation"
                    } else {
                        "Install instance"
                    },
                    true,
                    !can_change,
                    cx,
                    |this, _, cx| this.prepare_files(false, cx),
                )),
            )
        } else if settled {
            (
                "Game files ready",
                if jdk_ready {
                    self.account.read(cx).play_hint().to_owned()
                } else {
                    format!(
                        "A managed JDK is still required. {}",
                        self.account.read(cx).play_hint()
                    )
                },
                Some(self.command(
                    p,
                    "verify",
                    "Verify game files",
                    false,
                    !can_change,
                    cx,
                    |this, _, cx| this.prepare_files(true, cx),
                )),
            )
        } else if cache_only {
            (
                "Game files are cached",
                "Prepare this instance’s private game folder offline.".to_owned(),
                Some(self.command(
                    p,
                    "prepare-from-cache",
                    "Prepare from cache",
                    true,
                    !can_change,
                    cx,
                    |this, _, cx| this.prepare_files(true, cx),
                )),
            )
        } else {
            (
                if setup_error.is_some() || client_needs_repair {
                    "Installation needs attention"
                } else {
                    "Prepare this instance"
                },
                if client_needs_repair {
                    "The Minecraft client file needs repair. Review the download to replace it."
                } else {
                    "Check the required Java version and review the Mojang download before installing."
                }.to_owned(),
                Some(self.command(
                    p,
                    "review-install",
                    if setup_error.is_some() || client_needs_repair {
                        "Review repair"
                    } else {
                        "Review install"
                    },
                    true,
                    !can_change,
                    cx,
                    |this, _, cx| this.review_install(cx),
                )),
            )
        };
        let visit = self.world_previews.latest(profile.id);
        let has_map = visit.is_some_and(|visit| {
            matches!(
                visit.map,
                carbon_profiles::world_preview::WorldMap::Drawable { .. }
            )
        });
        let show_world = self.tab == Tab::Overview && !world_backing;
        let stack_task = staged_detail.stack_task();
        let context_below = staged_detail.context_below();
        let main = {
            let task = row()
                .id("profile-task")
                .anchor_scroll(Some(self.task_anchor.clone()))
                .track_focus(&self.task_focus)
                .items_start()
                .min_w_0()
                .gap_4()
                .border_1()
                .border_color(p.stroke)
                .bg(p.layer)
                .focus(|style| style.border_color(p.accent))
                .px_4()
                .py_4()
                .when(stack_task, |layout| layout.flex_col())
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .gap_1()
                        .child(self.accessibility.text(
                            div().text_size(px(17.)).font_semibold().child(task_title),
                            "task-heading",
                            task_title,
                            Role::Heading,
                        ))
                        .child(
                            self.accessibility.text(
                                div()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(task_description.clone()),
                                "task-description",
                                task_description,
                                if install_activity.is_some() {
                                    Role::Status
                                } else {
                                    Role::Label
                                },
                            ),
                        )
                        .when_some(
                            install_activity.and_then(|task| task.sample_run.status()),
                            |body, status| {
                                body.child(self.accessibility.text(
                                    div().text_sm().text_color(p.muted).child(status.clone()),
                                    "sample-run-status",
                                    status,
                                    Role::Status,
                                ))
                            },
                        )
                        .when_some(
                            install_activity
                                .filter(|task| !task.activity.cancel.load(Ordering::Acquire)),
                            |body, task| body.child(self.accessibility.progress(&task.meter, cx)),
                        )
                        .when_some(
                            setup_error.filter(|_| install_activity.is_none()),
                            |task, error| {
                                task.child(
                                    self.accessibility.text(
                                        div()
                                            .pt_1()
                                            .text_sm()
                                            .font_semibold()
                                            .child(error.to_owned()),
                                        "setup-error",
                                        error,
                                        Role::Alert,
                                    ),
                                )
                            },
                        )
                        .when(settled && profile.imported_pack.is_none(), |task| {
                            task.child(row().child(self.command(
                                p,
                                "review-launch-inputs",
                                "Review installed launch inputs",
                                false,
                                !can_change,
                                cx,
                                |this, window, cx| {
                                    this.task_focus.focus(window);
                                    this.review_launch_inputs(cx);
                                },
                            )))
                        })
                        .when(
                            !settled
                                && install_activity.is_none()
                                && profile.imported_pack.is_none(),
                            |task| {
                                let hint =
                                    "Prepare this instance to review its installed launch inputs.";
                                task.child(self.accessibility.text(
                                    div().text_sm().text_color(p.muted).child(hint),
                                    "launch-input-review-hint",
                                    hint,
                                    Role::Label,
                                ))
                            },
                        )
                        .when_some(
                            setup.and_then(|setup| setup.launch_input_review.as_deref()),
                            |task, message| {
                                task.child(
                                    self.accessibility.text(
                                        div()
                                            .text_sm()
                                            .text_color(p.muted)
                                            .child(message.to_owned()),
                                        "launch-input-review-result",
                                        message,
                                        Role::Status,
                                    ),
                                )
                            },
                        ),
                )
                .when_some(task_action, |task, action| task.child(action));
            col()
                .px_5()
                .py_4()
                .gap_4()
                .when(show_world && has_map, |panel| {
                    panel.child(self.world_preview(profile, p))
                })
                .child(self.accessibility.focus_group(
                    task,
                    "instance-task",
                    "Current instance task",
                    Role::Group,
                    &self.task_focus,
                ))
                .when(show_world && !has_map, |panel| {
                    panel.child(self.world_preview(profile, p))
                })
                .when_some(profile.imported_pack.as_ref(), |panel, pack| {
                    panel.child(
                        col()
                            .child(self.readable_detail_row(
                                "overview-pack",
                                "Pack",
                                pack.name.clone(),
                                p,
                            ))
                            .child(
                                self.readable_detail_row(
                                    "overview-loader",
                                    "Loader",
                                    pack.loader
                                        .as_ref()
                                        .map(ToString::to_string)
                                        .unwrap_or_else(|| "Vanilla".into()),
                                    p,
                                ),
                            )
                            .child(self.readable_detail_row(
                                "overview-pending",
                                "Files pending",
                                pack.pending_files.to_string(),
                                p,
                            )),
                    )
                })
                .when(!pack_blocked, |panel| {
                    panel.child(
                        col()
                            .child(
                                self.accessibility.text(
                                    div()
                                        .pb_2()
                                        .text_sm()
                                        .font_semibold()
                                        .child("Installation details"),
                                    "installation-details-heading",
                                    "Installation details",
                                    Role::Heading,
                                ),
                            )
                            .child(self.readable_detail_row(
                                "overview-minecraft",
                                "Minecraft",
                                if inspected {
                                    format!("{} · Metadata verified", profile.version.id())
                                } else {
                                    profile.version.id().into()
                                },
                                p,
                            ))
                            .child(self.readable_detail_row(
                                "overview-managed-jdk",
                                "Managed JDK",
                                jdk,
                                p,
                            ))
                            .child(
                                self.readable_detail_row(
                                    "overview-game-files",
                                    "Game files",
                                    receipt
                                        .map(|receipt| format!("{} verified", receipt.unique_files))
                                        .unwrap_or_else(|| {
                                            if settled {
                                                "Private game folder ready".to_owned()
                                            } else if cache_only {
                                                "Cached · Instance folder pending".to_owned()
                                            } else {
                                                "Awaiting installation".to_owned()
                                            }
                                        }),
                                    p,
                                ),
                            ),
                    )
                })
                .when(!pack_blocked, |panel| {
                    panel.child(
                        col()
                            .child(row().child(self.command(
                                p,
                                "toggle-diagnostics",
                                if self.diagnostics_open {
                                    "Hide setup diagnostics"
                                } else {
                                    "Setup diagnostics"
                                },
                                false,
                                self.popup.is_some(),
                                cx,
                                |this, _, _| this.diagnostics_open = !this.diagnostics_open,
                            )))
                            .when(self.diagnostics_open, |panel| {
                                panel.child(
                                    self.setup_diagnostics(p, inspection, receipt, storage, cx),
                                )
                            }),
                    )
                })
        };
        let body: AnyElement = match self.tab {
            Tab::Overview => {
                let side = self.target_stack(profile, p, context_below, cx);
                if context_below {
                    col().min_w_0().child(main).child(side).into_any_element()
                } else {
                    div()
                        .flex()
                        .items_start()
                        .min_w_0()
                        .child(main.flex_1().min_w_0())
                        .child(side)
                        .into_any_element()
                }
            }
            Tab::Storage => main.into_any_element(),
            Tab::Content => self.content_detail(p, cx).into_any_element(),
            Tab::Settings => {
                let busy_reason = "Wait for the current task to finish.";
                let mut settings_actions = vec![
                    DetailAction::primary("edit-profile", "Edit instance")
                        .disabled_if(self.busy(), busy_reason),
                    DetailAction::secondary("change-icon", "Change icon").disabled_if(
                        self.busy() || self.popup.is_some(),
                        if self.popup.is_some() {
                            "Close the open dialog first."
                        } else {
                            busy_reason
                        },
                    ),
                ];
                if profile.imported_pack.is_none() {
                    settings_actions.push(
                        DetailAction::secondary("clone-profile", "Clone instance")
                            .disabled_if(self.busy(), busy_reason),
                    );
                }
                let mut file_actions = vec![
                    DetailAction::secondary("open-game-folder", "Open game folder")
                        .disabled_if(self.busy(), busy_reason),
                ];
                if profile.imported_pack.is_some() {
                    file_actions.push(
                        DetailAction::secondary("reimport-pack", "Import pack")
                            .disabled_if(self.busy(), busy_reason),
                    );
                }
                col()
                    .child(self.accessibility.text(
                        div()
                            .px_5()
                            .py_4()
                            .text_lg()
                            .font_semibold()
                            .child("Instance settings"),
                        "instance-settings-heading",
                        "Instance settings",
                        Role::Heading,
                    ))
                    .child(
                        col().px_5()
                            .child(self.readable_detail_row(
                                "instance-settings-version",
                                "Minecraft version",
                                profile.version.id().into(),
                                p,
                            ))
                            .child(self.readable_detail_row(
                                "instance-settings-memory",
                                "Maximum memory",
                                format!("{} MiB", profile.memory_mib),
                                p,
                            ))
                            .child(self.readable_detail_row(
                                "instance-settings-dimensions",
                                "Starting window",
                                format!("{} × {}", profile.window_width, profile.window_height),
                                p,
                            )),
                    )
                    .child(command_row(p).child(self.ranked_actions(
                        p,
                        staged_detail.stage,
                        staged_detail.main_width,
                        settings_actions,
                        "instance-settings-more",
                        cx,
                    )))
                    .child(self.accessibility.text(
                        div().px_5().py_3().font_semibold().child("Files"),
                        "instance-files-heading",
                        "Files",
                        Role::Heading,
                    ))
                    .when(profile.imported_pack.is_some(), |settings| {
                        const NOTE: &str = "The pack defines the Minecraft version. Import it again to create an independent copy.";
                        settings.child(self.accessibility.text(
                            div()
                                .px_5()
                                .py_3()
                                .text_sm()
                                .text_color(p.muted)
                                .child(NOTE),
                            "instance-settings-pack-note",
                            NOTE,
                            Role::Label,
                        ))
                    })
                    .child(command_row(p).child(self.ranked_actions(
                        p,
                        staged_detail.stage,
                        staged_detail.main_width,
                        file_actions,
                        "instance-files-more",
                        cx,
                    )))
                    .into_any_element()
            }
        };
        let play_status = if profile.server_address.is_some() {
            "Join unavailable"
        } else if pack_blocked {
            "Pack requirements"
        } else if settled && !jdk_ready {
            "Java required"
        } else if settled && self.account.read(cx).unavailable() {
            "Sign-in unavailable"
        } else if settled && self.account.read(cx).signed_in() {
            if self.account.read(cx).is_simulated() {
                "Test account · launch unavailable"
            } else {
                "Launch unavailable"
            }
        } else if settled && self.account.read(cx).active_account().is_some() {
            "Account check required"
        } else if settled {
            "Account required"
        } else {
            "Setup required"
        };
        let primary_label = Self::primary_label(profile);
        let play = theme::launch_action(primary_label, p, self.popup.is_some(), cx);
        let play = self
            .control(
                play,
                "play",
                primary_label,
                Role::Button,
                self.popup.is_some(),
                None,
                cx,
                Self::activate_primary,
            )
            .with_focus_outline(p.ink());
        let targets = launch_targets_actions(
            profile.server_address.is_some(),
            self.popup.is_some() || self.picker_open,
            self.profile_issue.as_deref(),
        );
        col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_5()
                    .py_4()
                    .bg(p.layer)
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap_3()
                            .child(mark(
                                p,
                                Icon::Builtin(carbon_profiles::icons::displayed(profile)),
                                !narrow,
                            ))
                            .child(
                                col()
                                    .min_w_0()
                                    .flex_1()
                                    .when(world_backing, |identity| {
                                        identity.child(
                                            self.accessibility.text(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(p.muted)
                                                    .child("Backing instance"),
                                                "world-backing-eyebrow",
                                                "Backing instance",
                                                Role::Label,
                                            ),
                                        )
                                    })
                                    .child(
                                        self.accessibility.text(
                                            div()
                                                .text_size(px(if narrow { 22. } else { 25. }))
                                                .line_height(px(if narrow { 26. } else { 29. }))
                                                .font_semibold()
                                                .truncate()
                                                .child(profile.name.clone()),
                                            "profile-title",
                                            profile.name.clone(),
                                            Role::Heading,
                                        ),
                                    )
                                    .child(div().text_sm().text_color(p.muted).child(
                                        match &profile.imported_pack {
                                            Some(pack) => match &pack.loader {
                                                Some(loader) => format!(
                                                    "Minecraft {} · {loader}",
                                                    profile.version.id()
                                                ),
                                                None => format!(
                                                    "Minecraft {} · Modpack",
                                                    profile.version.id()
                                                ),
                                            },
                                            None => format!(
                                                "Minecraft {} · Vanilla",
                                                profile.version.id()
                                            ),
                                        },
                                    )),
                            ),
                    )
                    .child(
                        col()
                            .items_end()
                            .gap_1()
                            .flex_none()
                            .child(
                                row()
                                    .items_center()
                                    .gap_2()
                                    .when(!world_backing, |inline| inline.child(play))
                                    .when(!targets.is_empty(), |inline| {
                                        inline.child(self.ranked_actions(
                                            p,
                                            staged_detail.stage,
                                            staged_detail.main_width,
                                            targets,
                                            "instance-header-more",
                                            cx,
                                        ))
                                    }),
                            )
                            .child(if world_backing {
                                self.accessibility.text(
                                    div()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .child(WORLD_BACKING_ACTIONS),
                                    "world-backing-actions",
                                    WORLD_BACKING_ACTIONS,
                                    Role::Label,
                                )
                            } else {
                                self.accessibility.text(
                                    div().text_xs().text_color(p.muted).child(play_status),
                                    "play-status",
                                    play_status,
                                    Role::Label,
                                )
                            }),
                    ),
            )
            .child(self.workspace_tabs(&[Tab::Overview, Tab::Content, Tab::Settings], p, cx))
            .when(
                self.tab == Tab::Overview && profile.server_address.is_some(),
                |detail| detail.child(self.server_details(profile, p, cx)),
            )
            .child(content_fade(body, detail_opacity))
            .when(self.tab == Tab::Settings, |detail| {
                detail.child(self.server_details(profile, p, cx))
            })
            .into_any_element()
    }

    fn server_details(
        &self,
        profile: &carbon_profiles::Profile,
        p: Palette,
        cx: &Context<Self>,
    ) -> super::accessibility::Semantic {
        let enabled = !self.busy() && self.popup.is_none() && self.profile_issue.is_none();
        let address = profile.server_address.as_ref();
        let guidance = profile.server_join_readiness().message();
        let mut panel = col()
            .id("server-details")
            .track_focus(&self.server_focus)
            .px_5()
            .py_4()
            .gap_2()
            .border_t_1()
            .border_color(p.stroke)
            .focus(|panel| panel.border_color(p.accent))
            .child(self.accessibility.text(
                div().font_semibold().child("Multiplayer"),
                "server-heading",
                "Multiplayer",
                Role::Heading,
            ));
        if let Some(address) = address {
            let address = format!("Server address: {address}");
            let pack = profile.imported_pack.as_ref().map_or_else(
                || format!("Local pack: Vanilla {}", profile.version.id()),
                |pack| {
                    format!(
                        "Local pack: {} · Minecraft {}{} · {} pending file{}",
                        pack.name,
                        profile.version.id(),
                        pack.loader
                            .as_ref()
                            .map_or_else(String::new, |loader| format!(" · {loader}")),
                        pack.pending_files,
                        if pack.pending_files == 1 { "" } else { "s" },
                    )
                },
            );
            panel = panel
                .child(self.accessibility.text(
                    div().min_w_0().overflow_hidden().child(address.clone()),
                    "server-address",
                    address,
                    Role::Label,
                ))
                .child(self.accessibility.text(
                    div().text_sm().text_color(p.muted).child(pack.clone()),
                    "server-pack",
                    pack,
                    Role::Label,
                ));
        }
        panel = panel
            .child(self.accessibility.text(
                div().text_sm().text_color(p.muted).child(guidance),
                "server-readiness",
                guidance,
                Role::Label,
            ))
            .when(address.is_some(), |panel| {
                const MANUAL: &str = "Copy the address and paste it in Multiplayer in a compatible Minecraft installation.";
                panel.child(self.accessibility.text(
                    div().text_sm().text_color(p.muted).child(MANUAL),
                    "server-manual",
                    MANUAL,
                    Role::Label,
                ))
            })
            .child(
                row().flex_wrap().gap_2()
                    .when(address.is_some(), |row| row.child(self.command(
                        p, "copy-server", "Copy server address", false, self.popup.is_some(), cx,
                        |this, _, cx| this.copy_server(cx),
                    )))
                    .child(self.command(
                        p,
                        "edit-server-address",
                        if address.is_some() { "Edit server address" } else { "Set server address" },
                        false,
                        !enabled,
                        cx,
                        |this, window, cx| this.server_editor(window, cx),
                    )),
            );
        self.accessibility.focus_group(
            panel,
            "join-requirements",
            "Multiplayer and join requirements",
            Role::Group,
            &self.server_focus,
        )
    }

    /// Read-only overview panels beside the instance detail. The snapshot is
    /// cached in `targets`; rendering never walks the filesystem.
    fn side_panel(&self, p: Palette, title: &'static str, count: Option<usize>) -> gpui::Div {
        col()
            .w_full()
            .min_w_0()
            .bg(p.surface)
            .border_1()
            .border_color(p.stroke)
            .child(
                self.accessibility.text(
                    row()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(p.layer)
                        .border_b_1()
                        .border_color(p.stroke)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .child(title),
                        )
                        .when_some(count, |header, count| {
                            header
                                .child(div().text_xs().text_color(p.muted).child(count.to_string()))
                        }),
                    format!("heading-{title}"),
                    count.map_or_else(|| title.to_owned(), |n| format!("{title}, {n}")),
                    Role::Heading,
                ),
            )
    }

    fn world_preview(&self, profile: &Profile, p: Palette) -> AnyElement {
        use carbon_profiles::world_preview::{Coverage, WorldMap};
        use gpui::StyledImage;

        let visit = self.world_previews.latest(profile.id);
        let title = visit
            .map_or("World map", |visit| visit.display_name.as_str())
            .to_owned();
        let message = match visit.map(|visit| &visit.map) {
            None => "No verified world visit recorded for this instance.",
            Some(WorldMap::NoCapture) => "No map capture is available for this destination.",
            Some(WorldMap::Preparing) => "Preparing map…",
            Some(WorldMap::Unsupported) => "This map format is unsupported.",
            Some(WorldMap::Unreadable) => "The map data could not be read.",
            Some(WorldMap::Drawable {
                coverage: Coverage::Partial,
                ..
            }) => "Partial map coverage",
            Some(WorldMap::Drawable {
                coverage: Coverage::Complete,
                ..
            }) => "",
        };
        let mut panel = col()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(self.accessibility.text(
                div().font_semibold().child(title.clone()),
                "world-map-title",
                title,
                Role::Heading,
            ));
        if let Some(visit) = visit {
            let dimension = visit.key.dimension.clone();
            panel = panel.child(self.accessibility.text(
                div().text_xs().text_color(p.muted).child(dimension.clone()),
                "world-map-dimension",
                dimension,
                Role::Label,
            ));
            if let WorldMap::Drawable { image, .. } = &visit.map {
                let image = gpui::img(image.clone())
                    .w_full()
                    .h(px(152.))
                    .object_fit(gpui::ObjectFit::Contain);
                panel = panel.child(self.accessibility.text(
                    image,
                    "world-map-image",
                    format!("Map of {}, {}", visit.display_name, visit.key.dimension),
                    Role::Image,
                ));
            }
        }
        if !message.is_empty() {
            panel = panel.child(self.accessibility.text(
                div().text_sm().text_color(p.muted).child(message),
                "world-map-status",
                message,
                Role::Status,
            ));
        }
        self.accessibility
            .group(panel, "world-map", "World map", Role::Group)
            .into_any_element()
    }

    fn target_stack(
        &self,
        profile: &Profile,
        p: Palette,
        below: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        if profile.server_address.is_some() {
            // A dedicated server instance already shows its address above the tabs.
            return div().into_any_element();
        }
        let mut stack = col().flex_none().gap_3().px_3().py_4();
        stack = if below {
            stack.w_full()
        } else {
            stack.w(px(CONTEXT_WIDTH))
        };
        let panel = match self.targets.get(&profile.id) {
            Some(TargetsState::Ready(snapshot)) => {
                // The native target chooser exposes the complete lists. Keep the
                // overview inexpensive during resizes even for a full saves directory.
                const PREVIEW_ROWS: usize = 3;
                let panel = |title,
                             total,
                             empty,
                             issue: Option<&String>,
                             rows: Vec<(String, String, String)>| {
                    let mut panel = self.side_panel(p, title, issue.is_none().then_some(total));
                    if let Some(issue) = issue {
                        panel = panel.child(
                            self.accessibility.text(
                                div()
                                    .px_3()
                                    .py_2()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(issue.clone()),
                                format!("issue-{title}"),
                                issue.clone(),
                                Role::Label,
                            ),
                        );
                    } else if total == 0 {
                        panel = panel.child(
                            self.accessibility.text(
                                div()
                                    .px_3()
                                    .py_2()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(empty),
                                format!("empty-{title}"),
                                empty,
                                Role::Label,
                            ),
                        );
                    }
                    for (id, name, secondary) in rows {
                        let spoken = if secondary.is_empty() {
                            name.clone()
                        } else {
                            format!("{name} · {secondary}")
                        };
                        panel = panel.child(
                            self.accessibility.text(
                                col()
                                    .w_full()
                                    .min_w_0()
                                    .px_3()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(p.stroke)
                                    .child(div().w_full().overflow_hidden().text_sm().child(name))
                                    .when(!secondary.is_empty(), |row| {
                                        row.child(
                                            div()
                                                .w_full()
                                                .overflow_hidden()
                                                .text_xs()
                                                .text_color(p.muted)
                                                .child(secondary),
                                        )
                                    }),
                                id,
                                spoken,
                                Role::Label,
                            ),
                        );
                    }
                    if total > PREVIEW_ROWS {
                        let text = format!("{} more in Targets…", total - PREVIEW_ROWS);
                        panel = panel.child(
                            self.accessibility.text(
                                div()
                                    .px_3()
                                    .py_2()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(text.clone()),
                                format!("more-{title}"),
                                text,
                                Role::Label,
                            ),
                        );
                    }
                    self.accessibility
                        .group(panel, format!("group-{title}"), title, Role::Group)
                };
                let worlds = panel(
                    "Local worlds",
                    snapshot.worlds.len(),
                    "No local worlds yet.",
                    snapshot.world_issue.as_ref(),
                    snapshot
                        .worlds
                        .iter()
                        .take(PREVIEW_ROWS)
                        .map(|world| {
                            let folder = match &world.key {
                                carbon_profiles::TargetKey::World(folder) => folder.as_str(),
                                _ => "",
                            };
                            (
                                format!("world-{folder}"),
                                world.name.clone(),
                                if folder == world.name {
                                    String::new()
                                } else {
                                    folder.to_owned()
                                },
                            )
                        })
                        .collect(),
                );
                let destinations = panel(
                    "Saved servers",
                    snapshot.destinations.len(),
                    "No saved servers yet.",
                    None,
                    snapshot
                        .destinations
                        .iter()
                        .take(PREVIEW_ROWS)
                        .map(|server| {
                            (
                                format!("server-{}", server.id),
                                server.name.clone(),
                                server.address.as_str().to_owned(),
                            )
                        })
                        .collect(),
                );
                col().gap_3().child(worlds).child(destinations)
            }
            Some(TargetsState::Error(error)) => self
                .side_panel(p, "Local saves and destinations", None)
                .child(
                    self.accessibility.text(
                        div()
                            .px_3()
                            .py_3()
                            .text_sm()
                            .text_color(p.muted)
                            .child(error.clone()),
                        "targets-error",
                        error.clone(),
                        Role::Alert,
                    ),
                )
                .child(div().px_3().pb_3().child(self.command(
                    p,
                    "retry-targets",
                    "Retry",
                    false,
                    self.popup.is_some(),
                    cx,
                    |this, _, cx| this.refresh_targets(cx),
                ))),
            Some(TargetsState::Loading(_)) | None => self
                .side_panel(p, "Local saves and destinations", None)
                .child(
                    self.accessibility.text(
                        div()
                            .px_3()
                            .py_3()
                            .text_sm()
                            .text_color(p.muted)
                            .child("Reading local saves and saved destinations…"),
                        "targets-loading",
                        "Reading local saves and saved destinations",
                        Role::Status,
                    ),
                ),
        };
        let mut stack = stack.child(panel);
        if let Some(screenshots) = self.screenshot_panel.as_ref()
            && screenshots.read(cx).instance() == profile.id
        {
            stack = stack.child(screenshots.clone());
        }
        stack.into_any_element()
    }

    /// Deliberately small read-only content surface. `select_tab` requests the
    /// inventory on the background executor; rendering never walks the filesystem.
    fn content_detail(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let mut panel = col()
            .px_5()
            .py_4()
            .gap_3()
            .child(self.accessibility.text(
                div().text_lg().font_semibold().child("Content"),
                "content-heading",
                "Content",
                Role::Heading,
            ))
            .when_some(
                self.selected_world()
                    .filter(|_| self.library_mode == LibraryMode::Worlds),
                |panel, world| panel.child(self.world_pack_section(world, p, cx)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("Read-only inventory of local mods, resource packs and shader packs."),
            );
        #[cfg(feature = "dev-catalog-review")]
        if let Some(samples) = self.version_samples(p, cx) {
            panel = panel.child(samples);
        }
        match self.content.as_ref() {
            Some(ContentState::Ready { scan, .. }) => {
                panel = panel.child(self.mods_inventory(&scan.mods, p));
                match &scan.packs {
                    Ok(inventory) => {
                        if inventory.game_root == ContentRootState::Missing {
                            panel = panel.child(self.content_status(
                            "content-root",
                            "This instance has no game folder yet, so there is no content to list."
                                .to_owned(),
                            p,
                            ));
                        }
                        for folder in &inventory.folders {
                            panel = panel.child(self.content_folder(folder, p));
                        }
                    }
                    Err(_) => {
                        panel = panel.child(self.content_status(
                            "content-error",
                            "Resource packs and shader packs could not be read. Refresh content to try again."
                                .to_owned(),
                            p,
                        ));
                    }
                }
            }
            Some(ContentState::Loading { .. }) | None => {
                panel = panel.child(self.content_status(
                    "content-loading",
                    "Reading content folders…".to_owned(),
                    p,
                ));
            }
        }
        panel
            .child(command_row(p).child(self.command(
                p,
                "refresh-content",
                "Refresh content",
                false,
                self.busy() || self.popup.is_some(),
                cx,
                |this, _, cx| this.refresh_content(cx),
            )))
            .into_any_element()
    }

    fn world_pack_section(
        &self,
        world: &LibraryWorld,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let current = self
            .world_packs
            .as_ref()
            .filter(|read| read.world == world.id);
        let label = format!("Data packs for {}", world.display_name);
        let section = col()
            .gap_2()
            .child(self.accessibility.text(
                div().font_semibold().child(label.clone()),
                "world-packs-heading",
                label,
                Role::Heading,
            ))
            .child(command_row(p).child(self.command(
                p,
                "read-world-packs",
                if current.is_none() {
                    "Inspect data packs"
                } else {
                    "Refresh data packs"
                },
                false,
                self.popup.is_some() || current.is_some_and(|read| read.result.is_none()),
                cx,
                |this, _, cx| this.read_world_packs(cx),
            )));
        match current.map(|read| &read.result) {
            None => section,
            Some(None) => section.child(self.content_status(
                "world-packs-loading",
                "Reading local data packs…".into(),
                p,
            )),
            Some(Some(Err(message))) => {
                section.child(self.content_status("world-packs-error", message.clone(), p))
            }
            Some(Some(Ok(folder))) => section
                .child(self.content_status(
                    "world-packs-activation",
                    "Minecraft manages activation for this world.".into(),
                    p,
                ))
                .child(self.content_folder(folder, p)),
        }
        .into_any_element()
    }

    fn content_status(&self, id: impl Into<String>, text: String, p: Palette) -> AnyElement {
        self.accessibility
            .text(
                div().text_sm().text_color(p.muted).child(text.clone()),
                id,
                text,
                Role::Status,
            )
            .into_any_element()
    }

    fn mods_inventory(
        &self,
        result: &Result<carbon_content::ContentSnapshot, carbon_content::ContentError>,
        p: Palette,
    ) -> gpui::Div {
        use carbon_content::{ContentError, NoteReason};

        const MAX_VISIBLE_ROWS: usize = 256;

        let mut section = col().gap_1().py_2().child(self.accessibility.text(
            div().font_semibold().child("Mods"),
            "content-mods-heading",
            "Mods",
            Role::Heading,
        ));
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let message = match error {
                    ContentError::Busy => {
                        "Mods are in use. Refresh content when the instance is idle."
                    }
                    ContentError::IndexInvalid | ContentError::IndexOversized => {
                        "The managed mod index could not be read."
                    }
                    ContentError::LimitExceeded => {
                        "The mod inventory exceeds the supported scan limit."
                    }
                    _ => "The mod inventory could not be read. Refresh content to try again.",
                };
                return section.child(self.content_status(
                    "content-mods-error",
                    message.to_owned(),
                    p,
                ));
            }
        };
        let count = snapshot.entries.len() + snapshot.untracked.len();
        if count == 0 {
            let message = if snapshot.instance_present {
                "No mods listed."
            } else {
                "This instance has no prepared content directory yet."
            };
            section =
                section.child(self.content_status("content-mods-empty", message.to_owned(), p));
        }
        let tracked = snapshot.entries.iter().map(|entry| {
            (
                entry.filename.as_str(),
                mod_inventory_status(entry.state, entry.enabled),
            )
        });
        let untracked = snapshot
            .untracked
            .iter()
            .map(|entry| (entry.filename.as_str(), Cow::Borrowed("Untracked file")));
        for (index, (name, status)) in tracked.chain(untracked).take(MAX_VISIBLE_ROWS).enumerate() {
            let label = name
                .chars()
                .take(120)
                .map(|character| match character {
                    c if c.is_control()
                        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
                    {
                        '�'
                    }
                    c => c,
                })
                .collect::<String>();
            section = section.child(self.inventory_row(
                format!("content-mods-{index}"),
                &label,
                &status,
                p,
            ));
        }
        let mut notes = snapshot
            .notes
            .iter()
            .filter(|note| {
                !matches!(
                    note.reason,
                    NoteReason::InstanceMissing | NoteReason::IndexMissing
                )
            })
            .map(|note| note.message())
            .collect::<Vec<_>>();
        notes.sort_unstable();
        notes.dedup();
        for (index, note) in notes.into_iter().enumerate() {
            section = section.child(self.content_status(
                format!("content-mods-note-{index}"),
                note.to_owned(),
                p,
            ));
        }
        if count > MAX_VISIBLE_ROWS {
            section = section.child(self.content_status(
                "content-mods-omitted",
                format!("Showing {MAX_VISIBLE_ROWS} of {count} entries."),
                p,
            ));
        }
        section
    }

    fn inventory_row(&self, id: String, name: &str, status: &str, p: Palette) -> AnyElement {
        self.accessibility
            .text(
                row()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .py_1()
                    .border_t_1()
                    .border_color(p.stroke)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.muted)
                            .child(status.to_owned()),
                    ),
                id,
                format!("{name}, {status}"),
                Role::Label,
            )
            .into_any_element()
    }

    fn content_folder(&self, folder: &ContentFolder, p: Palette) -> AnyElement {
        let key = match folder.category {
            ContentCategory::ResourcePacks => "resource-packs",
            ContentCategory::ShaderPacks => "shader-packs",
            ContentCategory::DataPacks => "world-data-packs",
        };
        let summary = match folder.state {
            ContentFolderState::Missing => "Not present".to_owned(),
            ContentFolderState::Empty => "Empty".to_owned(),
            ContentFolderState::Unavailable => "Unavailable".to_owned(),
            ContentFolderState::Listed if folder.scan_limited && folder.entries.is_empty() => {
                "Incomplete listing".to_owned()
            }
            ContentFolderState::Listed if folder.omitted || folder.scan_limited => {
                format!("{}+ listed", folder.entries.len())
            }
            ContentFolderState::Listed => format!("{} listed", folder.entries.len()),
        };
        let mut section = col().gap_1().py_2().child(
            self.accessibility.text(
                row()
                    .w_full()
                    .justify_between()
                    .gap_3()
                    .child(div().font_semibold().child(folder.category.label()))
                    .child(div().text_xs().text_color(p.muted).child(summary.clone())),
                format!("content-{key}-heading"),
                format!("{}, {summary}", folder.category.label()),
                Role::Heading,
            ),
        );
        match folder.state {
            ContentFolderState::Missing => {
                section = section.child(self.content_status(
                    format!("content-{key}-missing"),
                    if folder.category == ContentCategory::DataPacks { "This world has no data-pack folder." } else { "This folder is not in the instance's game folder. Carbon did not create it." }
                        .to_owned(),
                    p,
                ));
            }
            ContentFolderState::Unavailable => {
                section = section.child(self.content_status(
                    format!("content-{key}-unavailable"),
                    "This folder could not be read safely. Carbon does not follow linked folders."
                        .to_owned(),
                    p,
                ));
            }
            _ => {}
        }
        if folder.state == ContentFolderState::Listed {
            if folder.entries.is_empty() {
                section = section.child(self.content_status(
                    format!("content-{key}-unsupported"),
                    if folder.scan_limited {
                        "No supported items were found before the scan stopped.".to_owned()
                    } else {
                        "No supported items.".to_owned()
                    },
                    p,
                ));
            }
            for (index, entry) in folder.entries.iter().enumerate() {
                let kind = match entry.kind {
                    carbon_profiles::ContentEntryKind::Directory => "Folder",
                    carbon_profiles::ContentEntryKind::Zip => "ZIP archive",
                    carbon_profiles::ContentEntryKind::File => "File",
                };
                section = section.child(self.inventory_row(
                    format!("content-{key}-{index}"),
                    &entry.name,
                    kind,
                    p,
                ));
            }
            if folder.omitted {
                section = section.child(self.content_status(
                    format!("content-{key}-omitted"),
                    format!("Only the first {} entries are shown.", folder.entries.len()),
                    p,
                ));
            }
            if folder.scan_limited {
                section = section.child(self.content_status(
                    format!("content-{key}-scan-limited"),
                    "The scan stopped at its entry limit; more entries may exist.".to_owned(),
                    p,
                ));
            }
        }
        section.into_any_element()
    }

    fn readable_detail_row(
        &self,
        id: &'static str,
        label: &'static str,
        value: String,
        palette: Palette,
    ) -> super::accessibility::Semantic {
        let text = format!("{label}: {value}");
        self.accessibility
            .text(detail_row(label, value, palette), id, text, Role::Label)
    }

    fn setup_diagnostics(
        &self,
        p: Palette,
        inspection: Option<&Inspection>,
        receipt: Option<&GameFilesPrepared>,
        storage: Option<&GameFileStoreSummary>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let enabled = !self.busy() && self.profile_issue.is_none();
        let controls = row()
            .flex_wrap()
            .gap_2()
            .py_3()
            .child(self.command(
                p,
                "check-setup",
                if inspection.is_some() {
                    "Recheck setup"
                } else {
                    "Check setup"
                },
                false,
                !enabled,
                cx,
                |this, _, cx| this.check_setup(cx),
            ))
            .child(self.command(
                p,
                "check-storage",
                "Check game-file storage",
                false,
                !enabled,
                cx,
                |this, _, cx| this.check_storage(cx),
            ))
            .child(self.command(
                p,
                "preview-support-bundle",
                "Preview support bundle",
                false,
                self.popup.is_some() || self.picker_open,
                cx,
                Self::preview_support_bundle,
            ));
        let mut panel = col().pt_3();
        let Some(report) = inspection else {
            if let Some(summary) = storage {
                panel = panel.child(storage_snapshot(&self.accessibility, summary, p));
            }
            return panel.child(controls);
        };
        let validation = crate::setup_validation::section(&report.validation);
        let validation_block = {
            let mut block = col()
                .min_w_0()
                .w_full()
                .gap_1()
                .child(self.accessibility.text(
                    detail_row("Validation", validation.state_label.to_owned(), p),
                    "setup-validation-state",
                    validation.state_text(),
                    Role::Label,
                ))
                .child(
                    self.accessibility.text(
                        div()
                            .min_w_0()
                            .text_sm()
                            .text_color(p.muted)
                            .child(validation.state_note.clone()),
                        "setup-validation-note",
                        validation.state_note.clone(),
                        Role::Label,
                    ),
                );
            if let (Some(effective_java), Some(effective_text)) = (
                validation.effective_java.clone(),
                validation.effective_java_text(),
            ) {
                block = block.child(self.accessibility.text(
                    detail_row("Effective Java", effective_java, p),
                    "setup-validation-effective-java",
                    effective_text,
                    Role::Label,
                ));
            }
            if !validation.issues.is_empty() {
                let mut issues = col().min_w_0().w_full().gap_1();
                for (index, issue) in validation.issues.iter().enumerate() {
                    let action = issue.action_text();
                    let item = col()
                        .min_w_0()
                        .w_full()
                        .gap_0p5()
                        .py_1()
                        .border_t_1()
                        .border_color(p.stroke)
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_semibold()
                                .child(issue.heading_text()),
                        )
                        .child(
                            self.accessibility.text(
                                div()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(issue.detail.clone()),
                                format!("setup-validation-issue-{index}-detail"),
                                issue.detail.clone(),
                                Role::Label,
                            ),
                        )
                        .child(
                            self.accessibility.text(
                                div()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(action.clone()),
                                format!("setup-validation-issue-{index}-action"),
                                action,
                                Role::Label,
                            ),
                        );
                    issues = issues.child(self.accessibility.group(
                        item,
                        format!("setup-validation-issue-{index}"),
                        issue.heading_text(),
                        Role::ListItem,
                    ));
                }
                block = block.child(self.accessibility.group(
                    issues,
                    "setup-validation-issues",
                    "Validation issues",
                    Role::List,
                ));
            }
            self.accessibility.group(
                block,
                "setup-validation",
                "Java settings validation",
                Role::Group,
            )
        };
        let runtime = &report.runtime;
        let mut java = match runtime.state {
            "compatible" => "Compatible".to_owned(),
            "incompatible" => "Incompatible".to_owned(),
            _ => format!("No compatible Java {} found", report.metadata.java_major),
        };
        for value in [runtime.version.as_deref(), runtime.source]
            .into_iter()
            .flatten()
        {
            java.push_str(" · ");
            java.push_str(value);
        }
        let client = match report.client_file.status {
            carbon_vanilla::ClientState::Verified => "Verified",
            carbon_vanilla::ClientState::RepairNeeded => "Repair needed",
            carbon_vanilla::ClientState::Missing => "Missing",
        };
        let managed = match report.managed_java {
            RuntimeStatus::Available {
                release,
                download_bytes,
                ..
            } => Some((
                "Prepare managed JDK",
                "Download required",
                release,
                download_bytes,
            )),
            RuntimeStatus::Ready {
                release,
                download_bytes,
                ..
            } => Some(("Verify managed JDK", "Ready", release, download_bytes)),
            RuntimeStatus::RepairNeeded {
                release,
                download_bytes,
                ..
            } => Some((
                "Repair managed JDK",
                "Repair required",
                release,
                download_bytes,
            )),
            RuntimeStatus::Unsupported { .. } => None,
        };
        let metadata = &report.metadata;
        let provenance = match metadata.origin {
            carbon_vanilla::Origin::Network => "Mojang",
            carbon_vanilla::Origin::Cache => "Local cache",
        };
        panel = panel
            .child(self.readable_detail_row(
                "setup-source",
                "Version source",
                format!("{} · {provenance}", metadata.release_type),
                p,
            ))
            .child(self.readable_detail_row(
                "setup-sha1",
                "Metadata SHA‑1",
                metadata.metadata_sha1.clone(),
                p,
            ))
            .child(self.readable_detail_row(
                "setup-client-size",
                "Client size",
                size_label(metadata.client_bytes),
                p,
            ))
            .child(self.readable_detail_row(
                "setup-asset-index-size",
                "Asset index size",
                size_label(metadata.asset_index_bytes),
                p,
            ))
            .child(self.readable_detail_row(
                "setup-library-count",
                "Library entries",
                metadata.library_count.to_string(),
                p,
            ))
            .when_some(receipt, |panel, receipt| {
                panel.child(self.readable_detail_row(
                    "setup-reused",
                    "Files reused",
                    size_label(receipt.reused_bytes),
                    p,
                ))
            })
            .child(self.readable_detail_row("setup-detected-java", "Detected Java", java, p))
            .child(self.readable_detail_row("setup-client-jar", "Client JAR", client.to_owned(), p))
            .when_some(managed, |panel, (_, state, release, bytes)| {
                panel
                    .child(self.readable_detail_row(
                        "setup-managed-jdk",
                        "Managed JDK",
                        format!("Java {} · {state} · {release}", metadata.java_major),
                        p,
                    ))
                    .child(self.readable_detail_row(
                        "setup-jdk-download",
                        "JDK download",
                        size_label(bytes),
                        p,
                    ))
            });
        if let Some(summary) = storage {
            panel = panel.child(storage_snapshot(&self.accessibility, summary, p));
        }
        panel
            .child(validation_block)
            .child(controls
                .child(self.command(p, "choose-java", "Choose Java folder", false, !enabled, cx,
                    |this, window, cx| this.select_java(window, cx)))
                .when_some(managed, |row, (label, _, _, _)| row.child(self.command(p, "prepare-jdk", label, false, !enabled, cx,
                    |this, _, cx| this.prepare_jdk(cx))))
                .child(self.command(p, "import", if data::client_verified(report) { "Verify client JAR" } else { "Import client JAR" },
                    false, !enabled, cx, |this, window, cx| this.pick(Picker::Client, window, cx)))
                .when(report.game_files_prepared && data::client_verified(report), |row| row.child(
                    self.command(p, "review-repair", "Review repair", false, !enabled, cx, |this, _, cx| this.review_install(cx))))
                .when(report.session_supported && report.managed_java.java_home().is_some(), |row| row.child(
                    self.command(p, "sandbox-test", "Open sandbox test", false, !enabled, cx, |this, _, cx| this.launch_sandbox(cx)))))
            .child(div().text_sm().text_color(p.muted).child(if report.session_supported {
                "A local client JAR is optional. The sandbox test opens a separate window and writes only sample saves."
            } else {
                "A local client JAR is optional."
            }))
    }

    fn workspace_tabs(
        &self,
        tabs: &[Tab],
        p: Palette,
        cx: &Context<Self>,
    ) -> accessibility::Semantic {
        let strip = row()
            .flex_wrap()
            .w_full()
            .gap_2()
            .px_5()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.stroke)
            .children(tabs.iter().copied().enumerate().map(|(index, tab)| {
                let selected = self.tab == tab;
                let focus = self.tab_focus[tab.index()].clone().tab_stop(selected);
                let prev = tabs[(index + tabs.len() - 1) % tabs.len()];
                let next = tabs[(index + 1) % tabs.len()];
                let first = tabs[0];
                let last = tabs[tabs.len() - 1];
                let id = SharedString::from(format!("tab-{tab:?}"));
                let name = match (self.review, tab) {
                    (true, Tab::Overview) => "Updates",
                    (true, Tab::Settings) => "Diagnostics",
                    (_, Tab::Overview) => "Overview",
                    (_, Tab::Settings) => "Settings",
                    (_, Tab::Storage) => "Storage",
                    (_, Tab::Content) => "Content",
                }
                .to_owned();
                let item = row()
                    .id(id.clone())
                    .relative()
                    .h(px(36.))
                    .min_w(px(86.))
                    .px_3()
                    .justify_center()
                    .text_sm()
                    .text_color(if selected { p.ink } else { p.muted })
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .when(selected, |item| {
                        item.font_semibold().child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_1()
                                .right_1()
                                .h(px(2.))
                                .bg(p.accent),
                        )
                    })
                    .when(self.popup.is_none(), |item| {
                        item.track_focus(&focus)
                            .hover(|style| style.bg(p.layer).text_color(p.ink))
                            .focus(|style| style.border_color(p.accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_tab(tab, window, cx)
                            }))
                            .on_key_down(cx.listener(
                                move |this, event: &gpui::KeyDownEvent, window, cx| {
                                    let target = match event.keystroke.key.as_str() {
                                        "left" => prev,
                                        "right" => next,
                                        "home" => first,
                                        "end" => last,
                                        _ => return,
                                    };
                                    this.select_tab(target, window, cx);
                                    cx.stop_propagation();
                                },
                            ))
                    })
                    .child(name.clone());
                let weak = cx.weak_entity();
                self.accessibility
                    .button(
                        item,
                        id.into(),
                        name,
                        Role::Tab,
                        self.popup.is_some(),
                        Some(selected),
                        move |window, cx| {
                            let _ = weak.update(cx, |this, cx| this.select_tab(tab, window, cx));
                        },
                    )
                    .with_focus(focus)
            }));
        self.accessibility
            .group(strip, "workspace-tabs", "Workspace sections", Role::TabList)
    }
    fn fixture_detail(&self, p: Palette, detail_opacity: f32, cx: &Context<Self>) -> AnyElement {
        let disabled = self.fixture_busy() || self.fixture_issue.is_some();
        let Some(item) = self.selected_fixture() else {
            return col()
                .child(
                    div()
                        .px_5()
                        .py_4()
                        .text_lg()
                        .font_semibold()
                        .child("Synthetic review fixtures"),
                )
                .child(self.command(
                    p,
                    "install-forest",
                    "Install Forest sample",
                    true,
                    disabled,
                    cx,
                    |this, _, cx| this.fixture_action(Action::CreateSample, cx),
                ))
                .into_any_element();
        };
        let id = item.id;
        let operation = if !item.healthy {
            ("Repair files", Action::Repair { instance: id })
        } else {
            match (item.phase, item.generation) {
                (Phase::Idle, Generation::A) => ("Review update", Action::Review { instance: id }),
                (Phase::Idle, Generation::B) => {
                    ("Roll back to A", Action::Rollback { instance: id })
                }
                (Phase::Review, _) => ("Stage update", Action::Stage { instance: id }),
                (Phase::Interrupted, _) => ("Resume update", Action::Resume { instance: id }),
                (Phase::Staged, _) => ("Activate B", Action::Activate { instance: id }),
            }
        };
        let commands = command_row(p)
            .child(self.command(
                p,
                "fixture-primary",
                operation.0,
                true,
                disabled,
                cx,
                move |this, _, cx| this.fixture_action(operation.1, cx),
            ))
            .child(self.command(
                p,
                "fixture-play",
                "Check Play requirements",
                false,
                disabled,
                cx,
                |this, _, cx| this.check_fixture_play(cx),
            ))
            .when(item.healthy, |r| {
                r.child(self.command(
                    p,
                    "fixture-repair",
                    "Repair files",
                    false,
                    disabled,
                    cx,
                    move |this, _, cx| this.fixture_action(Action::Repair { instance: id }, cx),
                ))
            })
            .when(item.phase != Phase::Idle, |r| {
                r.child(self.command(
                    p,
                    "fixture-cancel",
                    "Cancel update",
                    false,
                    disabled,
                    cx,
                    move |this, _, cx| this.fixture_action(Action::Cancel { instance: id }, cx),
                ))
            })
            .when(matches!(item.phase, Phase::Review | Phase::Staged), |r| {
                r.child(self.command(
                    p,
                    "fixture-interrupt",
                    "Simulate interruption",
                    false,
                    disabled,
                    cx,
                    move |this, _, cx| this.fixture_action(Action::Interrupt { instance: id }, cx),
                ))
            });
        let review = item.review.as_ref().map(|diff| {
            format!(
                "Add {} · Remove {} · Reuse {}",
                diff.added.join(", "),
                diff.removed.join(", "),
                diff.retained.join(", ")
            )
        });
        let store = self.fixtures.as_ref().expect("fixture has a snapshot");
        let body = match self.tab {
            Tab::Overview => col().px_5().py_4().gap_3()
                .child(div().font_semibold().text_lg().child("Update and recovery"))
                .child(commands)
                .when(self.fixture_play_checked == Some(id), |pane| pane.child(
                    div().p_3().bg(p.layer).child("This sample contains synthetic files and cannot launch Minecraft. You can update or repair it here.")
                ))
                .when_some(review, |pane, review| pane.child(col().gap_2()
                    .child(div().font_semibold().child("Generation A → B"))
                    .child(div().text_sm().text_color(p.muted).child(review)))),
            Tab::Storage => col().px_5().py_4().gap_3()
                .child(div().font_semibold().text_lg().child("Content reuse"))
                .child(div().text_sm().text_color(p.muted).child("Forest Repeat reuses the same objects. Coast shares most of Forest’s immutable bytes. Each has its own save and settings."))
                .child(col()
                    .child(detail_row("Fixture bytes read", size_label(store.metrics.source_bytes), p))
                    .child(detail_row("Bytes reused", size_label(store.metrics.reused_bytes), p))
                    .child(detail_row("Object allocation", store.metrics.allocated_object_bytes.map(size_label).unwrap_or_else(|| "Unavailable".into()), p))
                    .child(detail_row("Active size", size_label(store.metrics.active_logical_bytes), p)))
                .child(row().flex_wrap().gap_2()
                    .child(self.command(p, "install-repeat", "Install exact repeat", false,
                        disabled || store.instances.iter().any(|i| i.id == InstanceId::Repeat), cx,
                        |this, _, cx| this.fixture_action(Action::CreateRepeat, cx)))
                    .child(self.command(p, "install-coast", "Install Coast sample", false,
                        disabled || store.instances.iter().any(|i| i.id == InstanceId::Overlap), cx,
                        |this, _, cx| this.fixture_action(Action::CreateOverlap, cx)))),
            Tab::Content => col().px_5().py_4().gap_3()
                .child(div().font_semibold().text_lg().child("Content"))
                .child(div().text_sm().text_color(p.muted).child("Synthetic fixtures keep their existing storage model. A personal profile content inventory is not read here.")),
            Tab::Settings => col().px_5().py_4().gap_3()
                .child(div().font_semibold().text_lg().child("Private fixture data"))
                .child(col()
                    .child(detail_row("Sample setting", item.setting.to_string(), p))
                    .child(detail_row("Save revision", item.save_revision.to_string(), p)))
                .child(div().text_sm().text_color(p.muted).child("A save edited under B requires B to reopen it."))
                .child(row().flex_wrap().gap_2()
                    .child(self.command(p, "fixture-setting", "Change sample setting", false, disabled, cx,
                        move |this, _, cx| this.fixture_action(Action::EditSetting { instance: id }, cx)))
                    .child(self.command(p, "fixture-save", "Edit sample save", false, disabled, cx,
                        move |this, _, cx| this.fixture_action(Action::EditSave { instance: id }, cx))))
                .child(div().pt_3().font_semibold().child("Fault simulation"))
                .child(div().text_sm().text_color(p.muted).child("These operations affect shared fixture content. Repair restores it for every sample using those bytes."))
                .child(row().flex_wrap().gap_2()
                    .child(self.command(p, "fixture-missing", "Simulate missing file", false, disabled, cx,
                        move |this, _, cx| this.fixture_action(Action::SimulateMissing { instance: id }, cx)))
                    .child(self.command(p, "fixture-corrupt", "Simulate corrupt file", false, disabled, cx,
                        move |this, _, cx| this.fixture_action(Action::SimulateCorruption { instance: id }, cx)))),
        };
        col()
            .child(
                col()
                    .px_5()
                    .py_4()
                    .gap_1()
                    .bg(p.layer)
                    .child(
                        div()
                            .text_size(px(25.))
                            .line_height(px(29.))
                            .font_semibold()
                            .child(item.name),
                    )
                    .child(div().text_sm().text_color(p.muted).child(format!(
                        "Synthetic fixture · Generation {:?} · {}",
                        item.generation,
                        fixture_status(item)
                    ))),
            )
            .child(self.workspace_tabs(&[Tab::Overview, Tab::Storage, Tab::Settings], p, cx))
            .child(content_fade(body.into_any_element(), detail_opacity))
            .into_any_element()
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_home_artwork(self.surface == super::Surface::Home, window, cx);
        let now = Instant::now();
        // Read the platform signal only while a cue is moving. Idle paints and
        // theme swaps never poll it and never request an extra frame.
        let moving = self.navigation_settle.active(now) || self.detail_settle.active(now);
        let reduced = moving && self.reduced_motion();
        if reduced {
            // Finish in place so later paints stop polling the platform signal.
            self.navigation_settle.snap();
            self.detail_settle.snap();
        }
        let (navigation_opacity, navigation_frame) = self.navigation_settle.sample(now, reduced);
        let (detail_opacity, detail_frame) = self.detail_settle.sample(now, reduced);
        if navigation_frame || detail_frame {
            window.request_animation_frame();
        }
        let p = Palette::read(self.preference, window.appearance());
        if self.applied_dark != Some(p.dark) {
            self.applied_dark = Some(p.dark);
            p.apply(window, cx);
            shell::apply_frame(window, p.dark);
            #[cfg(windows)]
            if let Some(menu) = &self.native_menu {
                menu.apply_appearance(p.dark);
            }
        }
        self.frame_ready(window);
        let narrow = is_narrow(window);
        let content_width = f32::from(window.viewport_size().width);
        let stage = layout_stage(content_width, self.rail_width);
        let staged_detail = StagedDetail {
            stage,
            main_width: main_column_width(content_width, self.rail_width, stage),
        };
        let screenshot_visible = self.surface == Surface::Library
            && self.tab == Tab::Overview
            && (!narrow || self.show_detail)
            && self.screenshot_subject().is_some();
        if self.screenshot_sync_needed(screenshot_visible) {
            cx.defer_in(window, move |this, _, cx| {
                this.sync_screenshot_inventory(screenshot_visible, cx)
            });
        }
        let account = self.account.read(cx);
        let account_name = account.active_account().map(|active| active.name.clone());
        let have_detail = if self.review {
            self.selected_fixture().is_some()
        } else {
            self.selected_profile().is_some()
        };
        let inline_activity = self.surface == Surface::Library
            && !self.review
            && self.tab == Tab::Overview
            && (!narrow || self.show_detail)
            && self
                .task
                .as_ref()
                .and_then(|task| task.profile)
                .is_some_and(|id| match self.library_mode {
                    LibraryMode::Instances => have_detail && self.personal == Some(id),
                    LibraryMode::Worlds => {
                        self.selected_world()
                            .is_some_and(|world| world.id.instance == id)
                            && self.profiles.iter().any(|profile| profile.id == id)
                    }
                });
        let activity_name = self
            .activity_target()
            .and_then(|target| self.activity_name(target));
        let activity = self
            .task
            .as_ref()
            .or(self.fixture_task.as_ref())
            .map(|task| {
                if inline_activity {
                    activity_name.map_or_else(
                        || "Instance task running".to_owned(),
                        |name| format!("Working on {name}"),
                    )
                } else if task.activity.cancel.load(Ordering::Acquire) {
                    "Cancellation requested…".to_owned()
                } else {
                    let phase = task.meter.read(cx).target.label();
                    if phase == "Starting…" {
                        task.label
                    } else {
                        phase
                    }
                    .to_owned()
                }
            })
            .unwrap_or_else(|| self.message.clone());
        let activity = match activity_name {
            Some(name) if !inline_activity => format!("{name} · {activity}"),
            _ => activity,
        };
        let footer_meter = self
            .task
            .as_ref()
            .or(self.fixture_task.as_ref())
            .filter(|task| !inline_activity && !task.activity.cancel.load(Ordering::Acquire));
        let can_cancel_activity = self.active_cancellable_task().is_some();
        let cancelling_activity = self
            .active_cancellable_task()
            .is_some_and(|task| task.activity.cancel.load(Ordering::Acquire));
        let stack_activity = narrow && footer_meter.is_some();
        let body: AnyElement = if self.surface == Surface::Home {
            self.home_view(p, window, cx)
        } else {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .when(!narrow || !self.show_detail || !have_detail, |body| {
                    body.child(self.sidebar(p, narrow, cx))
                })
                .when(!narrow || self.show_detail, |body| {
                    body.child(self.workspace(p, narrow, staged_detail, detail_opacity, cx))
                })
                .into_any_element()
        };
        // The destination body stays mounted and interactive throughout; this
        // wrapper only softens its first paint after an explicit switch.
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(navigation_opacity < 1.0, |body| {
                body.opacity(navigation_opacity)
            })
            .child(body)
            .into_any_element();
        let frame = col()
            .id("launcher-frame")
            .size_full()
            .bg(p.frame)
            .text_color(p.ink())
            .text_size(px(14.))
            .font_family(if cfg!(windows) {
                "Segoe UI"
            } else {
                ".SystemUIFont"
            })
            .track_focus(&self.root_focus)
            .key_context("CarbonDesktop")
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if !event.dragging() {
                    if this.rail_drag.take().is_some() {
                        cx.notify();
                    }
                    return;
                }
                let Some((start_x, start_width)) = this
                    .rail_drag
                    .as_ref()
                    .map(|drag| (drag.start_x, drag.start_width))
                else {
                    return;
                };
                let width = start_width + (f32::from(event.position.x) - start_x);
                if clamp_rail_width(width) != this.rail_width {
                    this.set_rail_width(width);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.rail_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.rail_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .when(self.popup.is_some(), |owner| {
                owner
                    .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
            })
            .on_action(cx.listener(|this, _: &shell::CloseLauncher, win, cx| {
                // Share the close guard with native menu commands.
                this.close_from_menu(win, cx)
            }))
            .on_action(cx.listener(|this, _: &shell::OpenFile, win, cx| {
                this.open_shell_menu(shell::Page::File, win, cx)
            }))
            .on_action(cx.listener(|this, _: &shell::OpenView, win, cx| {
                this.open_shell_menu(shell::Page::View, win, cx)
            }))
            .on_action(
                cx.listener(|this, _: &FindInstance, win, cx| this.reveal_library(win, cx, true)),
            )
            .on_action(cx.listener(|this, _: &NewInstance, win, cx| {
                this.editor(popup::Mode::Create, win, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ImportPack, win, cx| this.pick(Picker::Pack, win, cx)),
            )
            .on_action(cx.listener(|this, _: &Back, win, cx| {
                if this.surface == Surface::Library
                    && back_returns_to_detail(
                        this.search_back_to_detail,
                        this.show_detail,
                        is_narrow(win),
                    )
                {
                    if let Some(query) = this.take_temporary_find_restore_query() {
                        this.search
                            .update(cx, |input, cx| input.set_value(&query, win, cx));
                    }
                    this.show_detail = true;
                    this.detail_focus.focus(win);
                    cx.notify();
                } else if this.surface == Surface::Library && this.show_detail {
                    this.clear_temporary_find();
                    this.find(win, cx);
                } else {
                    this.clear_temporary_find();
                    if !this.history_back(win, cx) {
                        this.root_focus.focus(win);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &HistoryBack, win, cx| {
                if !this.history_back(win, cx) {
                    this.root_focus.focus(win);
                }
            }))
            .on_action(
                cx.listener(|this, _: &FocusActivity, win, _| this.activity_focus.focus(win)),
            )
            .when(self.surface == Surface::Library, |shell| {
                shell.child(
                    row()
                        .flex_wrap()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .border_b_1()
                        .border_color(p.stroke)
                        .child(
                            row()
                                .gap_2()
                                .pr_1()
                                .child(icons::brand_mark(p.dark, px(24.)))
                                .when(!narrow, |brand| {
                                    brand.child(div().font_semibold().child("Carbon Desktop"))
                                }),
                        )
                        .child(self.surface_tabs(p, cx))
                        .when(!self.history.is_empty(), |bar| {
                            bar.child(self.command(
                                p,
                                "history-back",
                                "Back",
                                false,
                                self.popup.is_some(),
                                cx,
                                |this, window, cx| {
                                    if !this.history_back(window, cx) {
                                        this.root_focus.focus(window);
                                    }
                                },
                            ))
                        })
                        .child(div().flex_none().w(px(1.)).h(px(20.)).bg(p.stroke))
                        .child(self.toolbar_command(
                            p,
                            "new",
                            "New instance",
                            Icon::Add,
                            self.busy(),
                            cx,
                            |this, win, cx| this.editor(popup::Mode::Create, win, cx),
                        ))
                        .child(self.command(
                            p,
                            "app-settings",
                            "App settings",
                            false,
                            self.popup.is_some() || self.picker_open,
                            cx,
                            |this, window, cx| this.open_settings(window, cx),
                        ))
                        .when(cfg!(target_os = "linux"), |bar| {
                            bar.child(self.command(
                                p,
                                "file-menu",
                                "File",
                                false,
                                self.popup.is_some(),
                                cx,
                                |this, win, cx| this.open_shell_menu(shell::Page::File, win, cx),
                            ))
                            .child(self.command(
                                p,
                                "view-menu",
                                "View",
                                false,
                                self.popup.is_some(),
                                cx,
                                |this, win, cx| this.open_shell_menu(shell::Page::View, win, cx),
                            ))
                        })
                        .child(div().flex_1())
                        .when_some(account_name.filter(|_| !narrow), |bar, name| {
                            bar.child(
                                self.accessibility.text(
                                    div()
                                        .max_w(px(155.))
                                        .truncate()
                                        .text_sm()
                                        .text_color(p.muted)
                                        .child(name.clone()),
                                    "active-account-name",
                                    name,
                                    Role::Label,
                                ),
                            )
                        })
                        .child(self.toolbar_command(
                            p,
                            "microsoft-account",
                            account.toolbar_label(),
                            Icon::Account,
                            self.popup.is_some() || self.picker_open,
                            cx,
                            |this, window, cx| this.open_account(window, cx),
                        )),
                )
            })
            .child(body)
            .child(
                self.accessibility.focus_group(
                    div()
                        .flex()
                        .id("activity")
                        .track_focus(&self.activity_focus)
                        .w_full()
                        .flex_none()
                        .when(stack_activity, |bar| bar.flex_col())
                        .border_t_1()
                        .border_color(p.stroke)
                        .focus(|style| style.border_color(p.accent))
                        .child(
                            row()
                                .px_3()
                                .py_2()
                                .gap_2()
                                .flex_1()
                                .min_w_0()
                                .when(stack_activity, |status| status.flex_none().w_full())
                                .child(div().text_xs().font_semibold().child("Activity"))
                                .child(
                                    col()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .child(self.accessibility.text(
                                            div().child(activity.clone()),
                                            "activity-status",
                                            activity,
                                            Role::Status,
                                        ))
                                        .when_some(footer_meter, |body, task| {
                                            body.child(self.accessibility.progress(&task.meter, cx))
                                        }),
                                ),
                        )
                        .child(
                            row()
                                .justify_end()
                                .when(activity_name.is_some() && !inline_activity, |bar| {
                                    bar.child(div().px_2().py_1().child(self.command(
                                        p,
                                        "activity-target",
                                        "Show task",
                                        false,
                                        self.popup.is_some() || self.picker_open,
                                        cx,
                                        |this, window, cx| this.show_activity_target(window, cx),
                                    )))
                                })
                                .when(
                                    self.fixture_activity
                                        && self.task.is_none()
                                        && self.fixture_task.is_none(),
                                    |bar| {
                                        bar.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .px_2()
                                                .py_1()
                                                .when(!narrow, |group| {
                                                    group.border_l_1().border_color(p.stroke)
                                                })
                                                .child(self.command(
                                                    p,
                                                    "start-fixture-activity",
                                                    "Start synthetic activity",
                                                    false,
                                                    self.popup.is_some() || self.picker_open,
                                                    cx,
                                                    |this, _, cx| this.start_fixture_activity(cx),
                                                )),
                                        )
                                    },
                                )
                                .when(!inline_activity && can_cancel_activity, |bar| {
                                    bar.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .px_2()
                                            .py_1()
                                            .when(!narrow, |group| {
                                                group.border_l_1().border_color(p.stroke)
                                            })
                                            .child(self.command(
                                                p,
                                                "cancel-job",
                                                "Cancel",
                                                false,
                                                cancelling_activity,
                                                cx,
                                                |this, _, _| this.cancel_task(),
                                            )),
                                    )
                                }),
                        ),
                    "activity",
                    "Activity",
                    Role::Group,
                    &self.activity_focus,
                ),
            );
        self.accessibility
            .frame(frame, self.popup.is_some() || self.picker_open)
    }
}

/// The Library status line for the active mode. Loading outranks a query in
/// Worlds because the list is not ready to judge matches yet; a query outranks
/// the empty state because it explains why nothing is listed.
fn library_status_label(
    library_mode: LibraryMode,
    worlds_loading: bool,
    query: &str,
) -> &'static str {
    let searching = !query.trim().is_empty();
    match library_mode {
        LibraryMode::Worlds if worlds_loading => "Reading local worlds…",
        LibraryMode::Worlds if searching => "No matching worlds",
        LibraryMode::Worlds => "No local worlds",
        LibraryMode::Instances if searching => "No matching instances",
        LibraryMode::Instances => "No instances",
    }
}

/// The single trailing rail status, if one belongs at the end. Loading
/// outranks a query, and a query outranks the empty state, which the
/// ungrouped row announces instead so it stays attached to that section.
fn library_rail_status(
    library_mode: LibraryMode,
    worlds_loading: bool,
    searching: bool,
    library_empty: bool,
    empty_label: &'static str,
) -> Option<(&'static str, &'static str)> {
    if library_mode == LibraryMode::Worlds && worlds_loading {
        return Some(("library-loading", empty_label));
    }
    if searching && library_empty {
        return Some(("library-no-matches", empty_label));
    }
    None
}

/// The empty or loading row one section paints, if any. A search or a
/// loading scan owns the trailing status line: it paints once at the end
/// instead of repeating under every empty section. Only a Worlds scan is a
/// loading state for this rail; it must not silence the Instances empty row,
/// which has no trailing loading status of its own. Only a truly empty
/// library announces the global empty state from the ungrouped row; a named
/// folder's emptiness stays a static label, and an ungrouped section whose
/// items are all filed elsewhere paints nothing.
fn section_empty_row(
    section: &Section,
    searching: bool,
    library_mode: LibraryMode,
    worlds_loading: bool,
    library_empty: bool,
    empty_label: &'static str,
) -> Option<(&'static str, Role)> {
    if searching || !section.expanded || section.members != 0 {
        return None;
    }
    if !section.is_ungrouped() {
        return Some(("Empty folder", Role::Label));
    }
    let loading = library_mode == LibraryMode::Worlds && worlds_loading;
    if loading || !library_empty {
        return None;
    }
    Some((empty_label, Role::Status))
}

fn folder_key_id(key: FolderKey) -> String {
    key.folder_id()
        .map_or_else(|| "ungrouped".to_owned(), |id| id.to_string())
}

fn member_key_id(member: &FolderMember) -> String {
    match member {
        FolderMember::Instance { id } => format!("instance-{id}"),
        FolderMember::World {
            instance,
            directory,
        } => format!("world-{instance}-{directory}"),
    }
}

fn mark(p: Palette, icon: Icon, large: bool) -> gpui::Div {
    div()
        .flex_none()
        .size(px(if large { 38. } else { 24. }))
        .when(large, |mark| {
            mark.bg(p.surface).border_1().border_color(p.stroke)
        })
        .flex()
        .items_center()
        .justify_center()
        .child(icon.render(
            px(match (icon, large) {
                (Icon::Builtin(_), true) => 32.,
                (Icon::Builtin(_), false) => 24.,
                (_, true) => 22.,
                (_, false) => 15.,
            }),
            p.ink,
        ))
}

#[derive(Debug, Eq, PartialEq)]
struct StorageSnapshotText {
    coverage: &'static str,
    generations: String,
    receipts: String,
    objects: String,
    scan_limited: bool,
}

fn storage_snapshot_text(summary: &GameFileStoreSummary) -> StorageSnapshotText {
    let coverage = match summary.state {
        GameFileStoreState::NotPrepared => "Not prepared",
        GameFileStoreState::Readable => "Readable",
        GameFileStoreState::Partial => "Partial · incomplete coverage",
        GameFileStoreState::Unavailable => "Unavailable",
    };
    let generations = format!(
        "{} scanned · {} readable · {} malformed · {} unavailable{}{}",
        summary.generations.scanned,
        summary.generations.present_unverified,
        summary.generations.malformed,
        summary.generations.unavailable,
        if summary.generations.limit_reached > 0 {
            format!(" · {} limit reached", summary.generations.limit_reached)
        } else {
            String::new()
        },
        if summary.generations.truncated {
            " · scan limited"
        } else {
            ""
        },
    );
    let receipts = format!(
        "{} scanned · {} readable · {} malformed · {} unavailable · {} missing generation · {} malformed generation · {} unavailable generation{}{}",
        summary.receipts.scanned,
        summary.receipts.present_unverified,
        summary.receipts.malformed,
        summary.receipts.unavailable,
        summary.receipts.missing_generation,
        summary.receipts.malformed_generation,
        summary.receipts.unavailable_generation,
        if summary.receipts.limit_reached > 0 {
            format!(" · {} limit reached", summary.receipts.limit_reached)
        } else {
            String::new()
        },
        if summary.receipts.truncated {
            " · scan limited"
        } else {
            ""
        },
    );
    let objects = format!(
        "{} referenced · {} unique · {} present (unverified) · {} missing · {} unavailable · {} deferred client JAR entries{}",
        summary.objects.referenced,
        summary.objects.unique,
        summary.objects.present_unverified,
        summary.objects.missing,
        summary.objects.unavailable,
        summary.objects.deferred,
        if summary.objects.truncated {
            " · scan limited"
        } else {
            ""
        },
    );
    let scan_limited = summary.generations.truncated
        || summary.receipts.truncated
        || summary.objects.truncated
        || summary.generations.limit_reached > 0
        || summary.receipts.limit_reached > 0;
    StorageSnapshotText {
        coverage,
        generations,
        receipts,
        objects,
        scan_limited,
    }
}

fn storage_snapshot(
    a11y: &accessibility::Accessibility,
    summary: &GameFileStoreSummary,
    p: Palette,
) -> accessibility::Semantic {
    let StorageSnapshotText {
        coverage,
        generations,
        receipts,
        objects,
        scan_limited,
    } = storage_snapshot_text(summary);
    let title = "Local game-file storage snapshot · unverified";
    let description = "Read-only snapshot from Check game-file storage. Presence is not a live or verified cache; payload bytes were not hashed.";
    let generations_name = format!("Generations: {generations}");
    let receipts_name = format!("Receipts: {receipts}");
    let objects_name = format!("Payload objects: {objects}");
    let mut panel = col()
        .w_full()
        .min_w_0()
        .pt_3()
        .gap_1()
        .child(a11y.text(
            div().text_sm().font_semibold().child(title),
            "storage-title",
            title,
            Role::Heading,
        ))
        .child(
            a11y.text(
                div()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(p.muted)
                    .child(description),
                "storage-description",
                description,
                Role::Label,
            ),
        )
        .child(a11y.group(
            detail_row("Coverage", coverage.to_owned(), p),
            "storage-coverage",
            format!("Coverage: {coverage}"),
            Role::Group,
        ));
    if summary.state == GameFileStoreState::NotPrepared {
        let message = "No app-owned game-file store was found for this library.";
        panel = panel.child(a11y.text(
            div().text_sm().text_color(p.muted).child(message),
            "storage-empty",
            message,
            Role::Status,
        ));
    }
    panel = panel
        .child(a11y.group(
            detail_row("Generations", generations, p),
            "storage-generations",
            generations_name,
            Role::Group,
        ))
        .child(a11y.group(
            detail_row("Receipts", receipts, p),
            "storage-receipts",
            receipts_name,
            Role::Group,
        ))
        .child(a11y.group(
            detail_row("Payload objects", objects, p),
            "storage-objects",
            objects_name,
            Role::Group,
        ));
    if scan_limited {
        let bounds = "A scan limit was reached; counts are lower bounds.";
        panel = panel.child(a11y.group(
            detail_row("Bounds", bounds.to_owned(), p),
            "storage-bounds",
            format!("Bounds: {bounds}"),
            Role::Group,
        ));
    }
    a11y.group(
        panel,
        "storage-summary",
        "Local game-file storage summary",
        Role::Group,
    )
}

fn detail_row(label: &'static str, status: String, p: Palette) -> gpui::Div {
    row()
        .min_h(px(34.))
        .gap_3()
        .py_1()
        .border_t_1()
        .border_color(p.stroke)
        .text_sm()
        .child(div().w(px(132.)).flex_none().font_semibold().child(label))
        .child(div().min_w_0().flex_1().text_color(p.muted).child(status))
}

fn fixture_status(item: &InstanceView) -> &'static str {
    if !item.healthy {
        return "Repair needed";
    }
    match item.phase {
        Phase::Idle => "Installed",
        Phase::Review => "Awaiting review",
        Phase::Interrupted => "Interrupted",
        Phase::Staged => "Awaiting activation",
    }
}

pub(super) fn matches_profile_query(profile: &Profile, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    if query.is_ascii() {
        if contains_ascii_icase(&profile.name, query)
            || contains_ascii_icase(profile.version.id(), query)
        {
            return true;
        }
        // The byte fast path cannot see Unicode case folding (for example
        // "İstanbul" lowercases to "i\u{307}stanbul"), so a miss may only
        // short-circuit when the name is ASCII too.
        if !query.contains(' ') && profile.name.is_ascii() {
            return false;
        }
    }
    format!("{} {}", profile.name, profile.version.id())
        .to_lowercase()
        .contains(query)
}

fn contains_ascii_icase(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|win| {
        win.iter()
            .zip(n)
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::{ServerAddress, VanillaVersion};
    use std::collections::HashSet;

    #[test]
    fn mod_inventory_reports_recorded_state_alongside_reconciliation() {
        for (state, issue) in [
            (ModState::Missing, "Missing file"),
            (ModState::Damaged, "Size changed"),
            (ModState::NameConflict, "Name conflict"),
            (ModState::UnsupportedKind, "Unsupported type"),
            (ModState::Interrupted, "Change interrupted"),
        ] {
            assert_eq!(
                mod_inventory_status(state, true),
                format!("Enabled, {issue}")
            );
            assert_eq!(
                mod_inventory_status(state, false),
                format!("Disabled, {issue}")
            );
        }
        assert_eq!(mod_inventory_status(ModState::Ready, true), "Enabled");
        assert_eq!(mod_inventory_status(ModState::Ready, false), "Disabled");
        assert_eq!(
            mod_inventory_status(ModState::Untracked, false),
            "Untracked file"
        );
    }

    fn summary(state: GameFileStoreState) -> GameFileStoreSummary {
        GameFileStoreSummary {
            state,
            generations: carbon_vanilla::StoreGenerationCounts::default(),
            receipts: carbon_vanilla::StoreReceiptCounts::default(),
            objects: carbon_vanilla::StoreObjectCounts::default(),
        }
    }

    #[test]
    fn storage_snapshot_wording_reports_scan_limits_not_listing_truncation() {
        let mut report = summary(GameFileStoreState::Readable);
        let text = storage_snapshot_text(&report);
        assert!(!text.scan_limited);
        assert!(!text.generations.contains("scan limited"));
        assert!(!text.generations.contains("listing truncated"));

        report.generations.truncated = true;
        let text = storage_snapshot_text(&report);
        assert!(text.scan_limited);
        assert!(text.generations.ends_with("scan limited"));
        assert!(!text.generations.contains("listing truncated"));

        report.generations.truncated = false;
        report.receipts.limit_reached = 1;
        let text = storage_snapshot_text(&report);
        assert!(text.scan_limited);
        assert!(text.receipts.contains("1 limit reached"));
        assert!(!text.receipts.contains("listing truncated"));

        report.receipts.limit_reached = 0;
        report.objects.truncated = true;
        let text = storage_snapshot_text(&report);
        assert!(text.scan_limited);
        assert!(text.objects.ends_with("scan limited"));
        assert!(!text.objects.contains("listing truncated"));
    }

    #[test]
    fn storage_snapshot_keeps_unavailable_coverage_distinct() {
        let text = storage_snapshot_text(&summary(GameFileStoreState::Unavailable));
        assert_eq!(text.coverage, "Unavailable");
        assert!(!text.scan_limited);
    }

    fn ranked() -> Vec<DetailAction> {
        vec![
            DetailAction::primary("play", "Play"),
            DetailAction::secondary("edit-profile", "Edit instance"),
            DetailAction::secondary("change-icon", "Change icon"),
            DetailAction::secondary("clone-profile", "Clone instance"),
            DetailAction::secondary("open-game-folder", "Open game folder"),
        ]
    }

    fn ids(actions: &[&DetailAction]) -> Vec<&'static str> {
        actions.iter().map(|action| action.id).collect()
    }

    #[test]
    fn inline_budget_follows_the_stage() {
        let actions = ranked();
        assert_eq!(
            ids(&inline_actions(LayoutStage::Wide, 1200., &actions).0),
            ["play", "edit-profile", "change-icon", "clone-profile"]
        );
        assert_eq!(
            ids(&inline_actions(LayoutStage::Standard, 772., &actions).0),
            ["play", "edit-profile", "change-icon"]
        );
        assert_eq!(
            ids(&inline_actions(LayoutStage::Compact, 506., &actions).0),
            ["play", "edit-profile"]
        );
        assert_eq!(
            ids(&inline_actions(LayoutStage::Single, 300., &actions).0),
            ["play", "edit-profile"]
        );
    }

    #[test]
    fn plan_stage_boundaries_keep_the_ranked_prefix() {
        let actions = ranked();
        for (width, expected) in [
            (506., vec!["play", "edit-profile"]),
            (736., vec!["play", "edit-profile"]),
            (846., vec!["play", "edit-profile"]),
            (1008., vec!["play", "edit-profile", "change-icon"]),
            (1086., vec!["play", "edit-profile", "change-icon"]),
            (
                1200.,
                vec!["play", "edit-profile", "change-icon", "clone-profile"],
            ),
            (
                1266.,
                vec!["play", "edit-profile", "change-icon", "clone-profile"],
            ),
        ] {
            let stage = layout_stage(width, 236.);
            assert_eq!(
                ids(&inline_actions(stage, width, &actions).0),
                expected,
                "width {width}"
            );
        }
    }

    #[test]
    fn overflow_preserves_rank_order_and_labels() {
        let actions = ranked();
        let (inline, overflow) = inline_actions(LayoutStage::Compact, 506., &actions);
        assert_eq!(ids(&inline), ["play", "edit-profile"]);
        assert_eq!(
            ids(&overflow),
            ["change-icon", "clone-profile", "open-game-folder"]
        );
        assert_eq!(
            overflow
                .iter()
                .map(|action| action.label.as_ref())
                .collect::<Vec<_>>(),
            ["Change icon", "Clone instance", "Open game folder"]
        );
        // The popup keeps the whole label; nothing is shortened for the row.
        assert_eq!(overflow[2].label.as_ref(), "Open game folder");
    }

    #[test]
    fn disabled_reason_stays_with_its_command_in_overflow() {
        let actions = vec![
            DetailAction::primary("edit-profile", "Edit instance"),
            DetailAction::secondary("change-icon", "Change icon"),
            DetailAction::secondary("clone-profile", "Clone instance")
                .disabled_if(true, "Wait for the current task to finish."),
        ];
        let (inline, overflow) = inline_actions(LayoutStage::Single, 300., &actions);
        assert_eq!(ids(&inline), ["edit-profile", "change-icon"]);
        assert_eq!(ids(&overflow), ["clone-profile"]);
        assert!(overflow[0].is_disabled());
        assert_eq!(
            overflow[0].disabled_reason.as_ref().map(AsRef::as_ref),
            Some("Wait for the current task to finish.")
        );
        assert_eq!(overflow[0].label.as_ref(), "Clone instance");
    }

    #[test]
    fn primary_commands_never_move_into_overflow() {
        let actions = vec![
            DetailAction::secondary("change-icon", "Change icon"),
            DetailAction::primary("edit-profile", "Edit instance"),
            DetailAction::secondary("clone-profile", "Clone instance"),
        ];
        let (inline, overflow) = inline_actions(LayoutStage::Single, 120., &actions);
        assert!(
            inline
                .iter()
                .any(|action| action.id == "edit-profile" && action.primary)
        );
        assert_eq!(ids(&overflow), ["clone-profile"]);
    }

    #[test]
    fn launch_targets_stay_out_of_direct_server_details() {
        assert!(launch_targets_actions(true, false, None).is_empty());
    }

    #[test]
    fn launch_targets_remain_available_without_a_play_guard() {
        let targets = launch_targets_actions(false, false, None);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id, "launch-targets");
        assert_eq!(targets[0].label.as_ref(), "Targets…");
        assert!(!targets[0].primary);
        assert!(!targets[0].is_disabled());
    }

    #[test]
    fn launch_targets_explain_when_a_dialog_owns_the_screen() {
        let targets = launch_targets_actions(false, true, None);
        assert_eq!(targets.len(), 1);
        assert!(targets[0].is_disabled());
        assert_eq!(
            targets[0].disabled_reason.as_ref().map(AsRef::as_ref),
            Some("Close the open dialog first.")
        );
    }

    #[test]
    fn launch_targets_carry_the_profile_issue_reason() {
        let targets =
            launch_targets_actions(false, false, Some("The backing instance needs review."));
        assert_eq!(targets.len(), 1);
        assert!(targets[0].is_disabled());
        assert_eq!(
            targets[0].disabled_reason.as_ref().map(AsRef::as_ref),
            Some("The backing instance needs review.")
        );
    }

    fn profile(name: &str, version: VanillaVersion) -> Profile {
        Profile {
            icon_id: None,
            imported_pack: None,
            server_address: None,
            id: Uuid::new_v4(),
            name: name.to_owned(),
            version,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    fn fixture(phase: Phase, healthy: bool) -> InstanceView {
        InstanceView {
            id: InstanceId::Sample,
            name: "Forest sample",
            generation: Generation::A,
            phase,
            healthy,
            setting: 0,
            save_revision: 0,
            review: None,
        }
    }

    #[test]
    fn every_fixture_phase_has_one_distinct_player_facing_status() {
        let healthy = [
            (Phase::Idle, "Installed"),
            (Phase::Review, "Awaiting review"),
            (Phase::Interrupted, "Interrupted"),
            (Phase::Staged, "Awaiting activation"),
        ];
        let mut seen = HashSet::new();
        for (phase, expected) in healthy {
            let status = fixture_status(&fixture(phase, true));
            assert_eq!(status, expected, "{phase:?}");
            assert!(seen.insert(status), "{status} is shared by two phases");
        }
        assert_eq!(seen.len(), healthy.len());
        // An unhealthy fixture reports repair before any phase-specific status,
        // so the rail and the detail can never present it as usable.
        for (phase, _) in healthy {
            assert_eq!(fixture_status(&fixture(phase, false)), "Repair needed");
        }
    }

    #[test]
    fn an_empty_query_keeps_every_instance_row_listed() {
        for name in ["Dream", "Hardcore 2025", "Café", "İstanbul"] {
            let instance = profile(name, VanillaVersion::Release26_3);
            assert!(
                matches_profile_query(&instance, ""),
                "{name} must stay listed"
            );
        }
    }

    #[test]
    fn instance_search_matches_the_name_and_version_without_dropping_the_row() {
        let instance = profile("Dream", VanillaVersion::Release1_21_1);
        for query in [
            "dream",
            "drea",
            "eam",
            "1.21.1",
            "1.21",
            "dream 1.21",
            "eam 1.21",
        ] {
            assert!(matches_profile_query(&instance, query), "{query}");
            // The predicate is a pure filter, so asking twice cannot flip the row.
            let first = matches_profile_query(&instance, query);
            let second = matches_profile_query(&instance, query);
            assert_eq!(first, second, "{query}");
        }
        for query in ["nightmare", "1.20.1", "zzz", "dream 1.20"] {
            assert!(!matches_profile_query(&instance, query), "{query}");
        }
    }

    #[test]
    fn ascii_search_agrees_with_the_full_lowercase_rule() {
        let names = ["Dream", "Hardcore 2025", "Test-Instance", "Alpha", "A"];
        let queries = [
            "",
            "d",
            "dream",
            "26.3",
            "26",
            "6.",
            "hardcore 2",
            "e 2",
            "instance",
            "test-instance",
            "t-i",
            "zzz",
            "alpha 24w",
            "a 2",
            "-",
            " ",
        ];
        for name in names {
            let instance = profile(name, VanillaVersion::Snapshot24w14a);
            let joined = format!("{} {}", instance.name, instance.version.id()).to_lowercase();
            for query in queries {
                // The ASCII byte fast path must preserve the general substring
                // rule, including queries that span the name/version boundary.
                assert_eq!(
                    matches_profile_query(&instance, query),
                    joined.contains(query),
                    "profile {name:?}, query {query:?}"
                );
            }
        }
    }

    #[test]
    fn unicode_names_fall_back_to_full_case_folding() {
        // "İ" lowercases to "i\u{307}" and is invisible to the byte fast path;
        // a fast-path miss must not hide a real Unicode match.
        let instance = profile("İstanbul", VanillaVersion::Release26_3);
        assert!(matches_profile_query(&instance, "i"));
        assert!(matches_profile_query(&instance, "i\u{307}stanbul"));
        assert!(matches_profile_query(&instance, "stanbul"));
        assert!(!matches_profile_query(&instance, "ankara"));
    }

    #[test]
    fn narrowing_a_search_never_adds_rows() {
        let profiles = [
            profile("Dream", VanillaVersion::Release26_3),
            profile("Dream Hardcore", VanillaVersion::Release1_20_4),
            profile("Café", VanillaVersion::Release1_21_1),
            profile("İstanbul", VanillaVersion::Snapshot24w14a),
        ];
        let queries = [
            "d", "dr", "dream", "eam", "26", "26.3", "1.20", "caf", "i", "i\u{307}", "stanbul",
            " 2", "m 2",
        ];
        for wider in queries {
            for narrower in queries {
                if !wider.contains(narrower) {
                    continue;
                }
                for candidate in &profiles {
                    if matches_profile_query(candidate, wider) {
                        assert!(
                            matches_profile_query(candidate, narrower),
                            "{:?} matched {wider:?} but not the narrower {narrower:?}",
                            candidate.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn library_row_ids_stay_stable_and_distinct_per_member() {
        let instance = Uuid::new_v4();
        let other = Uuid::new_v4();
        let first = FolderMember::World {
            instance,
            directory: "World".to_owned(),
        };
        let second = FolderMember::World {
            instance,
            directory: "World copy".to_owned(),
        };
        let local = FolderMember::Instance { id: instance };
        let copy = first.clone();
        assert_eq!(member_key_id(&first), member_key_id(&copy));
        let ids: HashSet<String> = [&first, &second, &local]
            .into_iter()
            .map(member_key_id)
            .collect();
        assert_eq!(ids.len(), 3);
        assert_ne!(
            member_key_id(&FolderMember::Instance { id: other }),
            member_key_id(&local)
        );
        // A world row never reuses its backing instance's row id, and changing
        // the save directory is a different world even within one instance.
        assert!(member_key_id(&local).starts_with("instance-"));
        assert!(member_key_id(&first).starts_with("world-"));
        assert_ne!(member_key_id(&first), member_key_id(&second));
    }

    #[test]
    fn folder_heading_ids_stay_stable_and_distinct_per_folder() {
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let key = FolderKey::Folder(first);
        let again = key;
        assert_eq!(folder_key_id(key), first.to_string());
        assert_eq!(folder_key_id(key), folder_key_id(again));
        assert_ne!(
            folder_key_id(FolderKey::Folder(first)),
            folder_key_id(FolderKey::Folder(second))
        );
        assert_eq!(folder_key_id(FolderKey::Ungrouped), "ungrouped");
        assert_ne!(
            folder_key_id(FolderKey::Ungrouped),
            folder_key_id(FolderKey::Folder(first))
        );
    }

    #[test]
    fn library_status_label_covers_empty_loading_and_search_states() {
        // Loading outranks a query: matches cannot be judged before the scan ends.
        assert_eq!(
            library_status_label(LibraryMode::Worlds, true, ""),
            "Reading local worlds…"
        );
        assert_eq!(
            library_status_label(LibraryMode::Worlds, true, "forge"),
            "Reading local worlds…"
        );
        assert_eq!(
            library_status_label(LibraryMode::Worlds, false, ""),
            "No local worlds"
        );
        assert_eq!(
            library_status_label(LibraryMode::Worlds, false, "survival"),
            "No matching worlds"
        );
        assert_eq!(
            library_status_label(LibraryMode::Instances, false, ""),
            "No instances"
        );
        assert_eq!(
            library_status_label(LibraryMode::Instances, false, "forge"),
            "No matching instances"
        );
        // A whitespace-only query is browsing, matching the grouping rule.
        assert_eq!(
            library_status_label(LibraryMode::Instances, false, "  "),
            "No instances"
        );
    }

    fn section(key: FolderKey, expanded: bool, members: usize) -> Section {
        Section {
            key,
            label: "Section".to_owned(),
            collapsed: !expanded,
            expanded,
            items: Vec::new(),
            references: Vec::new(),
            members,
        }
    }

    #[test]
    fn a_search_owns_the_empty_status_and_only_ungrouped_is_live() {
        let ungrouped = section(FolderKey::Ungrouped, true, 0);
        let folder = section(FolderKey::Folder(Uuid::new_v4()), true, 0);
        assert_eq!(
            section_empty_row(
                &ungrouped,
                false,
                LibraryMode::Instances,
                false,
                true,
                "No instances"
            ),
            Some(("No instances", Role::Status))
        );
        assert_eq!(
            section_empty_row(
                &folder,
                false,
                LibraryMode::Instances,
                false,
                true,
                "No instances"
            ),
            Some(("Empty folder", Role::Label))
        );
        // One trailing search status replaces every per-section empty row.
        assert_eq!(
            section_empty_row(
                &ungrouped,
                true,
                LibraryMode::Instances,
                false,
                true,
                "No matching instances"
            ),
            None
        );
        assert_eq!(
            section_empty_row(
                &folder,
                true,
                LibraryMode::Instances,
                false,
                true,
                "No matching instances"
            ),
            None
        );
        // A loading scan owns the trailing status too.
        assert_eq!(
            section_empty_row(
                &ungrouped,
                false,
                LibraryMode::Worlds,
                true,
                true,
                "Reading local worlds…"
            ),
            None
        );
        // A collapsed or populated section paints no empty row either way.
        assert_eq!(
            section_empty_row(
                &section(FolderKey::Ungrouped, false, 0),
                false,
                LibraryMode::Instances,
                false,
                true,
                "No instances"
            ),
            None
        );
        assert_eq!(
            section_empty_row(
                &section(FolderKey::Ungrouped, true, 2),
                false,
                LibraryMode::Instances,
                false,
                true,
                "No instances"
            ),
            None
        );
    }

    #[test]
    fn an_ungrouped_row_is_silent_when_every_item_is_filed_elsewhere() {
        let ungrouped = section(FolderKey::Ungrouped, true, 0);
        // A folder still lists the items, so the global empty state is false.
        assert_eq!(
            section_empty_row(
                &ungrouped,
                false,
                LibraryMode::Instances,
                false,
                false,
                "No instances"
            ),
            None
        );
        // Only a truly empty library announces the empty state.
        assert_eq!(
            section_empty_row(
                &ungrouped,
                false,
                LibraryMode::Instances,
                false,
                true,
                "No instances"
            ),
            Some(("No instances", Role::Status))
        );
    }

    #[test]
    fn a_search_keeps_one_no_match_status_when_every_item_is_filed() {
        // The duplicate-row regression #333 fixed needs an empty ungrouped
        // section while a search is active: the per-section empty row and the
        // trailing rail status would both announce "No matching instances".
        // The UIA fixture lists 100 unfiled instances, so it cannot reach that
        // state; pin it here with the synthetic section instead.
        let ungrouped = section(FolderKey::Ungrouped, true, 0);
        let label = "No matching instances";
        let row = section_empty_row(&ungrouped, true, LibraryMode::Instances, false, true, label);
        let rail = library_rail_status(LibraryMode::Instances, false, true, true, label);
        assert_eq!(row, None);
        assert_eq!(rail, Some(("library-no-matches", label)));
        let statuses = row
            .into_iter()
            .filter(|(_, role)| *role == Role::Status)
            .count()
            + usize::from(rail.is_some());
        assert_eq!(statuses, 1);
    }

    #[test]
    fn loading_owns_the_trailing_status_over_stale_search_matches() {
        // Loading outranks a query even when the previous snapshot still matches.
        assert_eq!(
            library_rail_status(
                LibraryMode::Worlds,
                true,
                true,
                false,
                "Reading local worlds…"
            ),
            Some(("library-loading", "Reading local worlds…"))
        );
        assert_eq!(
            library_rail_status(
                LibraryMode::Worlds,
                true,
                true,
                true,
                "Reading local worlds…"
            ),
            Some(("library-loading", "Reading local worlds…"))
        );
        // The search no-match status paints only when nothing matches.
        assert_eq!(
            library_rail_status(
                LibraryMode::Instances,
                false,
                true,
                true,
                "No matching instances"
            ),
            Some(("library-no-matches", "No matching instances"))
        );
        assert_eq!(
            library_rail_status(
                LibraryMode::Instances,
                false,
                true,
                false,
                "No matching instances"
            ),
            None
        );
        // Browsing paints no trailing status; the ungrouped row owns the empty state.
        assert_eq!(
            library_rail_status(LibraryMode::Worlds, false, false, true, "No local worlds"),
            None
        );
    }

    #[test]
    fn a_worlds_scan_keeps_the_instances_empty_status() {
        let ungrouped = section(FolderKey::Ungrouped, true, 0);
        // A Worlds scan has no loading status while the rail shows Instances.
        assert_eq!(
            library_rail_status(LibraryMode::Instances, true, false, true, "No instances"),
            None
        );
        // So it must not silence the Instances ungrouped empty row either.
        assert_eq!(
            section_empty_row(
                &ungrouped,
                false,
                LibraryMode::Instances,
                true,
                true,
                "No instances"
            ),
            Some(("No instances", Role::Status))
        );
        // The same scan still owns the row while the rail shows Worlds.
        assert_eq!(
            section_empty_row(
                &ungrouped,
                false,
                LibraryMode::Worlds,
                true,
                true,
                "Reading local worlds…"
            ),
            None
        );
    }

    #[test]
    fn each_workspace_tab_owns_one_focus_slot() {
        let tabs = [Tab::Overview, Tab::Settings, Tab::Storage];
        let mut seen = HashSet::new();
        for tab in tabs {
            let index = tab.index();
            // `view.rs` indexes `tab_focus` with this value, which has one slot
            // per tab; an alias or out-of-bounds index would move focus wrongly.
            assert!(index < tabs.len(), "{tab:?}");
            assert!(seen.insert(index), "{tab:?} shares a focus slot");
        }
        assert_eq!(seen.len(), tabs.len());
    }

    #[test]
    fn the_primary_action_follows_the_instance_kind() {
        let local = profile("Dream", VanillaVersion::Release26_3);
        assert_eq!(Launcher::primary_label(&local), "Play");
        let mut server = profile("Public", VanillaVersion::Release26_3);
        server.server_address = Some(ServerAddress::parse("play.example.net").unwrap());
        assert_eq!(Launcher::primary_label(&server), "Review join");
    }

    #[test]
    fn the_library_mode_preference_survives_a_restart_and_reports_a_corrupt_file() {
        let root = tempfile::tempdir().unwrap();
        // A fresh root opens world-first: `Launcher::new` only falls back to the
        // default when no preference was stored.
        assert_eq!(
            carbon_profiles::library_mode(root.path()).unwrap(),
            LibraryMode::Worlds
        );
        assert_eq!(
            carbon_profiles::set_library_mode(root.path(), LibraryMode::Instances).unwrap(),
            LibraryMode::Instances
        );
        // A new launcher reads the saved mode back instead of resetting the view.
        assert_eq!(
            carbon_profiles::library_mode(root.path()).unwrap(),
            LibraryMode::Instances
        );

        // An unreadable preference is reported for the view's banner, preserved
        // on disk, and falls back to the same in-session default.
        let path = root.path().join("personal").join("library-mode.json");
        std::fs::write(&path, b"not a mode").unwrap();
        let issue = carbon_profiles::library_mode(root.path()).unwrap_err();
        assert!(!issue.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), b"not a mode");
        assert_eq!(
            carbon_profiles::library_mode(root.path()).unwrap_or_default(),
            LibraryMode::Worlds
        );
    }

    #[test]
    fn byte_search_matches_only_complete_ascii_needle_windows() {
        assert!(contains_ascii_icase("Dream", ""));
        assert!(contains_ascii_icase("Dream", "d"));
        assert!(contains_ascii_icase("Dream", "rea"));
        assert!(contains_ascii_icase("Dream", "eam"));
        assert!(!contains_ascii_icase("Dream", "dreams"));
        // A non-ASCII byte must never satisfy an ASCII needle byte.
        assert!(!contains_ascii_icase("Café", "fe"));
        for haystack in ["Dream", "Hardcore 2025", "Test-Instance"] {
            for needle in ["d", "dream", "e 2", "instance", "-", "2025", "zzz"] {
                assert_eq!(
                    contains_ascii_icase(haystack, needle),
                    haystack.to_lowercase().contains(needle),
                    "{haystack:?}, {needle:?}"
                );
            }
        }
    }
}
