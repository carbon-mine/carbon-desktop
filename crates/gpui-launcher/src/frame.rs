/* SPDX-License-Identifier: MPL-2.0 */
//! The single top window frame shared by Home and Library (CDESK-113 Slice 1).
//!
//! Slice 1 only consolidates the launcher's own chrome. Native window
//! decorations, window metrics, the native menu and every data, account,
//! storage and launch path stay untouched. `FrameMode::Drawn` is reserved for
//! the later caption slices and is not constructed here.
//!
//! Layout intent: exactly one row at every width. Labels and the activity pill
//! drop as the window narrows; controls never do, and the row never wraps.

use super::view::row;
use super::*;
use accesskit::Role;
use gpui::{AnyElement, Rgba, SharedString, div, px};
use gpui_component::{StyledExt, button::Button};
use icons::Icon;
use theme::{Palette, Partition, compact_action};

/// At or above this logical width the frame shows every label and the account name.
pub(super) const WIDE_MIN_WIDTH: f32 = 1040.;
/// Below this logical width the frame keeps every control but drops labels.
pub(super) const NARROW_MIN_WIDTH: f32 = 560.;
/// Narrowest logical width the slot plan is verified against (DEV-PLAN 7.1).
#[cfg(test)]
const MIN_SUPPORTED_WIDTH: f32 = 400.;

/// How the window decorations are owned. Slice 1 ships native decorations on
/// every platform; the drawn caption is a later, opt-in slice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FrameMode {
    #[default]
    Native,
    #[allow(
        dead_code,
        reason = "reserved for the drawn-caption slices (CDESK-113 S3-S5); Slice 1 ships Native"
    )]
    Drawn,
}

impl FrameMode {
    fn role(self) -> Role {
        match self {
            Self::Native => Role::Toolbar,
            Self::Drawn => Role::TitleBar,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FrameBreakpoint {
    Wide,
    Medium,
    Narrow,
}

impl FrameBreakpoint {
    pub(super) fn from_width(width: f32) -> Self {
        if width >= WIDE_MIN_WIDTH {
            Self::Wide
        } else if width >= NARROW_MIN_WIDTH {
            Self::Medium
        } else {
            Self::Narrow
        }
    }
}

pub(super) fn frame_height(breakpoint: FrameBreakpoint) -> f32 {
    match breakpoint {
        FrameBreakpoint::Wide | FrameBreakpoint::Medium => 40.,
        FrameBreakpoint::Narrow => 36.,
    }
}

/// Which optional labels, pills and text a breakpoint keeps. A control is only
/// removed from the row when it moves behind the overflow, which this slice
/// does not add, so `false` here always means "labels only".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FrameSlots {
    context_label: bool,
    tab_labels: bool,
    back_label: bool,
    find_label: bool,
    new_label: bool,
    account_label: bool,
    account_name: bool,
    settings_label: bool,
    activity: bool,
}

impl FrameSlots {
    fn for_breakpoint(breakpoint: FrameBreakpoint) -> Self {
        match breakpoint {
            FrameBreakpoint::Wide => Self {
                context_label: true,
                tab_labels: true,
                back_label: true,
                find_label: true,
                new_label: true,
                account_label: true,
                account_name: true,
                settings_label: true,
                activity: true,
            },
            FrameBreakpoint::Medium => Self {
                context_label: false,
                tab_labels: true,
                back_label: false,
                find_label: true,
                new_label: false,
                account_label: false,
                account_name: false,
                settings_label: true,
                activity: true,
            },
            FrameBreakpoint::Narrow => Self {
                context_label: false,
                tab_labels: false,
                back_label: false,
                find_label: true,
                new_label: false,
                account_label: false,
                account_name: false,
                settings_label: true,
                activity: false,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FramePlan {
    breakpoint: FrameBreakpoint,
    slots: FrameSlots,
    height: f32,
    mode: FrameMode,
}

impl FramePlan {
    fn for_width(width: f32) -> Self {
        let breakpoint = FrameBreakpoint::from_width(width);
        Self {
            breakpoint,
            slots: FrameSlots::for_breakpoint(breakpoint),
            height: frame_height(breakpoint),
            mode: FrameMode::default(),
        }
    }

    fn gap(self) -> f32 {
        match self.breakpoint {
            FrameBreakpoint::Wide => 8.,
            FrameBreakpoint::Medium | FrameBreakpoint::Narrow => 4.,
        }
    }

    fn is_wide(self) -> bool {
        self.breakpoint == FrameBreakpoint::Wide
    }

    fn padding(self) -> f32 {
        match self.breakpoint {
            FrameBreakpoint::Wide => 12.,
            FrameBreakpoint::Medium | FrameBreakpoint::Narrow => 8.,
        }
    }

    /// Intrinsic width of one painted row, used by the no-wrap unit tests. These
    /// are conservative estimates of the real controls, not a layout authority:
    /// the row itself is ordinary flex and never sets a wrap.
    #[cfg(test)]
    fn required_width(self) -> f32 {
        const BRAND: f32 = 24.;
        const CONTEXT: f32 = 56.;
        const DIVIDER: f32 = 1.;
        const TILE: f32 = 32.;
        const TAB: f32 = 76.;
        const BACK_LABEL: f32 = 52.;
        const FIND_LABEL: f32 = 46.;
        const NEW_LABEL: f32 = 108.;
        const ACCOUNT_LABEL: f32 = 88.;
        const ACCOUNT_NAME: f32 = 155.;
        const SETTINGS_LABEL: f32 = 92.;
        const SETTINGS_LABEL_SHORT: f32 = 76.;
        const ACTIVITY_WIDE: f32 = 120.;
        const ACTIVITY_MEDIUM: f32 = 84.;

        let slot = |labelled: bool, width: f32| if labelled { width } else { TILE };
        let mut width = 2. * self.padding();
        let mut items = 0.;
        width += BRAND;
        items += 1.;
        // Back is budgeted even without history: it can appear at any width.
        width += slot(self.slots.back_label, BACK_LABEL);
        items += 1.;
        if self.slots.context_label {
            width += CONTEXT;
            items += 1.;
        }
        width += if self.slots.tab_labels {
            2. * TAB + 4.
        } else {
            2. * TILE + 4.
        };
        items += 1.;
        width += DIVIDER;
        items += 1.;
        width += slot(self.slots.find_label, FIND_LABEL);
        items += 1.;
        width += slot(self.slots.new_label, NEW_LABEL);
        items += 1.;
        if self.slots.activity {
            width += match self.breakpoint {
                FrameBreakpoint::Wide => ACTIVITY_WIDE,
                FrameBreakpoint::Medium | FrameBreakpoint::Narrow => ACTIVITY_MEDIUM,
            };
            items += 1.;
        }
        if self.slots.account_name {
            width += ACCOUNT_NAME;
            items += 1.;
        }
        width += slot(self.slots.account_label, ACCOUNT_LABEL);
        items += 1.;
        width += slot(
            self.slots.settings_label,
            if self.is_wide() {
                SETTINGS_LABEL
            } else {
                SETTINGS_LABEL_SHORT
            },
        );
        items += 1.;
        #[cfg(target_os = "linux")]
        {
            width += 2. * FIND_LABEL;
            items += 2.;
        }
        width + self.gap() * (items - 1.)
    }
}

/// The row's fill, rim and ink. Home keeps the hero glass so the frame reads as
/// part of the scenery; Library keeps the solid workspace surface. Both keep the
/// same slot order and height, so switching surfaces cannot move a control.
#[derive(Clone, Copy)]
struct FrameShell {
    fill: Rgba,
    stroke: Rgba,
    divider: Rgba,
    ink: Rgba,
    muted: Rgba,
    /// The brand mark is a light-ink asset on dark bands.
    light_ink: bool,
    glass: bool,
}

impl FrameShell {
    fn for_surface(surface: Surface, p: Palette) -> Self {
        match surface {
            Surface::Library => Self {
                fill: p.surface,
                stroke: p.stroke,
                divider: p.stroke,
                ink: p.ink,
                muted: p.muted,
                light_ink: p.dark,
                glass: false,
            },
            Surface::Home => {
                let (fill, stroke, divider) = home::frame_glass();
                Self {
                    fill,
                    stroke,
                    divider,
                    ink: home::glass_ink(),
                    muted: home::glass_ink_disabled(),
                    light_ink: true,
                    glass: true,
                }
            }
        }
    }

    fn ink(self, disabled: bool) -> Rgba {
        if disabled { self.muted } else { self.ink }
    }

    fn button(
        self,
        p: Palette,
        id: impl Into<gpui::ElementId>,
        selected: bool,
        disabled: bool,
        cx: &App,
    ) -> Button {
        if self.glass {
            return home::home_pill_button(id, selected, disabled, cx);
        }
        let treatment = if selected {
            Partition::Selected
        } else {
            Partition::Neutral
        };
        compact_action(id, p, treatment, disabled, cx)
    }
}

impl Launcher {
    /// The one frame row. Rendered above the body for both surfaces.
    pub(super) fn top_frame(
        &self,
        p: Palette,
        activity: Option<SharedString>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let plan = FramePlan::for_width(f32::from(window.viewport_size().width));
        let chrome = FrameShell::for_surface(self.surface, p);
        let busy = self.popup.is_some() || self.picker_open;
        let surface_name = match self.surface {
            Surface::Home => "Home",
            Surface::Library => "Library",
        };
        let mut bar = row()
            .flex_none()
            .w_full()
            .h(px(plan.height))
            .gap(px(plan.gap()))
            .px(px(plan.padding()))
            .bg(chrome.fill)
            .border_b_1()
            .border_color(chrome.stroke)
            .overflow_hidden();
        if !self.history.is_empty() {
            bar = bar.child(self.frame_action(
                chrome,
                p,
                "frame-back",
                "Back",
                "Back",
                None,
                Some("‹"),
                plan.slots.back_label,
                busy,
                cx,
                |this, win, cx| {
                    if !this.history_back(win, cx) {
                        this.root_focus.focus(win);
                    }
                },
            ));
        }
        bar = bar.child(
            div()
                .flex_none()
                .child(icons::brand_mark(chrome.light_ink, px(24.))),
        );
        if plan.slots.context_label {
            bar = bar.child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(chrome.ink(false))
                        .child(surface_name),
                    "frame-context",
                    surface_name,
                    Role::Label,
                ),
            );
        }
        bar = bar
            .child(self.frame_tabs(chrome, p, plan, cx))
            .child(div().flex_none().w(px(1.)).h(px(20.)).bg(chrome.divider))
            .child(div().flex_1().min_w(px(0.)));
        bar = bar
            .child(self.frame_action(
                chrome,
                p,
                "find",
                "Find",
                "Find",
                None,
                None,
                plan.slots.find_label,
                busy,
                cx,
                |this, win, cx| this.find(win, cx),
            ))
            .child(self.frame_action(
                chrome,
                p,
                "new",
                "New instance",
                "New instance",
                Some(Icon::Add),
                None,
                plan.slots.new_label,
                self.busy(),
                cx,
                |this, win, cx| this.editor(popup::Mode::Create, win, cx),
            ));
        if plan.slots.activity
            && let Some(activity) = activity
        {
            bar = bar.child(self.frame_activity(chrome, p, plan, activity, busy, cx));
        }
        if plan.slots.account_name
            && let Some(name) = self
                .account
                .read(cx)
                .active_account()
                .map(|active| active.name.clone())
        {
            bar = bar.child(
                self.accessibility.text(
                    div()
                        .max_w(px(155.))
                        .truncate()
                        .text_sm()
                        .text_color(chrome.muted)
                        .child(name.clone()),
                    "active-account-name",
                    name,
                    Role::Label,
                ),
            );
        }
        bar = bar
            .child(self.frame_action(
                chrome,
                p,
                "microsoft-account",
                self.account.read(cx).toolbar_label(),
                self.account.read(cx).toolbar_label(),
                Some(Icon::Account),
                None,
                plan.slots.account_label,
                busy,
                cx,
                |this, win, cx| this.open_account(win, cx),
            ))
            .child(self.frame_action(
                chrome,
                p,
                "app-settings",
                "App settings",
                if plan.is_wide() {
                    "App settings"
                } else {
                    "Settings"
                },
                None,
                None,
                plan.slots.settings_label,
                busy,
                cx,
                |this, win, cx| this.open_settings(win, cx),
            ));
        #[cfg(target_os = "linux")]
        {
            bar = bar
                .child(self.frame_action(
                    chrome,
                    p,
                    "file-menu",
                    "File",
                    "File",
                    None,
                    None,
                    true,
                    busy,
                    cx,
                    |this, win, cx| this.open_shell_menu(shell::Page::File, win, cx),
                ))
                .child(self.frame_action(
                    chrome,
                    p,
                    "view-menu",
                    "View",
                    "View",
                    None,
                    None,
                    true,
                    busy,
                    cx,
                    |this, win, cx| this.open_shell_menu(shell::Page::View, win, cx),
                ));
        }
        self.accessibility
            .group(bar, "top-frame", "Window", plan.mode.role())
            .into_any_element()
    }

    fn frame_tabs(
        &self,
        chrome: FrameShell,
        p: Palette,
        plan: FramePlan,
        cx: &Context<Self>,
    ) -> AnyElement {
        row()
            .gap_1()
            .child(self.frame_tab(
                chrome,
                p,
                Surface::Home,
                "Home",
                "H",
                plan.slots.tab_labels,
                cx,
            ))
            .child(self.frame_tab(
                chrome,
                p,
                Surface::Library,
                "Library",
                "L",
                plan.slots.tab_labels,
                cx,
            ))
            .into_any_element()
    }

    /// The Home/Library switcher. Below 560 the tiles keep their accessible names
    /// and selection state and show a monogram; the icon set has no surface
    /// pictograms and this slice does not add binary assets.
    #[expect(
        clippy::too_many_arguments,
        reason = "A tab binds destination, label, monogram, surface styling and width."
    )]
    fn frame_tab(
        &self,
        chrome: FrameShell,
        p: Palette,
        surface: Surface,
        name: &'static str,
        mark: &'static str,
        show_label: bool,
        cx: &Context<Self>,
    ) -> accessibility::Semantic {
        let selected = self.surface == surface;
        let busy = self.popup.is_some() || self.picker_open;
        let id = SharedString::from(format!("surface-{name}"));
        // The Home pill sets its own foreground per state (selected chips are
        // dark ink on a light chip); overriding it here painted a near-white
        // glyph on the selected chip. Library's compact_action relies on the
        // palette ink, so only that surface sets the label colour.
        let mut label = div().child(if show_label { name } else { mark });
        if !chrome.glass {
            label = label.text_color(chrome.ink(busy));
        }
        let button = chrome
            .button(p, id.clone(), selected, busy, cx)
            .min_w(px(if show_label { 72. } else { 32. }))
            .justify_center()
            .child(label);
        self.control(
            button,
            id,
            name,
            Role::Tab,
            busy,
            Some(selected),
            cx,
            move |this, window, cx| {
                let origin = SharedString::from(format!("surface-{name}"));
                this.show_surface_from(surface, Some(origin.clone().into()), window, cx);
                this.accessibility.focus_button_after_paint(origin);
            },
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "A frame control binds identity, label, icon, availability and one action."
    )]
    fn frame_action<F>(
        &self,
        chrome: FrameShell,
        p: Palette,
        id: &'static str,
        label: &'static str,
        text: &'static str,
        icon: Option<Icon>,
        glyph: Option<&'static str>,
        show_label: bool,
        disabled: bool,
        cx: &Context<Self>,
        action: F,
    ) -> accessibility::Semantic
    where
        F: Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    {
        let ink = chrome.ink(disabled);
        let mut content = row().gap_1().text_color(ink);
        if let Some(icon) = icon {
            content = content.child(icon.render(px(14.), ink));
        }
        if show_label {
            content = content.child(text);
        } else if let Some(glyph) = glyph {
            content = content.child(glyph);
        }
        let mut button = chrome.button(p, id, false, disabled, cx).child(content);
        if !show_label {
            button = button.min_w(px(32.)).justify_center();
        }
        self.control(button, id, label, Role::Button, disabled, None, cx, action)
    }

    /// Activity is visible only while work runs, and only where the row has room.
    /// The Activity footer keeps the same status at every width.
    fn frame_activity(
        &self,
        chrome: FrameShell,
        p: Palette,
        plan: FramePlan,
        activity: SharedString,
        disabled: bool,
        cx: &Context<Self>,
    ) -> accessibility::Semantic {
        let ink = chrome.ink(disabled);
        let max_w = match plan.breakpoint {
            FrameBreakpoint::Wide => 120.,
            FrameBreakpoint::Medium | FrameBreakpoint::Narrow => 84.,
        };
        let button = chrome
            .button(p, "frame-activity", false, disabled, cx)
            .child(
                div()
                    .max_w(px(max_w))
                    .truncate()
                    .text_sm()
                    .text_color(ink)
                    .child(activity),
            );
        self.control(
            button,
            "frame-activity",
            "Activity",
            Role::Button,
            disabled,
            None,
            cx,
            |this, window, _| this.activity_focus.focus(window),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_starts_at_1040_logical_px() {
        assert_eq!(FrameBreakpoint::from_width(1039.), FrameBreakpoint::Medium);
        assert_eq!(FrameBreakpoint::from_width(1040.), FrameBreakpoint::Wide);
        assert_eq!(FrameBreakpoint::from_width(1600.), FrameBreakpoint::Wide);
    }

    #[test]
    fn narrow_starts_below_560_logical_px() {
        assert_eq!(FrameBreakpoint::from_width(560.), FrameBreakpoint::Medium);
        assert_eq!(FrameBreakpoint::from_width(559.), FrameBreakpoint::Narrow);
        assert_eq!(FrameBreakpoint::from_width(400.), FrameBreakpoint::Narrow);
    }

    #[test]
    fn row_height_is_forty_then_thirty_six() {
        assert_eq!(frame_height(FrameBreakpoint::Wide), 40.);
        assert_eq!(frame_height(FrameBreakpoint::Medium), 40.);
        assert_eq!(frame_height(FrameBreakpoint::Narrow), 36.);
    }

    #[test]
    fn the_slot_plan_never_needs_more_room_than_the_window_gives_it() {
        for (width, breakpoint) in [
            (1600., FrameBreakpoint::Wide),
            (WIDE_MIN_WIDTH, FrameBreakpoint::Wide),
            (1039., FrameBreakpoint::Medium),
            (NARROW_MIN_WIDTH, FrameBreakpoint::Medium),
            (559., FrameBreakpoint::Narrow),
            (MIN_SUPPORTED_WIDTH, FrameBreakpoint::Narrow),
        ] {
            let plan = FramePlan::for_width(width);
            assert_eq!(plan.breakpoint, breakpoint);
            assert!(
                plan.required_width() <= width,
                "{breakpoint:?} needs {} px but the window gives {width}",
                plan.required_width()
            );
        }
    }

    #[test]
    fn only_labels_and_the_activity_pill_drop_between_breakpoints() {
        for (breakpoint, width) in [
            (FrameBreakpoint::Wide, 1600.),
            (FrameBreakpoint::Medium, 800.),
            (FrameBreakpoint::Narrow, MIN_SUPPORTED_WIDTH),
        ] {
            let slots = FramePlan::for_width(width).slots;
            assert_eq!(FramePlan::for_width(width).breakpoint, breakpoint);
            // Every control that existed before Slice 1 keeps a slot at every width.
            assert!(slots.find_label, "{breakpoint:?} lost Find");
            assert!(slots.settings_label, "{breakpoint:?} lost App settings");
        }
    }

    #[test]
    fn the_default_mode_keeps_native_decorations() {
        assert_eq!(FramePlan::for_width(1368.).mode, FrameMode::Native);
        assert_eq!(FrameMode::default().role(), accesskit::Role::Toolbar);
    }
}
