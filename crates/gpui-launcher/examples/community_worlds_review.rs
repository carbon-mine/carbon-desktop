// SPDX-License-Identifier: MPL-2.0
//! Explicitly opt-in native review entry for the corrected CDESK-123
//! community world component.
//!
//! This example is intentionally not part of the production launcher shell. It
//! renders only in-memory synthetic catalogs and performs no filesystem write,
//! provider request, download, connection, install or launch.
//!
//! Run it with the review feature:
//!
//! ```text
//! cargo run -p carbon-desktop-gpui --example community_worlds_review \
//!     --features dev-community-worlds-review
//! ```
//!
//! Optional review states:
//!
//! ```text
//! --compact  start on the single compact pane (Back and Escape return to results)
//! --empty    start with the empty merge
//! --long     start with the long-name and token-bearing address fixture
//! --states   show dev-only controls that swap the catalog and the pane stage
//! ```

use accesskit::Role;
use carbon_catalog::community_worlds::Generation;
use carbon_desktop_gpui::accessibility::Accessibility;
use carbon_desktop_gpui::community_worlds_view::{
    CommunityWorldsView, synthetic_catalog, synthetic_catalog_without, synthetic_empty_catalog,
    synthetic_long_name_catalog,
};
use carbon_desktop_gpui::icons;
use carbon_desktop_gpui::theme::{Palette, Partition, Preference, compact_action};
use gpui::{
    App, AppContext, Application, Bounds, Context, Div, Entity, IntoElement, Point, Render, Size,
    TitlebarOptions, Window, WindowBounds, WindowDecorations, WindowOptions, div, prelude::*, px,
};
use gpui_component::Root;

/// Publish the component's semantic tree through the same accessibility frame
/// the production launcher uses.
struct ReviewRoot {
    view: Entity<CommunityWorldsView>,
    accessibility: Accessibility,
    palette: Palette,
    compact: bool,
    withdrawn: bool,
    controls: bool,
    can_swap: bool,
}

impl ReviewRoot {
    fn swap_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.withdrawn = !self.withdrawn;
        let catalog = if self.withdrawn {
            synthetic_catalog_without("beta-ridge")
        } else {
            synthetic_catalog()
        };
        let _ = self.view.update(cx, |view, cx| {
            view.refresh_catalog(catalog, Generation::new(7), window, cx)
        });
        cx.notify();
    }

    fn toggle_compact(&mut self, cx: &mut Context<Self>) {
        let compact = !self.compact;
        self.compact = compact;
        self.view
            .update(cx, |view, cx| view.set_compact(compact, cx));
        cx.notify();
    }

    /// Dev-only controls so the review entry can reach withdrawal, selection
    /// retention and the compact stage without a rebuild.
    fn controls(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let swap_label = if self.withdrawn {
            "Restore fixture catalog"
        } else {
            "Swap: withdraw Beta Ridge"
        };
        let compact_label = if self.compact {
            "Use split pane"
        } else {
            "Use compact pane"
        };

        let swap = {
            let weak = cx.weak_entity();
            self.accessibility.button(
                compact_action("community-worlds-swap", p, Partition::Neutral, false, cx)
                    .child(swap_label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.swap_catalog(window, cx);
                    })),
                "community-worlds-swap".into(),
                swap_label,
                Role::Button,
                false,
                None,
                move |window, cx| {
                    let _ = weak.update(cx, |this, cx| this.swap_catalog(window, cx));
                },
            )
        };

        let compact = {
            let weak = cx.weak_entity();
            self.accessibility.button(
                compact_action("community-worlds-compact", p, Partition::Neutral, false, cx)
                    .child(compact_label)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_compact(cx))),
                "community-worlds-compact".into(),
                compact_label,
                Role::Button,
                false,
                None,
                move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.toggle_compact(cx));
                },
            )
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .bg(p.layer)
            .border_b_1()
            .border_color(p.stroke)
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("Synthetic review controls · no provider request"),
            )
            .when(self.can_swap, |bar| bar.child(swap))
            .child(compact)
    }
}

impl Render for ReviewRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        // The frame must wrap every semantic node, including the dev controls,
        // because painting it resets and publishes the accessibility tree.
        let content = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(p.frame)
            .when(self.controls, |root| root.child(self.controls(cx)))
            .child(div().flex_1().min_h_0().child(self.view.clone()));
        self.accessibility.frame(content, false)
    }
}

#[derive(Clone, Copy, Default)]
struct ReviewArgs {
    compact: bool,
    empty: bool,
    long: bool,
    states: bool,
}

fn parse_args() -> ReviewArgs {
    let mut args = ReviewArgs::default();
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--compact" => args.compact = true,
            "--empty" => args.empty = true,
            "--long" => args.long = true,
            "--states" => args.states = true,
            "--help" | "-h" => {
                println!(
                    "community_worlds_review [--compact] [--empty] [--long] [--states]\n\
                     Renders synthetic descriptor data only; no network, download or launch."
                );
                std::process::exit(0);
            }
            other => {
                eprintln!(
                    "unknown argument: {other}\n\
                     usage: community_worlds_review [--compact] [--empty] [--long] [--states]"
                );
                std::process::exit(2);
            }
        }
    }
    args
}

fn main() {
    let args = parse_args();
    let app = Application::new().with_assets(icons::Assets);
    app.run(move |cx: &mut App| {
        gpui_component::init(cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Community Worlds · Synthetic Review".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Point::new(px(120.), px(90.)),
                    Size::new(px(1040.), px(720.)),
                ))),
                // Production omits the min-size hint on Windows: the window grew
                // by the previous monitor's non-client metrics after a mixed-DPI
                // move. Linux keeps the hint because compositors may ignore the
                // fixed size.
                window_min_size: if cfg!(windows) {
                    None
                } else {
                    Some(Size::new(px(720.), px(520.)))
                },
                window_decorations: Some(WindowDecorations::Server),
                app_id: Some("dev.carbonmine.gpui.community-worlds-review".into()),
                show: !cfg!(any(windows, target_os = "macos")),
                focus: !cfg!(any(windows, target_os = "macos")),
                ..Default::default()
            },
            move |window, cx| {
                let palette = Palette::read(Preference::System, window.appearance());
                let catalog = if args.empty {
                    synthetic_empty_catalog()
                } else if args.long {
                    synthetic_long_name_catalog()
                } else {
                    synthetic_catalog()
                };
                let review = cx.new(|cx| {
                    let accessibility =
                        Accessibility::new(window, cx, "Community Worlds Synthetic Review".into());
                    let component_accessibility = accessibility.clone();
                    let view = cx.new(|cx| {
                        CommunityWorldsView::new(
                            catalog,
                            palette,
                            component_accessibility,
                            args.compact,
                            true,
                            window,
                            cx,
                        )
                    });
                    view.update(cx, |view, cx| view.focus_search(window, cx));
                    ReviewRoot {
                        view,
                        accessibility,
                        palette,
                        compact: args.compact,
                        withdrawn: false,
                        controls: args.states,
                        can_swap: args.states && !args.empty && !args.long,
                    }
                });
                let root = cx.new(|cx| Root::new(review, window, cx));
                palette.apply(window, cx);
                #[cfg(any(windows, target_os = "macos"))]
                window.activate_window();
                root
            },
        )
        .expect("Open the community worlds review window");
        cx.activate(true);
    });
}
