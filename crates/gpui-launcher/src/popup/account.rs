// SPDX-License-Identifier: MPL-2.0
use super::Popup;
use crate::account_panel::AccountPanel;
use crate::theme::{Partition, compact_action, label};
use accesskit::Role;
use carbon_account::desktop::{AccountState, AccountSummary};
#[cfg(feature = "dev-account-simulation")]
use carbon_account::simulation::{EntitlementState, Persona, SimulationPhase};
use gpui::{
    ClipboardItem, Context, Div, ElementId, Entity, SharedString, Window, div, prelude::*, px,
};
use gpui_component::StyledExt;
use uuid::Uuid;

const BROWSER_PROGRESS_HELP: &str = "Waiting for Microsoft approval. Open the browser, then enter the code below. Keep this window open; Carbon Desktop finishes the sign-in automatically.";
const BROWSER_MANUAL_HELP: &str = "If the browser does not open, visit microsoft.com/devicelogin in a browser and enter the code above.";
const BROWSER_CODE_EXPIRED: &str = "This sign-in code expired. Cancel and start sign-in again.";
const SIMULATED_BROWSER_HELP: &str = "Waiting for simulated approval. Use the developer controls in this dialog; no real browser, code or provider call is used.";
#[cfg(feature = "dev-account-simulation")]
const SIMULATION_PROVENANCE: &str = "Test account simulation. Synthetic identities only. No Microsoft, Minecraft, provider call, real credential or protected game launch is used.";

/// Copy for the browser step. A challenge without a code has expired, but the
/// provider result may still be pending, so it describes expiry only.
#[derive(Clone, Copy)]
struct BrowserCopy {
    heading: &'static str,
    instructions: Option<&'static str>,
}

fn browser_copy(simulated: bool, has_code: bool) -> BrowserCopy {
    if !has_code {
        return BrowserCopy {
            heading: "Sign-in code expired",
            instructions: None,
        };
    }
    BrowserCopy {
        heading: if simulated {
            "Approve the simulated sign-in"
        } else {
            "Continue in your browser"
        },
        instructions: Some(if simulated {
            SIMULATED_BROWSER_HELP
        } else {
            BROWSER_PROGRESS_HELP
        }),
    }
}

pub(super) struct AccountDialog {
    pub panel: Entity<AccountPanel>,
    confirm_sign_out: Option<Uuid>,
}

impl AccountDialog {
    pub(super) fn new(panel: Entity<AccountPanel>, cx: &mut Context<Popup>) -> Self {
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        panel.update(cx, AccountPanel::dialog_opened);
        Self {
            panel,
            confirm_sign_out: None,
        }
    }

    pub(super) fn confirmation<'a>(&self, cx: &'a Context<Popup>) -> Option<&'a AccountSummary> {
        let panel = self.panel.read(cx);
        self.confirm_sign_out
            .filter(|id| panel.can_sign_out(*id))
            .and_then(|id| panel.account(id))
    }
}

impl Popup {
    pub(super) fn account_content(&self, account: &AccountDialog, cx: &Context<Self>) -> Div {
        let panel = account.panel.read(cx);
        let view = &panel.snapshot;
        let simulated = panel.is_simulated();
        let confirmation = account.confirmation(cx);
        let awaiting = matches!(view.state, AccountState::AwaitingBrowser);
        let browser = browser_copy(simulated, view.user_code.is_some());
        #[cfg(feature = "dev-account-simulation")]
        let expired = awaiting && view.user_code.is_none();
        let title = if confirmation.is_some() {
            "Sign out of Minecraft?"
        } else if awaiting {
            browser.heading
        } else {
            "Minecraft account"
        };
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.accessibility.text(
                div().text_lg().font_semibold().child(title),
                "account-heading",
                title,
                Role::Heading,
            ));
        if let Some(account) = confirmation {
            let message = format!(
                "Sign out of {} on this device? Its credentials will be cleared from Carbon Desktop. Your instances and saved games stay here.",
                account.name
            );
            return content.child(self.accessibility.text(
                div().text_sm().child(message.clone()),
                "account-signout-consequence",
                message,
                Role::Label,
            ));
        }
        if panel.unavailable() {
            let message = panel.unavailable_message();
            content = content.child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(self.palette.muted)
                        .child(message.to_owned()),
                    "account-unavailable",
                    message.to_owned(),
                    Role::Status,
                ),
            );
            #[cfg(feature = "dev-account-simulation")]
            if simulated {
                content = content.child(self.account_simulation_content(panel, cx));
            }
            return content;
        }
        if !awaiting && !view.message.is_empty() {
            content = content.child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(self.palette.muted)
                        .child(view.message.clone()),
                    "account-message",
                    view.message.clone(),
                    if matches!(view.state, AccountState::Error) {
                        Role::Alert
                    } else {
                        Role::Status
                    },
                ),
            );
        }
        #[cfg(feature = "dev-account-simulation")]
        if simulated && !expired {
            content = content.child(self.account_simulation_content(panel, cx));
        }
        if awaiting {
            content = content.child(self.account_awaiting_content(panel, simulated, cx));
        }
        if let Some(error) = &panel.browser_error {
            content = content.child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(self.palette.warning)
                        .child(error.clone()),
                    "account-browser-error",
                    error.clone(),
                    Role::Alert,
                ),
            );
            if view.user_code.is_some() {
                content = content.child(
                    self.accessibility.text(
                        div()
                            .text_sm()
                            .text_color(self.palette.muted)
                            .child(BROWSER_MANUAL_HELP),
                        "account-browser-help",
                        BROWSER_MANUAL_HELP,
                        Role::Label,
                    ),
                );
            }
        }
        if let Some(label) = panel.sign_in_label() {
            content = content.child(self.account_button(
                "account-begin",
                label,
                true,
                cx,
                |this, window, cx| {
                    this.focus.focus(window);
                    this.update_account(cx, AccountPanel::begin)
                },
            ));
        }
        if !view.accounts.is_empty() {
            let list = div().flex().flex_col().gap_2().children(
                view.accounts
                    .iter()
                    .map(|saved| self.account_row(saved, panel, cx)),
            );
            content = content.child(self.accessibility.group(
                list,
                "saved-accounts",
                "Saved accounts",
                Role::Group,
            ));
        }
        content
    }

    fn account_awaiting_content(
        &self,
        panel: &AccountPanel,
        simulated: bool,
        cx: &Context<Self>,
    ) -> Div {
        let view = &panel.snapshot;
        let step = browser_copy(simulated, view.user_code.is_some());
        let mut block = div().flex().flex_col().gap_2();
        if let Some(instructions) = step.instructions {
            block = block.child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(self.palette.muted)
                        .child(instructions),
                    "account-browser-progress",
                    instructions,
                    Role::Status,
                ),
            );
        }
        if let Some(code) = &view.user_code {
            let copy = code.clone();
            let label = if simulated {
                format!("Synthetic sign-in code {code}")
            } else {
                format!("Sign-in code {code}")
            };
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        self.accessibility.text(
                            div()
                                .font_semibold()
                                .px_3()
                                .py_2()
                                .bg(self.palette.layer)
                                .child(code.clone()),
                            "account-device-code",
                            label,
                            Role::Label,
                        ),
                    )
                    .when(!simulated, |row| {
                        row.child(self.account_button(
                            "account-copy-code",
                            "Copy code",
                            false,
                            cx,
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            },
                        ))
                    }),
            );
            if !simulated {
                block = block.child(self.account_button(
                    "account-open-browser",
                    "Open in browser",
                    true,
                    cx,
                    |this, _, cx| this.update_account(cx, AccountPanel::open_browser),
                ));
            }
        } else {
            block = block.child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(self.palette.warning)
                        .child(BROWSER_CODE_EXPIRED),
                    "account-device-code-expired",
                    BROWSER_CODE_EXPIRED,
                    Role::Alert,
                ),
            );
        }
        block
    }

    #[cfg(feature = "dev-account-simulation")]
    fn account_simulation_content(&self, panel: &AccountPanel, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let persona = panel.simulation_persona();
        let entitlement = panel.simulation_entitlement(persona);
        let phase = panel.simulation_phase();
        let pending = panel.pending();
        let phase_text = match phase {
            SimulationPhase::Idle => "No simulated sign-in is pending.",
            SimulationPhase::AwaitingApproval => {
                "Simulated browser step: awaiting your approval. No real browser or code is used."
            }
            SimulationPhase::Approved => "Simulated browser step approved.",
            SimulationPhase::Declined => "Simulated browser step declined.",
            SimulationPhase::Expired => "Simulated browser step expired.",
        };
        let entitlement_text = match entitlement {
            EntitlementState::Granted => "Synthetic entitlement: granted.",
            EntitlementState::Denied => "Synthetic entitlement: denied.",
            EntitlementState::Revoked => {
                "Synthetic refresh revocation: the next refresh is rejected."
            }
        };
        let mut personas = div().flex().flex_wrap().gap_2();
        for candidate in Persona::ALL {
            let selected = candidate == persona;
            let (id, name) = match candidate {
                Persona::Forest => ("account-sim-persona-forest", "Use Forest (test)"),
                Persona::Coast => ("account-sim-persona-coast", "Use Coast (test)"),
            };
            personas = personas.child(self.account_button_when(
                id,
                name,
                selected,
                pending,
                cx,
                move |this, _, cx| {
                    this.update_account(cx, move |panel, cx| {
                        panel.set_simulation_persona(candidate, cx)
                    })
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(p.stroke)
            .bg(p.surface)
            .child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(SIMULATION_PROVENANCE),
                    "account-simulation-provenance",
                    SIMULATION_PROVENANCE,
                    Role::Status,
                ),
            )
            .child(self.accessibility.text(
                div().text_sm().text_color(p.muted).child(format!(
                    "Next sign-in: {} (test account). {phase_text}",
                    persona.name()
                )),
                "account-simulation-phase",
                format!(
                    "Next sign-in: {} (test account). {phase_text}",
                    persona.name()
                ),
                Role::Status,
            ))
            .child(personas)
            .child(self.accessibility.text(
                div().text_sm().text_color(p.muted).child(entitlement_text),
                "account-simulation-entitlement",
                entitlement_text,
                Role::Status,
            ))
            .child(
                self.accessibility.text(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("Entitlement controls apply to the next sign-in persona above."),
                    "account-simulation-entitlement-scope",
                    "Entitlement controls apply to the next sign-in persona above.",
                    Role::Label,
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.account_button(
                        "account-sim-grant",
                        "Grant next sign-in",
                        false,
                        cx,
                        |this, _, cx| {
                            this.update_account(cx, |panel, cx| {
                                panel.simulation_set_entitlement(EntitlementState::Granted, cx)
                            })
                        },
                    ))
                    .child(self.account_button(
                        "account-sim-deny",
                        "Deny next sign-in",
                        false,
                        cx,
                        |this, _, cx| {
                            this.update_account(cx, |panel, cx| {
                                panel.simulation_set_entitlement(EntitlementState::Denied, cx)
                            })
                        },
                    ))
                    .child(self.account_button(
                        "account-sim-revoke",
                        "Revoke saved refresh",
                        false,
                        cx,
                        |this, _, cx| {
                            this.update_account(cx, |panel, cx| {
                                panel.simulation_set_entitlement(EntitlementState::Revoked, cx)
                            })
                        },
                    )),
            )
    }

    fn account_row(
        &self,
        account: &AccountSummary,
        panel: &AccountPanel,
        cx: &Context<Self>,
    ) -> crate::accessibility::Semantic {
        let p = self.palette;
        let id = account.id;
        let active = panel.snapshot.active_account == Some(id);
        let status = match (active, account.verified) {
            (true, true) => "Active · Verified",
            (true, false) => "Active · Check required",
            (false, _) => "Saved",
        };
        let status = if panel.is_simulated() {
            format!("{status} · Test")
        } else {
            status.to_owned()
        };
        let mut controls = div().flex().flex_wrap().gap_2();
        if panel.can_check() {
            controls = if active {
                controls.child(self.account_button(
                    SharedString::from(format!("account-refresh-{id}")),
                    "Refresh account",
                    false,
                    cx,
                    move |this, window, cx| {
                        this.focus.focus(window);
                        this.update_account(cx, |panel, cx| panel.refresh_selected(id, cx))
                    },
                ))
            } else {
                controls.child(self.account_button(
                    SharedString::from(format!("account-switch-{id}")),
                    "Switch",
                    false,
                    cx,
                    move |this, window, cx| {
                        this.focus.focus(window);
                        this.update_account(cx, |panel, cx| panel.switch(id, cx))
                    },
                ))
            };
        }
        if panel.can_sign_out(id) {
            controls = controls.child(self.account_button(
                SharedString::from(format!("account-signout-{id}")),
                if panel.snapshot.removal_retry == Some(id) {
                    "Retry sign out…"
                } else {
                    "Sign out…"
                },
                false,
                cx,
                move |this, window, cx| {
                    if let Some(dialog) = &mut this.account {
                        dialog.confirm_sign_out = Some(id);
                        this.focus.focus(window);
                        cx.notify();
                    }
                },
            ));
        }
        let row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(p.stroke)
            .bg(if active { p.layer } else { p.surface })
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .text_sm()
                    .child(div().font_semibold().child(account.name.clone()))
                    .child(div().text_color(p.muted).child(status.clone())),
            )
            .child(controls);
        self.accessibility.group(
            row,
            format!("saved-account-{id}"),
            format!("{}, {status}", account.name),
            Role::Group,
        )
    }

    pub(super) fn account_actions(
        &self,
        account: &AccountDialog,
        bar: Div,
        cx: &Context<Self>,
    ) -> Div {
        if let Some(selected) = account.confirmation(cx) {
            let id = selected.id;
            return bar.child(self.account_button(
                "account-confirm-signout",
                "Sign out",
                true,
                cx,
                move |this, window, cx| {
                    if let Some(dialog) = &mut this.account {
                        dialog.confirm_sign_out = None;
                        dialog.panel.update(cx, |panel, cx| panel.sign_out(id, cx));
                        this.focus.focus(window);
                        cx.notify();
                    }
                },
            ));
        }
        #[cfg(feature = "dev-account-simulation")]
        {
            let panel = account.panel.read(cx);
            if panel.is_simulated()
                && panel.snapshot.user_code.is_some()
                && matches!(panel.snapshot.state, AccountState::AwaitingBrowser)
            {
                return bar
                    .child(self.account_button(
                        "account-sim-approve",
                        "Approve simulated sign-in",
                        true,
                        cx,
                        |this, window, cx| {
                            this.focus.focus(window);
                            this.update_account(cx, |panel, cx| {
                                let _ = panel.simulation_approve(cx);
                            });
                        },
                    ))
                    .child(self.account_button(
                        "account-sim-expire",
                        "Expire simulated sign-in",
                        false,
                        cx,
                        |this, _, cx| {
                            this.update_account(cx, |panel, cx| {
                                let _ = panel.simulation_expire(cx);
                            });
                        },
                    ))
                    .child(self.account_button(
                        "account-sim-decline",
                        "Decline simulated sign-in",
                        false,
                        cx,
                        |this, _, cx| {
                            this.update_account(cx, |panel, cx| {
                                let _ = panel.simulation_decline(cx);
                            });
                        },
                    ));
            }
        }
        bar
    }

    pub(super) fn account_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.account
            && dialog.confirmation(cx).is_some()
        {
            dialog.confirm_sign_out = None;
            self.focus.focus(window);
            cx.notify();
            return;
        }
        window.remove_window();
    }

    fn update_account(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut AccountPanel, &mut Context<AccountPanel>),
    ) {
        if let Some(account) = &self.account {
            account.panel.update(cx, f);
        }
    }

    fn account_button(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        primary: bool,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        self.account_button_when(id, name, primary, false, cx, action)
    }

    fn account_button_when(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        primary: bool,
        disabled: bool,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let p = self.palette;
        let id = id.into();
        let treatment = if primary {
            Partition::Primary
        } else {
            Partition::Neutral
        };
        self.control(
            label(
                compact_action(id.clone(), p, treatment, disabled, cx).min_w(px(72.)),
                name,
                p,
                treatment,
                disabled,
            ),
            id,
            name,
            Role::Button,
            disabled,
            None,
            cx,
            action,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_expired_browser_challenge_shows_expiry_copy_only() {
        for simulated in [false, true] {
            let copy = browser_copy(simulated, false);
            assert_eq!(copy.heading, "Sign-in code expired");
            assert!(
                copy.instructions.is_none(),
                "a missing code must not show waiting instructions"
            );
        }
        assert_eq!(
            BROWSER_CODE_EXPIRED,
            "This sign-in code expired. Cancel and start sign-in again."
        );
        let live = browser_copy(false, true);
        assert_eq!(live.heading, "Continue in your browser");
        assert!(live.instructions.is_some());
    }
}
