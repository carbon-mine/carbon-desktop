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
            |button| button.border_1().border_color(palette.stroke),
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
    let face = if disabled {
        palette.layer
    } else if palette.dark {
        rgb(0xe0e1dc)
    } else {
        rgb(0x292b2c)
    };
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
            d.hover(|s| {
                s.bg(if palette.dark {
                    rgb(0xf0f0ec)
                } else {
                    rgb(0x383a3b)
                })
            })
            .active(|s| {
                s.top(px(2.)).bg(if palette.dark {
                    rgb(0xcacbc7)
                } else {
                    rgb(0x202223)
                })
            })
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

fn action_button(
    id: impl Into<ElementId>,
    palette: Palette,
    treatment: Partition,
    disabled: bool,
    cx: &App,
) -> Button {
    let primary = matches!(treatment, Partition::Primary);
    let colors = match (primary, palette.dark) {
        (true, true) => [0xd7d7d7, 0xeeeeee, 0xa8a8a8].map(rgb),
        (true, false) => [0x353535, 0x191919, 0x525252].map(rgb),
        (false, _) => [palette.layer, palette.selected, palette.selected],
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

/// Semantic colours for the native launcher.
///
/// The palette stays monochrome and every role is opaque so it remains a
/// truthful solid fallback for Windows High Contrast, forced colours and
/// reduced transparency. Those system modes are owned by `shell::windows`,
/// which defers the DWM frame and menu to system colours while content keeps
/// these roles. Contrast tests here pin token-level arithmetic only; native
/// screen, scale and contrast-theme qualification is separate evidence.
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

    /// The focus ring for keyboard-focused controls.
    ///
    /// Kept opaque and monochrome so the ring survives forced-colour modes and
    /// never depends on a translucent surface to stay visible.
    pub fn focus_ring(self) -> Rgba {
        if self.dark {
            rgb(0xf4f4f4)
        } else {
            rgb(0x171717)
        }
    }

    pub fn primary_face(self) -> Rgba {
        if self.dark {
            rgb(0xd7d7d7)
        } else {
            rgb(0x353535)
        }
    }

    pub fn primary_hover(self) -> Rgba {
        if self.dark {
            rgb(0xeeeeee)
        } else {
            rgb(0x191919)
        }
    }

    pub fn primary_active(self) -> Rgba {
        if self.dark {
            rgb(0xa8a8a8)
        } else {
            rgb(0x525252)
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
        theme.colors.ring = self.focus_ring().into();
        theme.colors.primary = self.primary_face().into();
        theme.colors.primary_foreground = action_ink(self, Partition::Primary, false).into();
        theme.colors.primary_hover = self.primary_hover().into();
        theme.colors.primary_active = self.primary_active().into();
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

    /// WCAG 1.4.3 normal-size text.
    const TEXT: f64 = 4.5;
    /// WCAG 1.4.11 non-text contrast (focus, boundaries, graphical objects).
    const NON_TEXT: f64 = 3.0;

    const APPEARANCES: [(Preference, WindowAppearance); 2] = [
        (Preference::Light, WindowAppearance::Light),
        (Preference::Dark, WindowAppearance::Dark),
    ];

    fn linear(channel: f32) -> f64 {
        let channel = f64::from(channel);
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(color: Rgba) -> f64 {
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast(foreground: Rgba, background: Rgba) -> f64 {
        let foreground = luminance(foreground);
        let background = luminance(background);
        let (lighter, darker) = if foreground >= background {
            (foreground, background)
        } else {
            (background, foreground)
        };
        (lighter + 0.05) / (darker + 0.05)
    }

    fn surfaces(palette: Palette) -> [(&'static str, Rgba); 3] {
        [
            ("frame", palette.frame),
            ("surface", palette.surface),
            ("layer", palette.layer),
        ]
    }

    fn assert_contrast(foreground: Rgba, background: Rgba, minimum: f64, label: &str) {
        let ratio = contrast(foreground, background);
        assert!(
            ratio >= minimum,
            "{label} contrast {ratio:.2}:1 is below the required {minimum:.1}:1"
        );
    }

    fn channel_delta(left: Rgba, right: Rgba) -> f32 {
        (left.r - right.r)
            .abs()
            .max((left.g - right.g).abs())
            .max((left.b - right.b).abs())
    }

    #[test]
    fn palettes_invert_polarity_between_light_and_dark() {
        let light = Palette::read(Preference::Light, WindowAppearance::Dark);
        let dark = Palette::read(Preference::Dark, WindowAppearance::Light);

        assert!(!light.dark, "a light preference must not resolve dark");
        assert!(dark.dark, "a dark preference must not resolve light");

        for (name, color) in surfaces(light) {
            assert!(
                luminance(color) > 0.5,
                "light {name} must read as a light surface, was {color:?}"
            );
        }
        for (name, color) in surfaces(dark) {
            assert!(
                luminance(color) < 0.1,
                "dark {name} must read as a dark surface, was {color:?}"
            );
        }

        assert!(
            luminance(light.ink) < luminance(light.surface),
            "light ink must sit below its surface luminance"
        );
        assert!(
            luminance(dark.ink) > luminance(dark.surface),
            "dark ink must sit above its surface luminance"
        );
        assert!(
            luminance(light.ink) < luminance(dark.ink),
            "light ink must remain darker than dark ink"
        );
        assert!(
            luminance(light.surface) > luminance(dark.surface),
            "light surface must remain lighter than dark surface"
        );
    }

    #[test]
    fn system_preference_follows_window_appearance() {
        for (appearance, expected_dark) in [
            (WindowAppearance::Light, false),
            (WindowAppearance::VibrantLight, false),
            (WindowAppearance::Dark, true),
            (WindowAppearance::VibrantDark, true),
        ] {
            let palette = Palette::read(Preference::System, appearance);
            assert_eq!(
                palette.dark, expected_dark,
                "system appearance {appearance:?} must resolve dark={expected_dark}"
            );
        }
    }

    #[test]
    fn semantic_surfaces_stay_distinct_and_layered() {
        // Four sRGB byte steps: enough that a role never collapses into its
        // neighbour even after display rounding, without requesting a new hue.
        let minimum_step = 4.0 / 255.0;
        for (preference, appearance) in APPEARANCES {
            let palette = Palette::read(preference, appearance);
            let roles = [
                ("frame", palette.frame),
                ("surface", palette.surface),
                ("layer", palette.layer),
                ("selected", palette.selected),
            ];
            for (index, (left_name, left)) in roles.iter().enumerate() {
                for (right_name, right) in &roles[index + 1..] {
                    assert!(
                        channel_delta(*left, *right) >= minimum_step,
                        "{preference:?} {left_name} and {right_name} collapse into one fill"
                    );
                }
            }

            assert!(
                luminance(palette.frame) < luminance(palette.surface),
                "{preference:?} frame must recede behind the content surface"
            );
            assert!(
                luminance(palette.frame) < luminance(palette.layer),
                "{preference:?} frame must recede behind the raised layer"
            );
        }
    }

    #[test]
    fn body_and_muted_text_meet_wcag_text_contrast() {
        for (preference, appearance) in APPEARANCES {
            let palette = Palette::read(preference, appearance);
            for (surface_name, surface) in surfaces(palette) {
                assert_contrast(
                    palette.ink,
                    surface,
                    7.0,
                    &format!("{preference:?} body text on {surface_name}"),
                );
                assert_contrast(
                    palette.muted,
                    surface,
                    TEXT,
                    &format!("{preference:?} muted text on {surface_name}"),
                );
            }
            assert_contrast(
                palette.ink,
                palette.selected,
                TEXT,
                &format!("{preference:?} selected body text"),
            );
            assert_contrast(
                palette.muted,
                palette.selected,
                TEXT,
                &format!("{preference:?} selected muted text"),
            );
        }
    }

    #[test]
    fn focus_accent_and_input_boundaries_meet_non_text_contrast() {
        for (preference, appearance) in APPEARANCES {
            let palette = Palette::read(preference, appearance);
            let ring = palette.focus_ring();
            let targets = [
                ("frame", palette.frame),
                ("surface", palette.surface),
                ("layer", palette.layer),
                ("selected", palette.selected),
            ];
            for (target_name, target) in targets {
                assert_contrast(
                    ring,
                    target,
                    NON_TEXT,
                    &format!("{preference:?} focus ring on {target_name}"),
                );
                assert_contrast(
                    palette.accent,
                    target,
                    NON_TEXT,
                    &format!("{preference:?} accent on {target_name}"),
                );
            }

            // The accent also carries link/selection text, so it must clear
            // the text threshold on the surfaces that render it.
            assert_contrast(
                palette.accent,
                palette.surface,
                TEXT,
                &format!("{preference:?} accent text on surface"),
            );
            assert_contrast(
                palette.accent,
                palette.selected,
                TEXT,
                &format!("{preference:?} accent on selected fill"),
            );
            assert_contrast(
                palette.control_line,
                palette.surface,
                NON_TEXT,
                &format!("{preference:?} input boundary on surface"),
            );
            assert_contrast(
                palette.control_line,
                palette.layer,
                NON_TEXT,
                &format!("{preference:?} input boundary on layer"),
            );
        }
    }

    #[test]
    fn primary_action_states_keep_readable_foregrounds() {
        for (preference, appearance) in APPEARANCES {
            let palette = Palette::read(preference, appearance);
            let ink = action_ink(palette, Partition::Primary, false);
            for (state, face) in [
                ("face", palette.primary_face()),
                ("hover", palette.primary_hover()),
                ("active", palette.primary_active()),
            ] {
                assert_contrast(
                    ink,
                    face,
                    TEXT,
                    &format!("{preference:?} primary {state} label"),
                );
            }
            assert_eq!(
                action_ink(palette, Partition::Primary, true),
                palette.muted,
                "{preference:?} disabled primary label must use the muted role"
            );
        }
    }

    /// Windows High Contrast, forced colours and reduced transparency are
    /// system-owned: `shell::windows::high_contrast` hands the DWM frame and
    /// menu back to the system. The palette therefore has to stay an opaque,
    /// legible fallback rather than leaning on translucent glass. This is a
    /// token check, not native contrast-theme or screen-reader qualification.
    #[test]
    fn high_contrast_fallback_stays_opaque_and_legible() {
        for (preference, appearance) in APPEARANCES {
            let palette = Palette::read(preference, appearance);
            let roles = [
                ("frame", palette.frame),
                ("surface", palette.surface),
                ("layer", palette.layer),
                ("stroke", palette.stroke),
                ("control_line", palette.control_line),
                ("muted", palette.muted),
                ("ink", palette.ink),
                ("accent", palette.accent),
                ("selected", palette.selected),
                ("warning", palette.warning),
                ("focus_ring", palette.focus_ring()),
                ("primary_face", palette.primary_face()),
                ("primary_hover", palette.primary_hover()),
                ("primary_active", palette.primary_active()),
            ];
            for (name, role) in roles {
                assert!(
                    (role.a - 1.0).abs() < f32::EPSILON,
                    "{preference:?} {name} must stay opaque when the system forces colours"
                );
            }

            for (surface_name, surface) in surfaces(palette) {
                assert_contrast(
                    palette.ink,
                    surface,
                    TEXT,
                    &format!("{preference:?} forced-colour body text on {surface_name}"),
                );
                assert_contrast(
                    palette.muted,
                    surface,
                    TEXT,
                    &format!("{preference:?} forced-colour muted text on {surface_name}"),
                );
            }
            assert_contrast(
                palette.focus_ring(),
                palette.surface,
                NON_TEXT,
                &format!("{preference:?} forced-colour focus ring"),
            );
        }
    }
}
