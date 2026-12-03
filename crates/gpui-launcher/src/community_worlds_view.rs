// SPDX-License-Identifier: MPL-2.0
//! Read-only native rendering for merged community world descriptors.
//!
//! This view consumes [`CommunityWorldCatalog`] from `carbon_catalog` and shows
//! descriptor data only. Query matching is local. It performs no provider fetch,
//! download, connection, install or launch work, and it exposes no such action.

use crate::accessibility::{Accessibility, Semantic};
use crate::theme::Palette;
use accesskit::Role;
use carbon_catalog::community_worlds::{
    CommunityWorldCatalog, CommunityWorldOffer, CommunityWorldOfferKind, Generation, ItemId,
    OfferId, ProviderId, ProviderOffer, ProviderPage, SourceError, merge_provider_pages,
};
use carbon_compat::FileOrigin;
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, IntoElement, Render, ScrollHandle,
    SharedString, Window, div, prelude::*, px, rgba,
};
use gpui_component::{
    Sizable, StyledExt,
    input::{Input, InputState},
};

const MAX_RENDERED_ROWS: usize = 100;
const MAX_TITLE_CHARS: usize = 120;
const MAX_ATTRIBUTION_CHARS: usize = 96;
const MAX_FACT_CHARS: usize = 120;
const MAX_QUERY_CHARS: usize = 80;
/// Semantic labels and wrapped detail values are bounded far above the visual
/// row clips so assistive technology receives the supplied text, not `…`.
const MAX_SEMANTIC_CHARS: usize = 512;
const MAX_DETAIL_CHARS: usize = 512;
/// A partial-result banner never renders more than this many provider reasons.
const MAX_PARTIAL_REASONS: usize = 3;

/// A bounded result and detail surface for one merged community world catalog.
///
/// The view owns only presentation state: the current query, the selected
/// offer, one roving row focus handle per offer and the list scroll position.
/// Provider construction, paging, expected-provider tracking and refresh
/// authority stay with the caller. The caller also owns the accessibility
/// frame; this view contributes semantic nodes to the supplied handle.
pub struct CommunityWorldsView {
    catalog: CommunityWorldCatalog,
    search: Entity<InputState>,
    selected: Option<OfferId>,
    row_focus: Vec<(OfferId, FocusHandle)>,
    detail_focus: FocusHandle,
    back_focus: FocusHandle,
    list_scroll: ScrollHandle,
    palette: Palette,
    accessibility: Accessibility,
    /// Preferred narrow-window presentation. The compact surface is a single
    /// pane: results, or the selected descriptor with a Back control and
    /// Escape. Callers stage it from their own width decision.
    compact: bool,
    compact_detail: bool,
    fixture: bool,
    /// Set when a catalog rebuild removed the row that owned keyboard focus.
    /// The next render moves focus to the new roving row or the search field.
    pending_focus_repair: bool,
    /// The exact handle an accepted refresh withdrew before pruning its row.
    /// Kept for one repair so focus ownership survives the prune; a route
    /// change or another refresh clears it.
    abandoned_focus: Option<FocusHandle>,
}

impl CommunityWorldsView {
    pub fn new(
        catalog: CommunityWorldCatalog,
        palette: Palette,
        accessibility: Accessibility,
        compact: bool,
        fixture: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find a world, creator or source"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            catalog,
            search,
            selected: None,
            row_focus: Vec::new(),
            detail_focus: cx.focus_handle(),
            back_focus: cx.focus_handle(),
            list_scroll: ScrollHandle::new(),
            palette,
            accessibility,
            compact,
            compact_detail: false,
            fixture,
            pending_focus_repair: false,
            abandoned_focus: None,
        }
    }

    /// Adopt a merged catalog only when it is the caller's expected generation
    /// and not older than the one on screen. A late response therefore cannot
    /// replace newer data. Selection survives only while its offer is present,
    /// and focus that belonged to a withdrawn row is repaired on the next frame.
    pub fn refresh_catalog(
        &mut self,
        catalog: CommunityWorldCatalog,
        expected: Generation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !accepts_generation(self.catalog.generation(), expected, catalog.generation()) {
            return false;
        }
        let present = |id: &OfferId| catalog.offers().iter().any(|offer| offer.id() == id);
        let selection_withdrawn = self
            .selected
            .as_ref()
            .is_some_and(|selected| !present(selected));
        // Capture the focused row this refresh is about to prune. Afterwards
        // the view cannot tell its own withdrawn row from unrelated external
        // focus, so repair could strand focus on an unmounted row.
        let focused = window.focused(cx);
        let abandoned = withdrawn_row_focus(focused.as_ref(), &self.row_focus, present);
        let lost_focus = abandoned.is_some()
            || (selection_withdrawn
                && (self.back_focus.is_focused(window) || self.detail_focus.is_focused(window)));
        self.abandoned_focus = abandoned;
        if selection_withdrawn {
            self.selected = None;
            self.compact_detail = false;
        }
        self.row_focus.retain(|(id, _)| present(id));
        self.catalog = catalog;
        self.list_scroll
            .set_offset(gpui::Point::new(px(0.), px(0.)));
        self.pending_focus_repair |= lost_focus;
        cx.notify();
        true
    }

    /// Choose the staged split or the single compact pane. The caller owns the
    /// width decision; switching stages never keeps a hidden detail pane open.
    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact == compact {
            return;
        }
        self.compact = compact;
        self.compact_detail = false;
        self.abandoned_focus = None;
        self.pending_focus_repair = true;
        cx.notify();
    }

    pub fn set_palette(&mut self, palette: Palette, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }

    /// Focus the search field. Callers may start a review with the query
    /// focused; in the split stage pointer selection does not move focus away
    /// from it. The compact stage moves to its Back control when it opens.
    pub fn focus_search(&self, window: &mut Window, cx: &App) {
        self.search.read(cx).focus_handle(cx).focus(window);
    }

    /// Record a row selection without moving focus or changing stage.
    fn select(&mut self, id: OfferId, cx: &mut Context<Self>) {
        self.selected = Some(id);
        cx.notify();
    }

    /// Move the roving row focus and update the split detail. Arrow navigation
    /// uses this; it must not open the compact descriptor pane.
    fn select_and_focus(
        &mut self,
        id: OfferId,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(id, cx);
        focus.focus(window);
    }

    /// Activate a row. In the split stage this only selects; in the single
    /// compact pane it opens the descriptor and moves focus to its Back
    /// control, so keyboard and assistive users land on the new surface rather
    /// than a hidden row.
    fn activate(&mut self, id: OfferId, window: &mut Window, cx: &mut Context<Self>) {
        self.select(id, cx);
        if self.compact {
            self.compact_detail = true;
            self.queue_back_focus(window, cx);
            cx.notify();
        }
    }

    /// Queue focus for the compact Back control, applying it only while the
    /// same offer's descriptor is still the open compact surface. A catalog
    /// refresh can withdraw the selection, or a stage change can collapse the
    /// pane, before the queued frame runs. Focusing the now-absent Back control
    /// would strand focus on an unrendered element, so a stale request is
    /// dropped and the current control keeps focus.
    fn queue_back_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.back_focus.clone();
        let weak = cx.weak_entity();
        let expected = self.selected.clone();
        window.on_next_frame(move |window, cx| {
            let Some(expected) = expected else {
                return;
            };
            let _ = weak.update(cx, |this, _| {
                let current = this.selected.as_ref();
                if back_focus_still_applies(this.compact, this.compact_detail, current, &expected) {
                    target.focus(window);
                }
            });
        });
    }

    /// Return from the compact descriptor pane to the results list without
    /// discarding the selected row. The next render sends focus to that row, or
    /// to the search field when the filter no longer shows it.
    fn leave_compact_detail(&mut self, cx: &mut Context<Self>) {
        self.compact_detail = false;
        self.abandoned_focus = None;
        self.pending_focus_repair = true;
        cx.notify();
    }

    fn focus_for(&mut self, id: &OfferId, cx: &App) -> FocusHandle {
        if let Some((_, handle)) = self.row_focus.iter().find(|(known, _)| known == id) {
            return handle.clone();
        }
        let handle = cx.focus_handle().tab_stop(false);
        self.row_focus.push((id.clone(), handle.clone()));
        handle
    }
}

impl Render for CommunityWorldsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let compact = self.compact;
        let query_text = self.search.read(cx).value().trim().to_owned();
        let query = query_text.to_lowercase();
        let total = self.catalog.offers().len();
        let matched_ids: Vec<OfferId> = self
            .catalog
            .offers()
            .iter()
            .filter(|offer| offer_matches(offer, &query))
            .map(|offer| offer.id().clone())
            .collect();
        // The row highlight and roving anchor follow the visible match set, but
        // the detail region stays bound to the selected offer even when the
        // current query filters it out. That avoids a blank pane and a "select a
        // result" message while a result is still selected.
        let visible_selection = self
            .selected
            .clone()
            .filter(|selected| matched_ids.iter().any(|id| id == selected));

        let rendered = matched_ids.len().min(MAX_RENDERED_ROWS);
        let visible_ids = &matched_ids[..rendered];

        // Exactly one row is in the tab order. A stored selection wins; otherwise
        // the first visible row is the roving anchor without becoming selected.
        for (_, handle) in &self.row_focus {
            handle.clone().tab_stop(false);
        }
        let roving = visible_selection
            .as_ref()
            .and_then(|selected| visible_ids.iter().position(|id| id == selected))
            .unwrap_or(0);
        let focus: Vec<FocusHandle> = visible_ids
            .iter()
            .enumerate()
            .map(|(index, id)| self.focus_for(id, cx).tab_stop(index == roving))
            .collect();

        let selected_offer = self
            .selected
            .as_ref()
            .and_then(|id| self.catalog.offers().iter().find(|offer| offer.id() == id));
        let has_selection = selected_offer.is_some();
        let showing_detail = shows_compact_detail(compact, self.compact_detail, has_selection);

        // A withdrawn, filtered-out or rebuilt row can take the focused handle
        // with it. Repair focus on the next frame only when focus was lost or
        // still sits on that abandoned handle, landing on the roving row, the
        // compact Back control, or the search field.
        let stale_focus = self.row_focus.iter().any(|(id, handle)| {
            !visible_ids.iter().any(|visible| visible == id) && handle.is_focused(window)
        });
        if self.pending_focus_repair || stale_focus {
            self.pending_focus_repair = false;
            // Consume the handle captured by refresh exactly once. If the
            // callback is held because focus moved elsewhere, the stale
            // ownership must not authorize a later repair.
            let abandoned = self.abandoned_focus.take();
            if showing_detail {
                // The descriptor can still be withdrawn before this focus
                // lands, so the same guard as activation applies.
                self.queue_back_focus(window, cx);
            } else {
                // Capture the offer identity and roving handle rather than
                // trusting them until the callback. A refresh can withdraw the
                // offer and drop its handle after this frame, and a later query
                // can hide the row, so both are revalidated before focus moves.
                let expected_generation = self.catalog.generation();
                let expected = visible_ids.get(roving).cloned();
                let target = focus.get(roving).cloned();
                let weak = cx.weak_entity();
                window.on_next_frame(move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let has_selection = this.selected.as_ref().is_some_and(|selected| {
                            this.catalog
                                .offers()
                                .iter()
                                .any(|offer| offer.id() == selected)
                        });
                        let query = this.search.read(cx).value().trim().to_lowercase();
                        let showing_detail =
                            shows_compact_detail(this.compact, this.compact_detail, has_selection);
                        let search = this.search.read(cx).focus_handle(cx);
                        let current = window.focused(cx);
                        let current_is_owned = current.as_ref().is_some_and(|current| {
                            focus_is_owned(
                                current,
                                abandoned.as_ref(),
                                &search,
                                &this.detail_focus,
                                &this.back_focus,
                                &this.row_focus,
                            )
                        });
                        let current_is_mounted = current.as_ref().is_some_and(|current| {
                            focus_is_mounted(
                                current,
                                &search,
                                &this.detail_focus,
                                &this.back_focus,
                                this.compact,
                                showing_detail,
                                &this.row_focus,
                                &this.catalog,
                                &query,
                            )
                        });
                        if !may_repair_row_focus(
                            current.as_ref(),
                            current_is_owned,
                            current_is_mounted,
                        ) {
                            return;
                        }
                        let target_applies = match (expected.as_ref(), target.as_ref()) {
                            (Some(expected), Some(target)) => {
                                !showing_detail
                                    && row_focus_still_applies(
                                        expected_generation,
                                        &this.catalog,
                                        &this.row_focus,
                                        expected,
                                        target,
                                        &query,
                                    )
                            }
                            _ => false,
                        };
                        if target_applies {
                            if let Some(target) = target.as_ref() {
                                target.focus(window);
                            }
                        } else if showing_detail {
                            this.back_focus.focus(window);
                        } else {
                            search.focus(window);
                        }
                    });
                });
            }
        }

        let mut rows = Vec::with_capacity(rendered);
        for (index, id) in visible_ids.iter().enumerate() {
            let Some(offer) = self.catalog.offers().iter().find(|offer| offer.id() == id) else {
                continue;
            };
            let previous = index
                .checked_sub(1)
                .map(|position| (visible_ids[position].clone(), focus[position].clone()));
            let next = focus
                .get(index + 1)
                .map(|handle| (visible_ids[index + 1].clone(), handle.clone()));
            rows.push(self.offer_row(
                offer,
                visible_selection.as_ref() == Some(id),
                focus[index].clone(),
                previous,
                next,
                cx,
            ));
        }

        let partial = partial_banner(&self.accessibility, &self.catalog, p);
        let summary = result_summary(total, matched_ids.len(), &query_text);

        let list = div()
            .flex()
            .flex_col()
            .min_h_0()
            .when(compact, |pane| pane.w_full().flex_1())
            .when(!compact, |pane| {
                pane.w(px(360.))
                    .flex_none()
                    .border_r_1()
                    .border_color(p.stroke)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .child(div().text_xs().font_semibold().child("Results"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(matched_ids.len().to_string()),
                    ),
            )
            .child({
                let mut body = div()
                    .id("community-worlds-results-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .px_3()
                    .pt_1()
                    .pb_3()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll);
                if matched_ids.len() > rendered {
                    body = body.child(self.accessibility.text(
                        truncation_note(rendered, matched_ids.len(), p),
                        "community-worlds-truncated",
                        format!(
                            "Showing the first {rendered} of {} matches. Narrow the search to see the rest.",
                            matched_ids.len()
                        ),
                        Role::Status,
                    ));
                }
                body = body.children(rows);
                if matched_ids.is_empty() {
                    body = body.child(empty_list(
                        &self.accessibility,
                        total,
                        &query_text,
                        self.catalog.source_errors().len(),
                        p,
                    ));
                }
                self.accessibility.group(
                    body,
                    "community-worlds-results",
                    "Community world results",
                    Role::ListBox,
                )
            });

        let detail_focus = self.detail_focus.clone().tab_stop(has_selection);
        // The semantic focus ring paints four pixels outside the pane. Inset the
        // pane so that ring stays inside the root's clipping edge.
        let detail = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p_1()
            .child(
                self.accessibility
                    .focus_group(
                        div()
                            .id("community-worlds-detail-scroll")
                            .flex()
                            .flex_col()
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .overflow_y_scroll()
                            .track_focus(&detail_focus)
                            .when_some(selected_offer, |pane, offer| {
                                pane.child(detail_panel(&self.accessibility, offer, p))
                            })
                            .when(!has_selection, |pane| {
                                pane.child(empty_detail(
                                    &self.accessibility,
                                    total,
                                    matched_ids.len(),
                                    p,
                                ))
                            }),
                        "community-worlds-detail",
                        "Selected world details",
                        Role::Pane,
                        &detail_focus,
                    )
                    .with_focus_outline(p.ink()),
            );

        // The compact surface is one pane at a time: results, or the selected
        // descriptor with a Back control. It never stacks a capped list above a
        // sliver of detail.
        let body = if showing_detail {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(self.compact_back(cx))
                .child(detail)
        } else if compact {
            div().flex().flex_col().flex_1().min_h_0().child(list)
        } else {
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .child(list)
                .child(detail)
        };

        let header = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(p.stroke)
            .when(compact, |header| header.py_2().gap_1())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_2()
                    .child(self.accessibility.text(
                        div().text_lg().font_semibold().child("Community Worlds"),
                        "community-worlds-title",
                        "Community Worlds",
                        Role::Heading,
                    ))
                    .child(self.accessibility.text(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("Generation {}", self.catalog.generation().get())),
                        "community-worlds-generation",
                        format!("Generation {}", self.catalog.generation().get()),
                        Role::Label,
                    ))
                    .child(self.accessibility.text(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child("Read-only descriptors"),
                        "community-worlds-mode",
                        "Read-only descriptors",
                        Role::Label,
                    )),
            )
            // The fixture badge below is the single synthetic status line. Only
            // a real merged catalog needs the longer read-only description, so
            // a compact fixture review does not print the same review message
            // twice above the selected result.
            .when(!self.fixture, |header| {
                header.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .whitespace_normal()
                        .child("Merged provider offers. This view writes nothing and does not download, connect, install or launch."),
                )
            })
            .when(self.fixture, |header| {
                header.child(self.accessibility.text(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .bg(p.layer)
                        .border_1()
                        .border_color(p.warning)
                        .child(div().size(px(6.)).bg(p.warning))
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .child("SYNTHETIC REVIEW DATA · no provider request"),
                        ),
                    "community-worlds-fixture",
                    "Synthetic review data. No provider request was made.",
                    Role::Note,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w_full()
                    .max_w(px(520.))
                    // The input's accessible name still carries "Search
                    // community worlds"; in the compact pane the visible label
                    // would only consume height above the selected result.
                    .when(!compact, |field| {
                        field.child(self.accessibility.text(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child("Search community worlds"),
                            "community-worlds-search-label",
                            "Search community worlds",
                            Role::Label,
                        ))
                    })
                    .child(self.accessibility.input(
                        Input::new(&self.search)
                            .small()
                            .bordered(true)
                            .cleanable(true)
                            .w_full(),
                        "Search community worlds",
                        Role::SearchInput,
                        &self.search,
                        false,
                        cx,
                    )),
            )
            .child(self.accessibility.text(
                div().text_xs().text_color(p.muted).child(summary.clone()),
                "community-worlds-summary",
                summary,
                Role::Status,
            ));

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(p.surface)
            .text_color(p.ink)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.compact && this.compact_detail && event.keystroke.key == "escape" {
                    this.leave_compact_detail(cx);
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .when_some(partial, |view, banner| view.child(banner))
            .child(body)
    }
}

impl CommunityWorldsView {
    /// Back control for the compact descriptor pane. Escape is handled at the
    /// view root, so it works wherever focus sits inside the pane.
    fn compact_back(&self, cx: &Context<Self>) -> impl IntoElement {
        let p = self.palette;
        // The Back control is the first focusable surface of the compact
        // descriptor, so it must join the tab order; programmatic focus alone
        // would skip it when tabbing from the search field.
        let focus = self.back_focus.clone().tab_stop(true);
        let weak = cx.weak_entity();
        // The semantic focus ring paints four pixels outside the button. Inset the
        // composition so that ring stays inside the root's clipped edge.
        div()
            .flex_none()
            .w_full()
            .p_1()
            .border_b_1()
            .border_color(p.stroke)
            .child(
                self.accessibility
                    .button(
                        div()
                            .id("community-worlds-back")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .px_4()
                            .py_3()
                            .cursor_pointer()
                            .track_focus(&focus)
                            .hover(|style| style.bg(p.layer))
                            .on_click(cx.listener(|this, _, _, cx| this.leave_compact_detail(cx)))
                            .child(div().text_sm().font_semibold().child("Back to results"))
                            .child(div().text_xs().text_color(p.muted).child("Escape")),
                        "community-worlds-back".into(),
                        "Back to results. Escape also returns to the results list.",
                        Role::Button,
                        false,
                        None,
                        move |_, cx| {
                            let _ = weak.update(cx, |this, cx| this.leave_compact_detail(cx));
                        },
                    )
                    .with_focus(focus)
                    .with_focus_outline(p.ink()),
            )
    }
}

impl CommunityWorldsView {
    fn offer_row(
        &self,
        offer: &CommunityWorldOffer,
        selected: bool,
        focus: FocusHandle,
        previous: Option<(OfferId, FocusHandle)>,
        next: Option<(OfferId, FocusHandle)>,
        cx: &Context<Self>,
    ) -> Semantic {
        let p = self.palette;
        let title = clipped(offer.title(), MAX_TITLE_CHARS);
        let (creator, source) = row_attribution(offer);
        let kind = offer_kind_label(offer.kind());
        let label = row_label(offer);
        let element_id = SharedString::from(offer_element_id(offer.id()));
        let click_id = offer.id().clone();
        let key_id = offer.id().clone();

        let row = div()
            .id(element_id.clone())
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .border_1()
            .border_color(if selected { p.accent } else { rgba(0x00000000) })
            .bg(if selected { p.selected } else { p.surface })
            .cursor_pointer()
            .track_focus(&focus)
            .when(!selected, |row| row.hover(|style| style.bg(p.layer)))
            // `track_focus` moves focus on mouse down by default. Suppress that
            // default so pointer selection never pulls focus off the search
            // field in the split stage; the compact stage moves focus to its
            // Back control only after it opens the descriptor pane.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.activate(click_id.clone(), window, cx);
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "enter" | "space" => this.activate(key_id.clone(), window, cx),
                        "up" => {
                            let Some((id, target)) = &previous else {
                                return;
                            };
                            this.select_and_focus(id.clone(), target, window, cx);
                        }
                        "down" => {
                            let Some((id, target)) = &next else {
                                return;
                            };
                            this.select_and_focus(id.clone(), target, window, cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_semibold()
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px_2()
                            .py_1()
                            .bg(p.layer)
                            .border_1()
                            .border_color(p.stroke)
                            .text_xs()
                            .text_color(p.muted)
                            .child(kind),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_2()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.muted)
                    // Give each attribution its own flexed slot with a definite
                    // width. A single 100%-wide truncated line can be measured
                    // at zero inside this flex column and then cache a bare
                    // ellipsis; real flex slots keep short creator and source
                    // names intact and truncate only a slot that overflows.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("by {creator}")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .child(format!("from {source}")),
                    ),
            );

        let weak = cx.weak_entity();
        let action_id = offer.id().clone();
        self.accessibility
            .button(
                row,
                element_id.into(),
                label,
                Role::ListBoxOption,
                false,
                Some(selected),
                move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.activate(action_id.clone(), window, cx);
                    });
                },
            )
            .with_focus(focus)
            .with_focus_outline(p.ink())
            .within_scroller(&self.list_scroll)
    }
}

fn offer_matches(offer: &CommunityWorldOffer, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    [
        offer.title(),
        offer.creator(),
        offer.source(),
        offer_kind_label(offer.kind()),
    ]
    .iter()
    .any(|value| value.to_lowercase().contains(query))
}

/// Whether the current query and render cap still include this offer, so its
/// row is mounted when a queued focus callback runs.
fn offer_is_rendered(catalog: &CommunityWorldCatalog, query: &str, expected: &OfferId) -> bool {
    catalog
        .offers()
        .iter()
        .filter(|offer| offer_matches(offer, query))
        .take(MAX_RENDERED_ROWS)
        .any(|offer| offer.id() == expected)
}

fn offer_kind_label(kind: &CommunityWorldOfferKind) -> &'static str {
    match kind {
        CommunityWorldOfferKind::DownloadableJavaMap { .. } => "Downloadable Java map",
        CommunityWorldOfferKind::HostedJavaDestination { .. } => "Hosted Java destination",
        CommunityWorldOfferKind::InformationOnly => "Information only",
    }
}

/// Accept a merged catalog only when it belongs to the generation the caller
/// asked for and is not older than the one already shown. A refresh to a newer
/// expected generation is allowed; a late or mislabelled page is not.
fn accepts_generation(current: Generation, expected: Generation, incoming: Generation) -> bool {
    incoming == expected && incoming >= current
}

/// Whether the single compact pane is showing a descriptor instead of results.
fn shows_compact_detail(compact: bool, compact_detail: bool, has_selection: bool) -> bool {
    compact && compact_detail && has_selection
}

/// The focused row handle an accepted refresh is about to prune, if any.
///
/// This is read before withdrawn rows are pruned. Afterwards the view no
/// longer owns that handle in `row_focus`, so it could not distinguish the
/// abandoned row from unrelated external focus.
fn withdrawn_row_focus<H: PartialEq + Clone>(
    focused: Option<&H>,
    row_focus: &[(OfferId, H)],
    present: impl Fn(&OfferId) -> bool,
) -> Option<H> {
    let focused = focused?;
    row_focus
        .iter()
        .any(|(id, handle)| !present(id) && handle == focused)
        .then(|| H::clone(focused))
}

/// Whether a queued row-focus repair may move focus. Focus that was lost or
/// still sits on an owned, unmounted handle belongs to the repair. A mounted
/// control and any handle outside this view keep focus.
fn may_repair_row_focus<H: ?Sized>(
    current: Option<&H>,
    current_is_owned: bool,
    current_is_mounted: bool,
) -> bool {
    current.is_none() || (current_is_owned && !current_is_mounted)
}

/// Whether this view owns a focus handle, mounted or not. `abandoned` is the
/// handle a refresh withdrew before pruning its row; including it here is what
/// lets the single repair recognize its own focus after the prune.
fn focus_is_owned(
    handle: &FocusHandle,
    abandoned: Option<&FocusHandle>,
    search: &FocusHandle,
    detail: &FocusHandle,
    back: &FocusHandle,
    row_focus: &[(OfferId, FocusHandle)],
) -> bool {
    abandoned == Some(handle)
        || handle == search
        || handle == detail
        || handle == back
        || row_focus.iter().any(|(_, row)| row == handle)
}

/// Whether a focus handle still belongs to an element mounted in this frame.
/// The search field is in the header on every stage, the detail pane is hidden
/// only in compact results, Back exists only while the descriptor is open, and
/// a row is mounted only while the results list replaces that descriptor and
/// still passes the current query and render cap.
#[allow(clippy::too_many_arguments)]
fn focus_is_mounted(
    handle: &FocusHandle,
    search: &FocusHandle,
    detail: &FocusHandle,
    back: &FocusHandle,
    compact: bool,
    showing_detail: bool,
    row_focus: &[(OfferId, FocusHandle)],
    catalog: &CommunityWorldCatalog,
    query: &str,
) -> bool {
    handle == search
        || ((!compact || showing_detail) && handle == detail)
        || (showing_detail && handle == back)
        || (!showing_detail
            && row_focus
                .iter()
                .any(|(id, row)| row == handle && offer_is_rendered(catalog, query, id)))
}

/// Whether a queued row focus still targets the generation, rendered offer and
/// tracked roving handle that asked for it. A refresh can withdraw the offer
/// and drop its handle between rendering and the callback, and a query can hide
/// the row, so neither captured value is trusted without this check.
fn row_focus_still_applies<H: PartialEq>(
    expected_generation: Generation,
    catalog: &CommunityWorldCatalog,
    row_focus: &[(OfferId, H)],
    expected: &OfferId,
    expected_handle: &H,
    query: &str,
) -> bool {
    catalog.generation() >= expected_generation
        && offer_is_rendered(catalog, query, expected)
        && row_focus
            .iter()
            .any(|(id, handle)| id == expected && handle == expected_handle)
}

/// Whether the queued focus for the compact Back control still targets the
/// surface on screen. A withdrawn selection, a collapsed detail pane or a
/// switch back to the split stage all invalidate the request.
fn back_focus_still_applies(
    compact: bool,
    compact_detail: bool,
    selected: Option<&OfferId>,
    expected: &OfferId,
) -> bool {
    compact && compact_detail && selected == Some(expected)
}

/// A deterministic, collision-free element id for one offer.
///
/// The provider and item identities are length-prefixed, so a delimiter inside
/// either value cannot produce the same id as a different pair. Formatting raw
/// `provider:item` would collide for provider `a:b` with item `c` and provider
/// `a` with item `b:c`, which would merge two rows into one semantic node.
fn offer_element_id(id: &OfferId) -> String {
    let provider = id.provider().as_str();
    let item = id.item().as_str();
    format!(
        "community-world-{}-{provider}-{}-{item}",
        provider.len(),
        item.len(),
    )
}

/// The row's accessible name keeps the supplied text (bounded separately from
/// the visual row clip) and includes the kind-specific fact.
fn row_label(offer: &CommunityWorldOffer) -> String {
    let (fact_label, fact_value) = kind_fact(offer.kind());
    clipped(
        &format!(
            "{}, {}, by {}, from {}. {fact_label}: {fact_value}",
            offer.title(),
            offer_kind_label(offer.kind()),
            offer.creator(),
            offer.source(),
        ),
        MAX_SEMANTIC_CHARS,
    )
}

/// The visible fact for a downloadable offer is its host only. Path and query
/// are deliberately omitted because a download URL can carry transient tokens.
/// A hosted address is reduced to its authority for the same reason: the model
/// performs no address validation, so an adapter string can carry userinfo,
/// path or query tokens.
fn kind_fact(kind: &CommunityWorldOfferKind) -> (&'static str, String) {
    match kind {
        CommunityWorldOfferKind::DownloadableJavaMap { origin } => {
            ("Archive host", display_authority(origin.as_str()))
        }
        CommunityWorldOfferKind::HostedJavaDestination { address } => {
            ("Declared address", display_authority(address))
        }
        CommunityWorldOfferKind::InformationOnly => {
            ("Descriptor", "Provider metadata only".to_owned())
        }
    }
}

/// Reduce an unvalidated URL-like string to a display-safe authority.
///
/// Only a scheme at the very start of the value is recognised, so a `://`
/// later in a path or query cannot choose a different host. The catalog model
/// treats the value as opaque provider text, so the view also drops userinfo,
/// path, query and fragment, and removes control characters before display.
/// Ports remain part of the authority.
fn display_authority(value: &str) -> String {
    let trimmed = value.trim();
    let authority = strip_leading_scheme(trimmed)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    // Userinfo is everything before the last `@` in the authority; dropping it
    // keeps credentials out of every rendered and semantic string.
    let host = authority.rsplit('@').next().unwrap_or_default();
    host.chars()
        .filter(|character| !character.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Strip a leading `scheme://` only.
///
/// A scheme is ASCII alpha followed by ASCII alphanumerics, `+`, `-` or `.`.
/// Anything after the authority is path data and is never inspected for a
/// scheme.
fn strip_leading_scheme(value: &str) -> &str {
    let bytes = value.as_bytes();
    let Some(first) = bytes.first() else {
        return value;
    };
    if !first.is_ascii_alphabetic() {
        return value;
    }
    let mut index = 1;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'+' | b'-' | b'.'))
    {
        index += 1;
    }
    if bytes.get(index) == Some(&b':')
        && bytes.get(index + 1) == Some(&b'/')
        && bytes.get(index + 2) == Some(&b'/')
    {
        &value[index + 3..]
    } else {
        value
    }
}

fn kind_note(kind: &CommunityWorldOfferKind) -> &'static str {
    match kind {
        CommunityWorldOfferKind::DownloadableJavaMap { .. } => {
            "The offer names a downloadable Java map. This view does not download or install it."
        }
        CommunityWorldOfferKind::HostedJavaDestination { .. } => {
            "The offer names a hosted Java destination. This view does not connect to it."
        }
        CommunityWorldOfferKind::InformationOnly => {
            "The offer declares neither a download nor an address."
        }
    }
}

fn clipped(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let mut text: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

/// Visible row attribution keeps creator and source as distinct values. Each is
/// pre-bounded so a pathological provider string cannot grow the semantic row
/// without limit; the row's flex slots handle the final pixel truncation.
fn row_attribution(offer: &CommunityWorldOffer) -> (String, String) {
    (
        clipped(offer.creator(), MAX_ATTRIBUTION_CHARS),
        clipped(offer.source(), MAX_ATTRIBUTION_CHARS),
    )
}

fn result_summary(total: usize, matched: usize, query: &str) -> String {
    let query = clipped(query, MAX_QUERY_CHARS);
    if query.is_empty() {
        format!("Query: all · {total} offered descriptors")
    } else {
        format!("Query: “{query}” · {matched} of {total} offered descriptors match")
    }
}

fn truncation_note(shown: usize, matched: usize, p: Palette) -> Div {
    div()
        .px_3()
        .py_2()
        .text_xs()
        .text_color(p.muted)
        .whitespace_normal()
        .child(format!(
            "Showing the first {shown} of {matched} matches. Narrow the search to see the rest."
        ))
}

fn detail_panel(accessibility: &Accessibility, offer: &CommunityWorldOffer, p: Palette) -> Div {
    let title = clipped(offer.title(), MAX_DETAIL_CHARS);
    let (fact_label, fact_value) = kind_fact(offer.kind());
    let note = format!(
        "{} Source attribution is the provider page's own text.",
        kind_note(offer.kind())
    );
    div()
        .flex()
        .flex_col()
        .gap_3()
        .w_full()
        .min_w_0()
        .p_4()
        .child(
            accessibility.text(
                div()
                    .w_full()
                    .min_w_0()
                    .text_lg()
                    .font_semibold()
                    .whitespace_normal()
                    .child(title.clone()),
                "community-worlds-detail-title",
                clipped(offer.title(), MAX_SEMANTIC_CHARS),
                Role::Heading,
            ),
        )
        .child(property(
            accessibility,
            "community-worlds-type",
            "Offer type",
            offer_kind_label(offer.kind()),
            p,
        ))
        .child(property(
            accessibility,
            "community-worlds-creator",
            "Creator",
            offer.creator().to_owned(),
            p,
        ))
        .child(property(
            accessibility,
            "community-worlds-source",
            "Source",
            offer.source().to_owned(),
            p,
        ))
        .child(property(
            accessibility,
            "community-worlds-fact",
            fact_label,
            clipped(&fact_value, MAX_FACT_CHARS),
            p,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w_full()
                .min_w_0()
                .pt_2()
                .border_t_1()
                .border_color(p.stroke)
                .child(
                    accessibility.text(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .whitespace_normal()
                            .child(note.clone()),
                        "community-worlds-note",
                        note,
                        Role::Note,
                    ),
                ),
        )
}

fn property(
    accessibility: &Accessibility,
    id: &'static str,
    label: &'static str,
    value: impl Into<SharedString>,
    p: Palette,
) -> Semantic {
    let value = value.into();
    // Property values follow the property-list pattern: the visible value wraps
    // instead of truncating, and the semantic node carries the supplied text.
    let display = clipped(value.as_ref(), MAX_DETAIL_CHARS);
    accessibility.text(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .min_w_0()
            .child(div().text_xs().text_color(p.muted).child(label))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .whitespace_normal()
                    .child(display),
            ),
        id,
        clipped(&format!("{label}: {value}"), MAX_SEMANTIC_CHARS),
        Role::Label,
    )
}

/// A bounded view of rejected provider reasons. The banner is outside the
/// result scroller, so it never renders one row per page (the merge accepts up
/// to 32): the first few are named and the rest are counted.
fn partial_reasons(errors: &[SourceError]) -> (Vec<String>, usize) {
    let lines = errors
        .iter()
        .take(MAX_PARTIAL_REASONS)
        .map(|error| {
            format!(
                "{} · {}",
                clipped(error.provider().as_str(), MAX_ATTRIBUTION_CHARS),
                error.reason()
            )
        })
        .collect();
    (lines, errors.len().saturating_sub(MAX_PARTIAL_REASONS))
}

/// The bounded semantic text for the partial banner.
///
/// The omitted-page count is placed before the named reasons so the
/// `MAX_SEMANTIC_CHARS` clip can never remove it: the reasons are the only
/// variable-length part after it.
fn partial_label(reasons: &[String], remaining: usize) -> String {
    let mut label = String::from(
        "Partial provider result. Some supplied provider pages were rejected. Their offers are not shown; offers below come only from valid pages.",
    );
    if remaining > 0 {
        label.push_str(&format!(
            " {remaining} more rejected provider pages are not named."
        ));
    }
    for reason in reasons {
        label.push(' ');
        label.push_str(reason);
    }
    clipped(&label, MAX_SEMANTIC_CHARS)
}

fn partial_banner(
    accessibility: &Accessibility,
    catalog: &CommunityWorldCatalog,
    p: Palette,
) -> Option<Semantic> {
    let errors = catalog.source_errors();
    if errors.is_empty() {
        return None;
    }
    let (reasons, remaining) = partial_reasons(errors);
    let label = partial_label(&reasons, remaining);
    let banner = div()
        .flex()
        .flex_col()
        .flex_none()
        .max_h(px(160.))
        .gap_1()
        .px_4()
        .py_3()
        .id("community-worlds-partial-scroll")
        .overflow_y_scroll()
        .bg(p.layer)
        .border_b_1()
        .border_color(p.stroke)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(6.)).bg(p.warning))
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .child("Partial provider result"),
                ),
        )
        // The heading and the bounded reasons carry the state; one short
        // sentence avoids restating the rejected-page rule twice.
        .child(
            div()
                .text_xs()
                .text_color(p.muted)
                .whitespace_normal()
                .child("Only valid provider pages contribute offers below."),
        )
        .children(reasons.into_iter().map(|reason| {
            div()
                .text_xs()
                .text_color(p.muted)
                .whitespace_normal()
                .child(reason)
        }))
        .when(remaining > 0, |banner| {
            banner.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .whitespace_normal()
                    .child(format!("and {remaining} more rejected provider pages.",)),
            )
        });
    Some(accessibility.text(banner, "community-worlds-partial", label, Role::Status))
}

/// The heading and detail for an empty result set.
///
/// The catalog reports rejected pages but not how many accepted pages were
/// supplied, so an empty offer list with rejections cannot be proven to mean
/// "every page was rejected". The message therefore reports the rejection count
/// and the absence of accepted offers without claiming which case occurred.
fn empty_list_text(total: usize, query: &str, rejected: usize) -> (String, String) {
    let query = clipped(query, MAX_QUERY_CHARS);
    if total == 0 {
        if rejected > 0 {
            let rejected = if rejected == 1 {
                "1 provider page was rejected".to_owned()
            } else {
                format!("{rejected} provider pages were rejected")
            };
            (
                "No offers from supplied pages".to_owned(),
                format!("{rejected}; accepted pages, if any, supplied no offers."),
            )
        } else {
            (
                "No community world offers".to_owned(),
                "The supplied provider pages contained no offers.".to_owned(),
            )
        }
    } else {
        // With at least one offer an empty query always matches; reaching this
        // branch means the query filtered every result.
        (
            format!("No offers match “{query}”"),
            "This local search covers title, creator, source and offer type. Clear the search to see every offered descriptor."
                .to_owned(),
        )
    }
}

fn empty_list(
    accessibility: &Accessibility,
    total: usize,
    query: &str,
    rejected: usize,
    p: Palette,
) -> Semantic {
    let (heading, detail) = empty_list_text(total, query, rejected);
    accessibility.text(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .min_w_0()
            .p_3()
            .border_1()
            .border_color(p.stroke)
            .bg(p.layer)
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .whitespace_normal()
                    .child(heading.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .whitespace_normal()
                    .child(detail.clone()),
            ),
        "community-worlds-empty",
        format!("{heading}. {detail}"),
        Role::Status,
    )
}

fn empty_detail(
    accessibility: &Accessibility,
    total: usize,
    matched: usize,
    p: Palette,
) -> Semantic {
    // A filtered-out selection keeps its detail bound above, so this message is
    // only shown when nothing is selected.
    let message = if total == 0 {
        "There is no descriptor to inspect."
    } else if matched == 0 {
        "No matching result is available to inspect. Clear the search to see every offered descriptor."
    } else {
        "Select a result to inspect its descriptor."
    };
    accessibility.text(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_4()
            .child(div().text_sm().font_semibold().child("Detail"))
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .whitespace_normal()
                    .child(message),
            ),
        "community-worlds-empty-detail",
        format!("Detail. {message}"),
        Role::Status,
    )
}

/// Inline synthetic data for reviewing the component before provider
/// integration. One page is deliberately rejected so the partial-provider
/// state is visible; the remaining pages contribute ordinary descriptors.
/// Construct the view with `fixture = true` for this catalog; it is not a
/// provider result.
///
/// Available only to unit tests and the explicitly opt-in
/// `dev-community-worlds-review` Cargo feature. Production builds cannot
/// construct synthetic catalogs through this module.
#[cfg(any(test, feature = "dev-community-worlds-review"))]
fn synthetic_pages() -> (Generation, Vec<ProviderPage>) {
    let generation = Generation::new(7);
    let alpha = ProviderPage::new(
        ProviderId::new("alpha"),
        generation,
        "Alpha Worlds",
        vec![
            ProviderOffer::new(
                ItemId::new("forest-walk"),
                "Forest Walk",
                "Alder Studio",
                CommunityWorldOfferKind::DownloadableJavaMap {
                    origin: FileOrigin::https(
                        "https://alpha.example.invalid/forest-walk.zip?edition=java",
                    )
                    .expect("synthetic fixture uses a valid HTTPS origin"),
                },
            ),
            ProviderOffer::new(
                ItemId::new("alpha-harbour"),
                "Alpha Harbour",
                "Alpha Builders",
                CommunityWorldOfferKind::HostedJavaDestination {
                    address: "play.alpha.example.invalid:25566".to_owned(),
                },
            ),
            ProviderOffer::new(
                ItemId::new("alpha-notes"),
                "Build notes",
                "Alder Studio",
                CommunityWorldOfferKind::InformationOnly,
            ),
        ],
    );
    let beta = ProviderPage::new(
        ProviderId::new("beta"),
        generation,
        "Beta Worlds",
        vec![
            ProviderOffer::new(
                ItemId::new("beta-ridge"),
                "Beta Ridge",
                "Birch Collective",
                CommunityWorldOfferKind::HostedJavaDestination {
                    address: "play.beta.example.invalid".to_owned(),
                },
            ),
            ProviderOffer::new(
                ItemId::new("beta-notes"),
                "Beta notes",
                "Birch Collective",
                CommunityWorldOfferKind::InformationOnly,
            ),
        ],
    );
    let rejected = ProviderPage::new(
        ProviderId::new("gamma"),
        generation,
        "Gamma Worlds",
        vec![
            ProviderOffer::new(
                ItemId::new("duplicate-note"),
                "Duplicate one",
                "Cedar Studio",
                CommunityWorldOfferKind::InformationOnly,
            ),
            ProviderOffer::new(
                ItemId::new("duplicate-note"),
                "Duplicate two",
                "Cedar Studio",
                CommunityWorldOfferKind::InformationOnly,
            ),
        ],
    );
    (generation, vec![alpha, beta, rejected])
}

/// The ordinary synthetic catalog used by the review entry.
#[cfg(any(test, feature = "dev-community-worlds-review"))]
pub fn synthetic_catalog() -> CommunityWorldCatalog {
    let (generation, pages) = synthetic_pages();
    merge_provider_pages(generation, &pages)
        .expect("synthetic pages share one generation and distinct providers")
}

/// A same-generation catalog with one provider item withdrawn. The review entry
/// swaps between this and [`synthetic_catalog`] to exercise withdrawal,
/// selection retention and focus repair without a provider request.
#[cfg(any(test, feature = "dev-community-worlds-review"))]
pub fn synthetic_catalog_without(item: &str) -> CommunityWorldCatalog {
    let (generation, pages) = synthetic_pages();
    let pages = pages
        .into_iter()
        .map(|page| {
            let offers = page
                .offers()
                .iter()
                .filter(|offer| offer.item().as_str() != item)
                .cloned()
                .collect();
            ProviderPage::new(
                page.provider().clone(),
                page.generation(),
                page.source().to_owned(),
                offers,
            )
        })
        .collect::<Vec<_>>();
    merge_provider_pages(generation, &pages)
        .expect("synthetic pages share one generation and distinct providers")
}

/// An inline empty merge for reviewing the empty state. Construct the view with
/// `fixture = true` for this catalog.
///
/// Available only to unit tests and the explicitly opt-in
/// `dev-community-worlds-review` Cargo feature.
#[cfg(any(test, feature = "dev-community-worlds-review"))]
pub fn synthetic_empty_catalog() -> CommunityWorldCatalog {
    merge_provider_pages(Generation::new(0), &[]).expect("an empty merge is valid")
}

/// A fixture for long-name, wrapped-value and address-privacy review. The
/// hosted address deliberately carries userinfo, a path and a query token so
/// the view's authority reduction is exercised by an actual render.
#[cfg(any(test, feature = "dev-community-worlds-review"))]
pub fn synthetic_long_name_catalog() -> CommunityWorldCatalog {
    let generation = Generation::new(8);
    let long_title = format!(
        "{}Long synthetic world name for wrapping review",
        "Forest ".repeat(18)
    );
    let long_creator = format!("{}Collective", "Alder Studio ".repeat(6));
    let page = ProviderPage::new(
        ProviderId::new("delta"),
        generation,
        "Delta Worlds · synthetic long attribution",
        vec![
            ProviderOffer::new(
                ItemId::new("long-name"),
                long_title,
                long_creator,
                CommunityWorldOfferKind::HostedJavaDestination {
                    address:
                        "https://reviewer:secret@play.delta.example.invalid:25566/join?token=synthetic"
                            .to_owned(),
                },
            ),
            ProviderOffer::new(
                ItemId::new("long-name-notes"),
                "Long-name companion notes",
                "Alder Studio",
                CommunityWorldOfferKind::InformationOnly,
            ),
        ],
    );
    merge_provider_pages(generation, &[page]).expect("the long-name page is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_catalog::community_worlds::{MAX_PROVIDER_PAGES, PageError};

    // These tests cover the refresh capture and the queued repair decisions.
    // GPUI's `Window` is not constructed here, so the end-to-end caller
    // sequence (focus a row, swap in a catalog without it, wait a frame) still
    // needs a native review run with `--states`; the crate has no GPUI test
    // fixture to drive frames.

    /// The synthetic offers relabelled to another generation, as a later
    /// accepted refresh would deliver them.
    fn synthetic_catalog_at(generation: Generation) -> CommunityWorldCatalog {
        let (_, pages) = synthetic_pages();
        let pages = pages
            .into_iter()
            .map(|page| {
                ProviderPage::new(
                    page.provider().clone(),
                    generation,
                    page.source().to_owned(),
                    page.offers().to_vec(),
                )
            })
            .collect::<Vec<_>>();
        merge_provider_pages(generation, &pages).expect("synthetic pages merge")
    }

    #[test]
    fn query_matches_real_descriptor_fields() {
        let catalog = synthetic_catalog();
        assert!(
            catalog
                .offers()
                .iter()
                .any(|offer| offer_matches(offer, "forest"))
        );
        assert!(
            catalog
                .offers()
                .iter()
                .any(|offer| offer_matches(offer, "alder"))
        );
        assert!(
            catalog
                .offers()
                .iter()
                .any(|offer| offer_matches(offer, "beta worlds"))
        );
        assert!(
            catalog
                .offers()
                .iter()
                .any(|offer| offer_matches(offer, "hosted java destination"))
        );
        assert!(
            !catalog
                .offers()
                .iter()
                .any(|offer| offer_matches(offer, "alpha-harbour"))
        );
        assert!(
            !catalog
                .offers()
                .iter()
                .any(|offer| offer_matches(offer, "missing"))
        );
    }

    #[test]
    fn kind_labels_name_supported_descriptor_forms() {
        assert_eq!(
            offer_kind_label(&CommunityWorldOfferKind::DownloadableJavaMap {
                origin: FileOrigin::https("https://example.invalid/map.zip").unwrap(),
            }),
            "Downloadable Java map"
        );
        assert_eq!(
            offer_kind_label(&CommunityWorldOfferKind::HostedJavaDestination {
                address: "play.example.invalid".to_owned(),
            }),
            "Hosted Java destination"
        );
        assert_eq!(
            offer_kind_label(&CommunityWorldOfferKind::InformationOnly),
            "Information only"
        );
    }

    #[test]
    fn download_fact_omits_path_and_query() {
        let kind = CommunityWorldOfferKind::DownloadableJavaMap {
            origin: FileOrigin::https(
                "https://alpha.example.invalid/forest-walk.zip?edition=java&token=synthetic",
            )
            .unwrap(),
        };
        let (label, value) = kind_fact(&kind);
        assert_eq!(label, "Archive host");
        assert_eq!(value, "alpha.example.invalid");
        assert!(!value.contains("forest-walk"));
        assert!(!value.contains("token"));
    }

    #[test]
    fn text_is_clipped_with_a_visible_marker() {
        assert_eq!(clipped("short", 8), "short");
        assert_eq!(clipped("abcdefghij", 4), "abcd…");
        assert_eq!(clipped("abcdefghij", 4).chars().count(), 5);
    }

    #[test]
    fn short_row_attribution_keeps_creator_and_source_intact() {
        let catalog = synthetic_catalog();
        let offer = catalog
            .offers()
            .iter()
            .find(|offer| offer.title() == "Forest Walk")
            .expect("the synthetic catalog contains Forest Walk");
        let (creator, source) = row_attribution(offer);
        assert_eq!(creator, "Alder Studio");
        assert_eq!(source, "Alpha Worlds");
        assert!(!creator.ends_with('…'));
        assert!(!source.ends_with('…'));
    }

    #[test]
    fn fixture_keeps_valid_offers_and_reports_one_rejected_source() {
        let catalog = synthetic_catalog();
        assert_eq!(catalog.offers().len(), 5);
        assert!(!catalog.all_supplied_pages_valid());
        assert_eq!(catalog.source_errors().len(), 1);
        assert_eq!(catalog.source_errors()[0].provider().as_str(), "gamma");
        assert_eq!(
            catalog.source_errors()[0].reason(),
            PageError::DuplicateItemId
        );
        assert!(
            catalog
                .offers()
                .windows(2)
                .all(|pair| pair[0].id() < pair[1].id())
        );
    }

    #[test]
    fn summary_names_the_current_query_and_counts() {
        assert_eq!(
            result_summary(5, 5, ""),
            "Query: all · 5 offered descriptors"
        );
        assert_eq!(
            result_summary(5, 2, "forest"),
            "Query: “forest” · 2 of 5 offered descriptors match"
        );
    }

    #[test]
    fn empty_fixture_has_no_offers_and_no_source_errors() {
        let catalog = synthetic_empty_catalog();
        assert!(catalog.offers().is_empty());
        assert!(catalog.source_errors().is_empty());
        assert!(catalog.all_supplied_pages_valid());
    }

    #[test]
    fn hosted_fact_shows_only_the_authority() {
        let kind = CommunityWorldOfferKind::HostedJavaDestination {
            address: "https://reviewer:secret@play.example.invalid:25566/join?token=synthetic"
                .to_owned(),
        };
        let (label, value) = kind_fact(&kind);
        assert_eq!(label, "Declared address");
        assert_eq!(value, "play.example.invalid:25566");
        assert!(!value.contains("secret"));
        assert!(!value.contains("token"));
        assert!(!value.contains('/'));
    }

    #[test]
    fn hosted_fact_removes_control_characters() {
        let kind = CommunityWorldOfferKind::HostedJavaDestination {
            address: "play.example.invalid\u{0}:25566\n".to_owned(),
        };
        assert_eq!(kind_fact(&kind).1, "play.example.invalid:25566");
    }

    #[test]
    fn generation_guard_rejects_stale_and_mislabelled_catalogs() {
        let current = Generation::new(7);
        assert!(accepts_generation(
            current,
            Generation::new(7),
            Generation::new(7)
        ));
        assert!(accepts_generation(
            current,
            Generation::new(8),
            Generation::new(8)
        ));
        assert!(!accepts_generation(
            current,
            Generation::new(7),
            Generation::new(6)
        ));
        assert!(!accepts_generation(
            current,
            Generation::new(7),
            Generation::new(8)
        ));
        assert!(!accepts_generation(
            current,
            Generation::new(6),
            Generation::new(6)
        ));
    }

    #[test]
    fn withdrawal_fixture_is_the_same_generation_without_one_item() {
        let catalog = synthetic_catalog_without("beta-ridge");
        assert_eq!(catalog.generation(), Generation::new(7));
        assert_eq!(catalog.offers().len(), 4);
        assert!(
            !catalog
                .offers()
                .iter()
                .any(|offer| offer.id().item().as_str() == "beta-ridge")
        );
        assert_eq!(catalog.source_errors().len(), 1);
    }

    #[test]
    fn partial_reasons_are_capped_with_a_remainder() {
        let pages = (0..5)
            .map(|index| {
                ProviderPage::new(
                    ProviderId::new(format!("provider-{index}")),
                    Generation::new(1),
                    "Synthetic",
                    vec![
                        ProviderOffer::new(
                            ItemId::new("same"),
                            "One",
                            "Maker",
                            CommunityWorldOfferKind::InformationOnly,
                        ),
                        ProviderOffer::new(
                            ItemId::new("same"),
                            "Two",
                            "Maker",
                            CommunityWorldOfferKind::InformationOnly,
                        ),
                    ],
                )
            })
            .collect::<Vec<_>>();
        let catalog = merge_provider_pages(Generation::new(1), &pages).unwrap();
        let (reasons, remaining) = partial_reasons(catalog.source_errors());
        assert_eq!(reasons.len(), MAX_PARTIAL_REASONS);
        assert_eq!(remaining, 2);
    }

    #[test]
    fn long_name_fixture_reaches_wrapped_detail_and_semantics() {
        let catalog = synthetic_long_name_catalog();
        let offer = catalog
            .offers()
            .iter()
            .find(|offer| offer.title().chars().count() > MAX_TITLE_CHARS)
            .expect("the long-name fixture has a title beyond the row clip");

        // The visual row clip still marks truncation, while the detail value and
        // accessible name keep the supplied text.
        assert!(clipped(offer.title(), MAX_TITLE_CHARS).ends_with('…'));
        assert_eq!(clipped(offer.title(), MAX_DETAIL_CHARS), offer.title());

        let label = row_label(offer);
        assert!(label.contains(offer.title()));
        assert!(label.contains("Declared address"));
        assert!(label.contains("play.delta.example.invalid:25566"));
        assert!(!label.contains("secret"));
        assert!(!label.contains("token"));
    }

    #[test]
    fn queued_back_focus_requires_the_same_open_compact_detail() {
        let catalog = synthetic_catalog();
        let first = catalog.offers()[0].id().clone();
        let second = catalog.offers()[1].id().clone();

        assert!(back_focus_still_applies(true, true, Some(&first), &first));
        // A withdrawn or replaced selection invalidates the request.
        assert!(!back_focus_still_applies(true, true, None, &first));
        assert!(!back_focus_still_applies(true, true, Some(&second), &first));
        // Collapsing the detail pane or leaving the compact stage does too.
        assert!(!back_focus_still_applies(true, false, Some(&first), &first));
        assert!(!back_focus_still_applies(false, true, Some(&first), &first));
    }

    #[test]
    fn refresh_captures_withdrawn_row_focus_before_pruning() {
        let catalog = synthetic_catalog();
        let beta = catalog
            .offers()
            .iter()
            .find(|offer| offer.id().item().as_str() == "beta-ridge")
            .expect("the synthetic catalog contains beta-ridge")
            .id()
            .clone();
        let first = catalog.offers()[0].id().clone();
        let tracked = vec![(first.clone(), "row"), (beta.clone(), "beta")];
        let present = |id: &OfferId| catalog.offers().iter().any(|offer| offer.id() == id);
        let without_beta = |id: &OfferId| present(id) && id != &beta;

        // The focused row is about to be pruned, so its exact handle survives
        // in the repair state even though `row_focus` will forget it.
        assert_eq!(
            withdrawn_row_focus(Some(&"beta"), &tracked, without_beta),
            Some("beta")
        );
        // A row this refresh retains is not abandoned.
        assert_eq!(
            withdrawn_row_focus(Some(&"row"), &tracked, without_beta),
            None
        );
        // Unrelated external focus is never captured, even while a row goes.
        assert_eq!(
            withdrawn_row_focus(Some(&"outside"), &tracked, without_beta),
            None
        );
    }

    #[test]
    fn queued_row_focus_revalidates_generation_catalog_rendered_row_and_handle() {
        let catalog = synthetic_catalog();
        let withdrawn = synthetic_catalog_without("beta-ridge");
        let generation = catalog.generation();
        let first = catalog.offers()[0].id().clone();
        let second = catalog.offers()[1].id().clone();
        let withdrawn_id = catalog
            .offers()
            .iter()
            .find(|offer| offer.id().item().as_str() == "beta-ridge")
            .expect("the synthetic catalog contains beta-ridge")
            .id()
            .clone();
        let tracked = vec![
            (first.clone(), "handle-first"),
            (second.clone(), "handle-second"),
            (withdrawn_id.clone(), "handle-withdrawn"),
        ];

        assert!(row_focus_still_applies(
            generation,
            &catalog,
            &tracked,
            &first,
            &"handle-first",
            "",
        ));
        // A same-generation refresh withdrew the offer and dropped its handle
        // after the frame queued focus. The captured handle must not land.
        assert!(!row_focus_still_applies(
            generation,
            &withdrawn,
            &tracked,
            &withdrawn_id,
            &"handle-withdrawn",
            "",
        ));
        // A retained identity paired with a different tracked handle is stale.
        assert!(!row_focus_still_applies(
            generation,
            &catalog,
            &tracked,
            &first,
            &"handle-second",
            "",
        ));
        // A retained offer whose row handle was dropped is stale as well.
        assert!(!row_focus_still_applies(
            generation,
            &catalog,
            &[],
            &first,
            &"handle-first",
            "",
        ));
        // A query change can hide the destination before the callback.
        assert!(
            !row_focus_still_applies(
                generation,
                &catalog,
                &tracked,
                &first,
                &"handle-first",
                "beta",
            ),
            "beta should hide Forest Walk while keeping Beta Ridge rendered"
        );
        assert!(
            offer_is_rendered(&catalog, "beta", &withdrawn_id),
            "beta should keep a different row rendered"
        );
        // A retained offer and handle survive a later accepted generation.
        let newer = synthetic_catalog_at(Generation::new(generation.get() + 1));
        assert!(row_focus_still_applies(
            generation,
            &newer,
            &tracked,
            &first,
            &"handle-first",
            "",
        ));
        // A request queued for a generation the catalog has not reached yet
        // does not follow an older catalog.
        assert!(!row_focus_still_applies(
            Generation::new(generation.get() + 1),
            &catalog,
            &tracked,
            &first,
            &"handle-first",
            "",
        ));
    }

    #[test]
    fn queued_row_repair_holds_mounted_and_external_focus() {
        // Focus was lost while the repair was queued, so the repair owns it.
        assert!(may_repair_row_focus(None::<&str>, false, false));
        // The refresh withdrew the focused row; the captured handle is owned
        // even though `row_focus` no longer tracks it.
        assert!(may_repair_row_focus(Some("withdrawn"), true, false));
        // Any mounted control now owns focus, including the user's later
        // choice after the repair was queued.
        assert!(!may_repair_row_focus(Some("search"), true, true));
        assert!(!may_repair_row_focus(Some("row"), true, true));
        // An unmounted handle outside this view is not this repair's to move.
        assert!(!may_repair_row_focus(Some("outside"), false, false));
        assert!(!may_repair_row_focus(Some("outside"), false, true));
    }

    #[test]
    fn queued_row_focus_requires_the_row_to_still_render() {
        let catalog = synthetic_catalog();
        let forest = catalog
            .offers()
            .iter()
            .find(|offer| offer.title() == "Forest Walk")
            .expect("the synthetic catalog contains Forest Walk")
            .id()
            .clone();

        assert!(offer_is_rendered(&catalog, "", &forest));
        assert!(offer_is_rendered(&catalog, "forest", &forest));
        // The query changed before the callback, so the row is no longer
        // mounted and focus must use the fallback instead.
        assert!(!offer_is_rendered(&catalog, "harbour", &forest));
    }

    #[test]
    fn compact_detail_only_shows_with_a_selection() {
        // Results in the compact or split stage use the always-mounted search.
        assert!(!shows_compact_detail(true, false, true));
        assert!(!shows_compact_detail(false, true, true));
        // Open compact descriptor: Back replaces the results list.
        assert!(shows_compact_detail(true, true, true));
        // A detail flag without a selection does not mount that pane.
        assert!(!shows_compact_detail(true, true, false));
    }

    #[test]
    fn element_ids_do_not_collide_across_provider_item_delimiters() {
        let generation = Generation::new(1);
        let pages = [
            ProviderPage::new(
                ProviderId::new("a:b"),
                generation,
                "Synthetic",
                vec![ProviderOffer::new(
                    ItemId::new("c"),
                    "First",
                    "Maker",
                    CommunityWorldOfferKind::InformationOnly,
                )],
            ),
            ProviderPage::new(
                ProviderId::new("a"),
                generation,
                "Synthetic",
                vec![ProviderOffer::new(
                    ItemId::new("b:c"),
                    "Second",
                    "Maker",
                    CommunityWorldOfferKind::InformationOnly,
                )],
            ),
        ];
        let catalog = merge_provider_pages(generation, &pages).unwrap();
        assert_eq!(catalog.offers().len(), 2);
        // Raw `provider:item` display is ambiguous for these identities.
        assert_eq!(
            catalog.offers()[0].id().to_string(),
            catalog.offers()[1].id().to_string()
        );

        let ids = catalog
            .offers()
            .iter()
            .map(|offer| offer_element_id(offer.id()))
            .collect::<Vec<_>>();
        assert_ne!(ids[0], ids[1]);
        assert!(ids.iter().all(|id| id.starts_with("community-world-")));
    }

    #[test]
    fn download_host_never_renders_url_userinfo() {
        let kind = CommunityWorldOfferKind::DownloadableJavaMap {
            origin: FileOrigin::declared(
                "ftp://reviewer:secret@alpha.example.invalid/map.zip?token=synthetic",
            )
            .unwrap(),
        };
        let (label, value) = kind_fact(&kind);
        assert_eq!(label, "Archive host");
        assert_eq!(value, "alpha.example.invalid");
        assert!(!value.contains("reviewer"));
        assert!(!value.contains("secret"));
        assert!(!value.contains("token"));
    }

    #[test]
    fn authority_uses_only_a_leading_scheme() {
        assert_eq!(
            display_authority("HTTPS://play.example.invalid:25566/join"),
            "play.example.invalid:25566"
        );
        assert_eq!(
            display_authority("reviewer:secret@play.example.invalid"),
            "play.example.invalid"
        );
        // A `://` later in the path or query must not choose the host, and its
        // userinfo must never reach the rendered authority.
        assert_eq!(
            display_authority("play.example.invalid/redirect://reviewer:secret@evil.example"),
            "play.example.invalid"
        );
        assert_eq!(
            display_authority("play.example.invalid?next=https://reviewer:secret@evil.example"),
            "play.example.invalid"
        );
    }

    #[test]
    fn partial_label_keeps_the_omitted_count_when_clipped() {
        let pages = (0..MAX_PROVIDER_PAGES)
            .map(|index| {
                ProviderPage::new(
                    ProviderId::new(format!("provider-{index}-{}", "x".repeat(80))),
                    Generation::new(1),
                    "Synthetic",
                    vec![
                        ProviderOffer::new(
                            ItemId::new("same"),
                            "One",
                            "Maker",
                            CommunityWorldOfferKind::InformationOnly,
                        ),
                        ProviderOffer::new(
                            ItemId::new("same"),
                            "Two",
                            "Maker",
                            CommunityWorldOfferKind::InformationOnly,
                        ),
                    ],
                )
            })
            .collect::<Vec<_>>();
        let catalog = merge_provider_pages(Generation::new(1), &pages).unwrap();
        let (reasons, remaining) = partial_reasons(catalog.source_errors());
        assert_eq!(remaining, MAX_PROVIDER_PAGES - MAX_PARTIAL_REASONS);

        let label = partial_label(&reasons, remaining);
        assert!(label.starts_with("Partial provider result."));
        assert!(
            label.contains(&format!(
                "{remaining} more rejected provider pages are not named."
            )),
            "the omitted-page count must survive clipping: {label}"
        );
        assert!(label.chars().count() <= MAX_SEMANTIC_CHARS + 1);
    }

    #[test]
    fn empty_state_distinguishes_accepted_empty_pages_from_rejections() {
        // One accepted page supplies no offers and another page is rejected.
        // The catalog cannot prove that every page was rejected, so the empty
        // message must not claim it.
        let generation = Generation::new(3);
        let accepted_empty = ProviderPage::new(
            ProviderId::new("empty"),
            generation,
            "Empty Worlds",
            Vec::new(),
        );
        let rejected = ProviderPage::new(
            ProviderId::new("rejected"),
            generation,
            "Rejected Worlds",
            vec![
                ProviderOffer::new(
                    ItemId::new("same"),
                    "One",
                    "Maker",
                    CommunityWorldOfferKind::InformationOnly,
                ),
                ProviderOffer::new(
                    ItemId::new("same"),
                    "Two",
                    "Maker",
                    CommunityWorldOfferKind::InformationOnly,
                ),
            ],
        );
        let catalog = merge_provider_pages(generation, &[accepted_empty, rejected]).unwrap();
        assert!(catalog.offers().is_empty());
        assert_eq!(catalog.source_errors().len(), 1);

        let (heading, detail) = empty_list_text(0, "", catalog.source_errors().len());
        let message = format!("{heading}. {detail}");
        assert_eq!(heading, "No offers from supplied pages");
        assert!(detail.contains("1 provider page was rejected"));
        assert!(detail.contains("accepted pages, if any, supplied no offers"));
        assert!(!message.contains("Every supplied provider page was rejected"));
        assert!(!message.contains("No valid provider offers"));

        let (_, no_rejections) = empty_list_text(0, "", 0);
        assert_eq!(
            no_rejections,
            "The supplied provider pages contained no offers."
        );
        assert_ne!(detail, no_rejections);

        let (filtered, _) = empty_list_text(5, "missing", 0);
        assert_eq!(filtered, "No offers match “missing”");
    }
}
