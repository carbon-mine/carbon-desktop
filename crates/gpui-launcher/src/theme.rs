/* SPDX-License-Identifier: MPL-2.0 */
use gpui::{
    App, Div, ElementId, Hsla, Rgba, SharedString, Window, WindowAppearance, div, prelude::*, px,
    rgb, rgba,
};
use gpui_component::{
    Disableable, Selectable, Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    theme::{Theme, ThemeMode},
};

#[derive(Clone, Copy)]
pub enum Partition {
    Neutral,
    Primary,
    Selected,
}

pub fn partition_strip(palette: Palette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap(px(1.))
        .bg(palette.stroke)
}

pub fn partition(
    id: impl Into<ElementId>,
    palette: Palette,
    treatment: Partition,
    disabled: bool,
    cx: &App,
) -> Button {
    action_button(id, palette, treatment, disabled, cx)
        .h(px(42.))
        .flex_1()
        .min_w(px(120.))
}

pub fn compact_action(
    id: impl Into<ElementId>,
    palette: Palette,
    treatment: Partition,
    disabled: bool,
    cx: &App,
) -> Button {
    action_button(id, palette, treatment, disabled, cx)
        .h(px(32.))
        .when(
            !disabled && !matches!(treatment, Partition::Selected),
            |button| button.border_1().border_color(palette.control_line),
        )
}

/// Translucent glass button variant for controls sitting over the Home backdrop shelf.
pub fn glass_action(
    id: impl Into<ElementId>,
    palette: Palette,
    treatment: Partition,
    disabled: bool,
    cx: &App,
) -> Button {
    let primary = matches!(treatment, Partition::Primary);
    if primary {
        return compact_action(id, palette, treatment, disabled, cx);
    }
    let colors = if palette.dark {
        [0xffffff12, 0xffffff20, 0xffffff28]
    } else {
        [0xffffff7a, 0xffffffa8, 0xffffffc8]
    }
    .map(rgba);
    let (disabled_bg, disabled_border, border) = if palette.dark {
        (rgba(0xffffff0a), rgba(0xffffff18), rgba(0xffffff24))
    } else {
        (rgba(0x00000008), rgba(0x00000018), rgba(0x00000024))
    };
    custom_button(
        id,
        palette,
        colors,
        disabled_bg,
        disabled_border,
        treatment,
        disabled,
        cx,
    )
    .h(px(32.))
    .when(
        !disabled && !matches!(treatment, Partition::Selected),
        |button| button.border_1().border_color(border),
    )
}

/// The selected instance's primary action. The hit area stays still as its face depresses.
pub fn launch_action(label: &'static str, palette: Palette, disabled: bool, cx: &App) -> Button {
    let ink = action_ink(palette, Partition::Primary, disabled);
    let [face, hover, active] = launch_faces(palette, disabled);
    let lip = if disabled {
        palette.stroke
    } else if palette.dark {
        rgb(0x969995)
    } else {
        rgb(0x151617)
    };
    let plate = div()
        .id("launch-plate")
        .relative()
        .min_w(px(82.))
        .px_3()
        .h(px(29.))
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .bg(face)
        .text_color(ink)
        .when(disabled, |d| d.border_1().border_color(palette.stroke))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .when(!disabled, |d| {
            d.hover(|s| s.bg(hover))
                .active(|s| s.top(px(2.)).bg(active))
        })
        .child(crate::icons::Icon::Play.render(px(16.), ink))
        .child(label);
    action_button("play", palette, Partition::Primary, disabled, cx)
        .p_0()
        .border_0()
        .bg(palette.layer)
        .h(px(32.))
        .child(
            div()
                .id("launch-surface")
                .relative()
                .h(px(32.))
                .bg(palette.layer)
                .child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .right(px(2.))
                        .bottom_0()
                        .h(px(4.))
                        .bg(lip),
                )
                .child(plate),
        )
}

pub fn label(
    button: Button,
    text: impl Into<SharedString>,
    palette: Palette,
    treatment: Partition,
    disabled: bool,
) -> Button {
    let text = text.into();
    button.child(
        div()
            .text_color(action_ink(palette, treatment, disabled))
            .child(text),
    )
}

fn action_ink(palette: Palette, treatment: Partition, disabled: bool) -> Rgba {
    if disabled {
        return palette.muted;
    }
    match treatment {
        Partition::Primary if palette.dark => rgb(0x161616),
        Partition::Primary => rgb(0xffffff),
        _ => palette.ink,
    }
}

/// Base, hover and active faces of the primary action. Shared by the global theme and the
/// action buttons so contrast checks cover the colours that are actually drawn.
fn primary_faces(palette: Palette) -> [Rgba; 3] {
    if palette.dark {
        [0xd7d7d7, 0xeeeeee, 0xa8a8a8].map(rgb)
    } else {
        [0x353535, 0x191919, 0x525252].map(rgb)
    }
}

/// Rest, hover and active faces of the selected instance's launch action.
fn launch_faces(palette: Palette, disabled: bool) -> [Rgba; 3] {
    if disabled {
        [palette.layer; 3]
    } else if palette.dark {
        [0xe0e1dc, 0xf0f0ec, 0xcacbc7].map(rgb)
    } else {
        [0x292b2c, 0x383a3b, 0x202223].map(rgb)
    }
}

/// Focus ring drawn around keyboard-targeted controls.
fn focus_ring(palette: Palette) -> Rgba {
    if palette.dark {
        rgb(0xf4f4f4)
    } else {
        rgb(0x171717)
    }
}

fn action_button(
    id: impl Into<ElementId>,
    palette: Palette,
    treatment: Partition,
    disabled: bool,
    cx: &App,
) -> Button {
    let colors = if matches!(treatment, Partition::Primary) {
        primary_faces(palette)
    } else {
        [palette.layer, palette.selected, palette.selected]
    };
    custom_button(
        id,
        palette,
        colors,
        palette.layer,
        palette.stroke,
        treatment,
        disabled,
        cx,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "The shared builder binds button identity, state palette colors, and partition rules in one place."
)]
fn custom_button(
    id: impl Into<ElementId>,
    palette: Palette,
    colors: [Rgba; 3],
    disabled_bg: Rgba,
    disabled_border: Rgba,
    treatment: Partition,
    disabled: bool,
    cx: &App,
) -> Button {
    let selected = matches!(treatment, Partition::Selected);
    let variant = ButtonCustomVariant::new(cx)
        .color(colors[0].into())
        .foreground(action_ink(palette, treatment, disabled).into())
        .hover(colors[1].into())
        .active(colors[2].into());
    Button::new(id)
        .custom(variant)
        .selected(selected)
        .disabled(disabled)
        .small()
        .rounded(px(0.))
        .when(disabled, |button| {
            button
                .bg(disabled_bg)
                .text_color(palette.muted)
                .border_1()
                .border_color(disabled_border)
        })
        .when(selected && !disabled, |button| {
            button.border_0().border_b_2().border_color(palette.accent)
        })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub frame: Rgba,
    pub surface: Rgba,
    pub layer: Rgba,
    pub stroke: Rgba,
    pub control_line: Rgba,
    pub muted: Rgba,
    pub ink: Rgba,
    pub accent: Rgba,
    pub selected: Rgba,
    pub warning: Rgba,
}

impl Palette {
    pub fn read(preference: Preference, appearance: WindowAppearance) -> Self {
        let dark = match preference {
            Preference::Dark => true,
            Preference::Light => false,
            Preference::System => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let values = if dark {
            [
                0x202020, 0x262626, 0x2c2c2c, 0x424242, 0xbdbdbd, 0xf4f4f4, 0xd7d7d7, 0x404040,
                0xf4f4f4,
            ]
        } else {
            [
                0xf2f2f2, 0xffffff, 0xf8f8f8, 0xd2d2d2, 0x525252, 0x161616, 0x353535, 0xdedede,
                0x161616,
            ]
        }
        .map(rgb);
        let [
            frame,
            surface,
            layer,
            stroke,
            muted,
            ink,
            accent,
            selected,
            warning,
        ] = values;
        Self {
            dark,
            frame,
            surface,
            layer,
            stroke,
            control_line: rgb(if dark { 0x909090 } else { 0x777777 }),
            muted,
            ink,
            accent,
            selected,
            warning,
        }
    }

    pub fn apply(self, window: &mut Window, cx: &mut App) {
        let mode = if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        let theme = Theme::global_mut(cx);
        theme.colors.background = self.surface.into();
        theme.colors.foreground = self.ink.into();
        theme.colors.muted_foreground = self.muted.into();
        theme.colors.border = self.stroke.into();
        theme.colors.input = self.control_line.into();
        theme.colors.ring = focus_ring(self).into();
        let [primary, primary_hover, primary_active] = primary_faces(self);
        theme.colors.primary = primary.into();
        theme.colors.primary_foreground = action_ink(self, Partition::Primary, false).into();
        theme.colors.primary_hover = primary_hover.into();
        theme.colors.primary_active = primary_active.into();
        theme.radius = px(0.);
        theme.font_family = if cfg!(windows) {
            "Segoe UI".into()
        } else {
            ".SystemUIFont".into()
        };
    }

    pub fn ink(self) -> Hsla {
        self.ink.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG 2.2 minimum for normal-size text.
    const TEXT_CONTRAST: f32 = 4.5;
    /// WCAG 2.2 minimum for large text and meaningful non-text controls.
    const UI_CONTRAST: f32 = 3.0;

    fn luminance(color: Rgba) -> f32 {
        fn linear(channel: f32) -> f32 {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast_ratio(foreground: Rgba, background: Rgba) -> f32 {
        let foreground = luminance(foreground);
        let background = luminance(background);
        let (lighter, darker) = if foreground > background {
            (foreground, background)
        } else {
            (background, foreground)
        };
        (lighter + 0.05) / (darker + 0.05)
    }

    fn assert_contrast(theme: &str, label: &str, foreground: Rgba, background: Rgba, minimum: f32) {
        let ratio = contrast_ratio(foreground, background);
        assert!(
            ratio >= minimum,
            "{label} in the {theme} theme is {ratio:.2}:1, below the {minimum}:1 minimum"
        );
    }

    fn with_palettes(check: impl Fn(&str, Palette)) {
        for (theme, preference, appearance) in [
            ("light", Preference::Light, WindowAppearance::Light),
            ("dark", Preference::Dark, WindowAppearance::Dark),
        ] {
            check(theme, Palette::read(preference, appearance));
        }
    }

    #[test]
    fn body_and_secondary_text_meet_wcag_contrast() {
        with_palettes(|theme, palette| {
            let surfaces = [
                ("window", palette.frame),
                ("surface", palette.surface),
                ("layer", palette.layer),
                ("selected", palette.selected),
            ];
            for (name, color) in [
                ("body", palette.ink),
                ("secondary", palette.muted),
                ("warning", palette.warning),
            ] {
                for (surface, background) in surfaces {
                    assert_contrast(
                        theme,
                        &format!("{name} text on the {surface}"),
                        color,
                        background,
                        TEXT_CONTRAST,
                    );
                }
            }
        });
    }

    #[test]
    fn action_labels_meet_wcag_contrast() {
        with_palettes(|theme, palette| {
            let primary_ink = action_ink(palette, Partition::Primary, false);
            let disabled_ink = action_ink(palette, Partition::Primary, true);
            let states = ["rest", "hover", "active"];
            for (state, face) in states.into_iter().zip(primary_faces(palette)) {
                assert_contrast(
                    theme,
                    &format!("primary label at {state}"),
                    primary_ink,
                    face,
                    TEXT_CONTRAST,
                );
            }
            for (state, face) in states.into_iter().zip(launch_faces(palette, false)) {
                assert_contrast(
                    theme,
                    &format!("launch label at {state}"),
                    primary_ink,
                    face,
                    TEXT_CONTRAST,
                );
            }
            assert_contrast(
                theme,
                "disabled action label",
                disabled_ink,
                palette.layer,
                TEXT_CONTRAST,
            );
            assert_contrast(
                theme,
                "disabled launch label",
                disabled_ink,
                launch_faces(palette, true)[0],
                TEXT_CONTRAST,
            );
        });
    }

    /// Meaningful control boundaries use `control_line`. The structural `stroke` divider is the
    /// inherited seed `--border` role and is recorded as an exception in
    /// `docs/gpui-accessibility.md`.
    #[test]
    fn control_boundaries_and_focus_meet_non_text_contrast() {
        with_palettes(|theme, palette| {
            for (name, surface) in [
                ("window", palette.frame),
                ("surface", palette.surface),
                ("layer", palette.layer),
                ("selected", palette.selected),
            ] {
                assert_contrast(
                    theme,
                    &format!("control boundary on the {name}"),
                    palette.control_line,
                    surface,
                    UI_CONTRAST,
                );
                assert_contrast(
                    theme,
                    &format!("focus ring on the {name}"),
                    focus_ring(palette),
                    surface,
                    UI_CONTRAST,
                );
            }
            for (name, surface) in [("surface", palette.surface), ("layer", palette.layer)] {
                assert_contrast(
                    theme,
                    &format!("selection accent on the {name}"),
                    palette.accent,
                    surface,
                    UI_CONTRAST,
                );
                assert_contrast(
                    theme,
                    &format!("primary action on the {name}"),
                    primary_faces(palette)[0],
                    surface,
                    UI_CONTRAST,
                );
            }
        });
    }
}
