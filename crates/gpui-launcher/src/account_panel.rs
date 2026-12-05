// SPDX-License-Identifier: MPL-2.0
use carbon_account::desktop::{AccountState, AccountSummary, AccountView, Accounts};
#[cfg(feature = "dev-account-simulation")]
use carbon_account::simulation::{EntitlementState, Persona, SimulationPhase};
use gpui::Context;
use std::{path::Path, time::Duration};
use uuid::Uuid;

/// One neutral state for a build with no Microsoft application registration.
pub const UNAVAILABLE_ACCOUNT: &str = "Minecraft account sign-in is not configured in this build. No account can be added or changed here.";

pub struct AccountPanel {
    service: Accounts,
    pub snapshot: AccountView,
    pub browser_error: Option<String>,
    dialog_visible: bool,
    monitoring: bool,
    registration_configured: bool,
}

impl AccountPanel {
    pub fn new(root: &Path) -> Self {
        Self::with_service(Accounts::new(root))
    }

    /// The real panel and lifecycle with the deterministic developer provider.
    #[cfg(feature = "dev-account-simulation")]
    pub fn new_simulated(root: &Path, simulation: carbon_account::simulation::Simulation) -> Self {
        Self::with_service(Accounts::simulated(root, simulation))
    }

    fn with_service(service: Accounts) -> Self {
        let snapshot = service.snapshot();
        let registration_configured = service.compiled_client_configured()
            || service.custom_client_active()
            || service.custom_client_configured();
        Self {
            service,
            snapshot,
            browser_error: None,
            dialog_visible: false,
            monitoring: false,
            registration_configured,
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.service.snapshot();
        let snapshot_changed = self.snapshot != snapshot;
        self.snapshot = snapshot;
        if snapshot_changed {
            self.browser_error = None;
            cx.notify();
        }
        if !self.monitoring && self.needs_poll() {
            self.monitoring = true;
            let executor = cx.background_executor().clone();
            cx.spawn(async move |panel, cx| {
                loop {
                    executor.timer(Duration::from_millis(250)).await;
                    if !matches!(
                        panel.update(cx, |panel, cx| {
                            panel.refresh(cx);
                            panel.monitoring = panel.needs_poll();
                            panel.monitoring
                        }),
                        Ok(true)
                    ) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    pub fn dialog_opened(&mut self, cx: &mut Context<Self>) {
        self.dialog_visible = true;
        self.refresh(cx);
    }

    pub fn dialog_closed(&mut self, cx: &mut Context<Self>) {
        self.dialog_visible = false;
        if self.service.snapshot().cancellable {
            self.service.cancel();
        }
        self.refresh(cx);
    }

    fn needs_poll(&self) -> bool {
        self.dialog_visible || self.pending()
    }

    pub fn begin(&mut self, cx: &mut Context<Self>) {
        if self.can_add() {
            self.service.begin();
            self.refresh(cx);
        }
    }

    pub fn switch(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.can_switch(id) {
            self.service.switch(id);
            self.refresh(cx);
        }
    }

    pub fn refresh_selected(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.can_refresh(id) {
            self.service.refresh_selected();
            self.refresh(cx);
        }
    }

    pub fn sign_out(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.can_sign_out(id) {
            self.service.sign_out_account(id);
            self.refresh(cx);
        }
    }

    pub fn open_browser(&mut self, cx: &mut Context<Self>) {
        if matches!(self.snapshot.state, AccountState::AwaitingBrowser) {
            self.browser_error = self.service.open_browser().err();
            cx.notify();
        }
    }

    /// True when this panel runs the opt-in developer provider.
    pub fn is_simulated(&self) -> bool {
        self.service.is_simulated()
    }

    #[cfg(feature = "dev-account-simulation")]
    pub fn simulation_persona(&self) -> Persona {
        self.service
            .simulation()
            .map(|simulation| simulation.next_persona())
            .unwrap_or(Persona::Forest)
    }

    #[cfg(feature = "dev-account-simulation")]
    pub fn simulation_phase(&self) -> SimulationPhase {
        self.service
            .simulation()
            .map(|simulation| simulation.phase())
            .unwrap_or(SimulationPhase::Idle)
    }

    #[cfg(feature = "dev-account-simulation")]
    pub fn simulation_entitlement(&self, persona: Persona) -> EntitlementState {
        self.service
            .simulation()
            .map(|simulation| simulation.entitlement(persona))
            .unwrap_or(EntitlementState::Granted)
    }

    #[cfg(feature = "dev-account-simulation")]
    pub fn set_simulation_persona(&mut self, persona: Persona, cx: &mut Context<Self>) {
        if let Some(simulation) = self.service.simulation() {
            simulation.set_next_persona(persona);
        }
        cx.notify();
    }

    #[cfg(feature = "dev-account-simulation")]
    pub fn simulation_approve(&mut self, cx: &mut Context<Self>) -> bool {
        let approved = self
            .service
            .simulation()
            .is_some_and(|simulation| simulation.approve());
        self.refresh(cx);
        approved
    }

    #[cfg(feature = "dev-account-simulation")]
    pub fn simulation_decline(&mut self, cx: &mut Context<Self>) -> bool {
        let declined = self
            .service
            .simulation()
            .is_some_and(|simulation| simulation.decline());
        self.refresh(cx);
        declined
    }

    #[cfg(feature = "dev-account-simulation")]
    pub fn simulation_expire(&mut self, cx: &mut Context<Self>) -> bool {
        let expired = self
            .service
            .simulation()
            .is_some_and(|simulation| simulation.expire());
        self.refresh(cx);
        expired
    }

    /// Change the next persona's entitlement. When that persona is the active
    /// account, refresh through the ordinary verification job immediately.
    #[cfg(feature = "dev-account-simulation")]
    pub fn simulation_set_entitlement(
        &mut self,
        entitlement: EntitlementState,
        cx: &mut Context<Self>,
    ) {
        let Some(persona) = self
            .service
            .simulation()
            .map(|simulation| simulation.next_persona())
        else {
            return;
        };
        if let Some(simulation) = self.service.simulation() {
            simulation.set_entitlement(persona, entitlement);
        }
        if let Some(active) = self.snapshot.active_account
            && Persona::from_profile_id(active) == Some(persona)
            && self.can_refresh(active)
        {
            self.service.refresh_selected();
        }
        self.refresh(cx);
    }

    pub fn signed_in(&self) -> bool {
        self.active_account().is_some_and(|active| active.verified)
    }

    pub fn account(&self, id: Uuid) -> Option<&AccountSummary> {
        self.snapshot
            .accounts
            .iter()
            .find(|account| account.id == id)
    }

    pub fn active_account(&self) -> Option<&AccountSummary> {
        self.snapshot.active_account.and_then(|id| self.account(id))
    }

    pub fn pending(&self) -> bool {
        matches!(
            self.snapshot.state,
            AccountState::Starting | AccountState::AwaitingBrowser
        )
    }

    pub fn unavailable(&self) -> bool {
        self.snapshot.state == AccountState::Unavailable
    }

    pub fn toolbar_label(&self) -> &'static str {
        if self.is_simulated() {
            "Test account"
        } else if self.unavailable() || !self.snapshot.accounts.is_empty() || self.pending() {
            "Minecraft account"
        } else {
            "Sign in"
        }
    }

    pub fn can_add(&self) -> bool {
        self.snapshot.removal_retry.is_none()
            && matches!(
                self.snapshot.state,
                AccountState::SignedOut | AccountState::SignedIn | AccountState::Error
            )
    }

    /// Global exclusion while a job is in flight or the build is unconfigured.
    pub fn can_check(&self) -> bool {
        !self.pending() && !self.unavailable()
    }

    /// Switching is scoped to a known, inactive account. A failed removal only
    /// blocks further work for that account; other saved accounts stay usable.
    pub fn can_switch(&self, id: Uuid) -> bool {
        self.can_check()
            && self.snapshot.active_account != Some(id)
            && self.account(id).is_some()
            && self.snapshot.removal_retry != Some(id)
    }

    /// Refreshing is scoped to the active account. The account whose credential
    /// deletion failed must be retried or signed out rather than re-verified.
    pub fn can_refresh(&self, id: Uuid) -> bool {
        self.can_check()
            && self.snapshot.active_account == Some(id)
            && self.account(id).is_some()
            && self.snapshot.removal_retry != Some(id)
    }

    pub fn can_sign_out(&self, id: Uuid) -> bool {
        !self.pending()
            && self.account(id).is_some()
            && self.snapshot.removal_retry.is_none_or(|retry| retry == id)
    }

    /// The one body action for a new account, or a retry after a recoverable error.
    pub fn sign_in_label(&self) -> Option<&'static str> {
        if !self.can_add() {
            return None;
        }
        Some(if self.is_simulated() {
            if self.snapshot.state == AccountState::Error {
                "Retry simulated sign-in"
            } else {
                "Start simulated sign-in"
            }
        } else if self.snapshot.state == AccountState::Error {
            "Retry sign-in with Microsoft"
        } else if self.snapshot.accounts.is_empty() {
            "Sign in with Microsoft"
        } else {
            "Add Microsoft account"
        })
    }

    /// One neutral state for a build without a Microsoft registration. A worker
    /// that failed after a registration was resolved keeps its specific reason.
    pub fn unavailable_message(&self) -> &str {
        if self.is_simulated() || self.registration_configured {
            self.snapshot.message.as_str()
        } else {
            UNAVAILABLE_ACCOUNT
        }
    }

    pub fn play_hint(&self) -> &'static str {
        if self.is_simulated() {
            if self.signed_in() {
                "This test account is signed in. Protected game launch is unavailable in this build."
            } else if self.active_account().is_some() {
                "Verify the active test account. Protected game launch is unavailable in this build."
            } else {
                "Sign in to check a test account. Protected game launch is unavailable in this build."
            }
        } else if self.unavailable() {
            "Minecraft account sign-in is not configured in this build."
        } else if self.signed_in() {
            "This account is signed in. Protected game launch is unavailable in this build."
        } else if self.active_account().is_some() {
            "Verify the active Minecraft account. Protected game launch is unavailable in this build."
        } else {
            "Sign in to check this Minecraft account. Protected game launch is unavailable in this build."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "dev-account-simulation")]
    #[test]
    fn a_simulated_panel_is_marked_as_a_test_account() {
        let root = tempfile::tempdir().unwrap();
        carbon_account::simulation::mark_root(root.path()).unwrap();
        let panel =
            AccountPanel::new_simulated(root.path(), carbon_account::simulation::Simulation::new());
        assert!(panel.is_simulated());
        assert!(panel.play_hint().contains("test account"));
        assert!(!panel.play_hint().contains("Signed in"));
    }

    #[test]
    fn active_account_identity_controls_verification_and_toolbar() {
        let root = tempfile::tempdir().unwrap();
        let mut panel = AccountPanel::new(root.path());
        let active = Uuid::new_v4();
        let other = Uuid::new_v4();
        panel.snapshot.accounts = vec![
            AccountSummary {
                id: active,
                name: "Forest".into(),
                verified: false,
            },
            AccountSummary {
                id: other,
                name: "Coast".into(),
                verified: true,
            },
        ];
        panel.snapshot.active_account = Some(active);
        panel.snapshot.state = AccountState::Error;
        assert_eq!(panel.active_account().unwrap().name, "Forest");
        assert!(
            !panel.signed_in(),
            "another saved account cannot verify the active identity"
        );
        assert_eq!(panel.toolbar_label(), "Minecraft account");
        assert!(panel.can_add());
        assert!(panel.can_check());
        assert!(!panel.needs_poll());

        panel.snapshot.active_account = Some(other);
        panel.snapshot.state = AccountState::Starting;
        assert!(panel.signed_in());
        assert!(panel.pending());
        assert!(
            panel.needs_poll(),
            "closing the dialog must not hide the eventual completion"
        );
        assert!(!panel.can_add());
        assert!(!panel.can_check());

        panel.snapshot.state = AccountState::Error;
        panel.snapshot.removal_retry = Some(active);
        assert!(
            !panel.can_add(),
            "an Add command must never stand in for a removal retry"
        );
        assert!(
            panel.can_check(),
            "one failed removal must not disable unrelated account checks"
        );
        assert!(
            !panel.can_switch(active),
            "the retry target is blocked from switching"
        );
        assert!(
            !panel.can_refresh(active),
            "the retry target is blocked from refreshing"
        );
        assert!(
            panel.can_refresh(other),
            "the active unaffected account can still refresh"
        );
        assert!(
            !panel.can_switch(other),
            "the active account is refreshed rather than switched"
        );
        assert!(panel.can_sign_out(active));
        assert!(!panel.can_sign_out(other));

        panel.snapshot.state = AccountState::Unavailable;
        assert!(!panel.can_check());
        assert_eq!(panel.toolbar_label(), "Minecraft account");
        assert!(
            panel
                .play_hint()
                .starts_with("Minecraft account sign-in is not configured")
        );
        panel.snapshot.active_account = Some(Uuid::new_v4());
        assert!(panel.active_account().is_none());
        assert!(!panel.signed_in());
    }

    #[test]
    fn a_removal_retry_only_blocks_that_account_until_work_is_in_flight() {
        let root = tempfile::tempdir().unwrap();
        let mut panel = AccountPanel::new(root.path());
        let retry = Uuid::new_v4();
        let active = Uuid::new_v4();
        let other = Uuid::new_v4();
        panel.snapshot.accounts = vec![
            AccountSummary {
                id: retry,
                name: "Forest".into(),
                verified: true,
            },
            AccountSummary {
                id: active,
                name: "Coast".into(),
                verified: true,
            },
            AccountSummary {
                id: other,
                name: "Valley".into(),
                verified: false,
            },
        ];
        panel.snapshot.active_account = Some(active);
        panel.snapshot.state = AccountState::Error;
        panel.snapshot.removal_retry = Some(retry);

        assert!(!panel.can_add(), "Add must not obscure the pending retry");
        assert!(panel.can_check());
        assert!(!panel.can_switch(retry), "the retry target cannot switch");
        assert!(!panel.can_refresh(retry), "the retry target cannot refresh");
        assert!(panel.can_refresh(active), "the active account can refresh");
        assert!(
            !panel.can_switch(active),
            "the active account is not a switch target"
        );
        assert!(
            panel.can_switch(other),
            "an unaffected saved account can switch"
        );
        assert!(
            !panel.can_refresh(other),
            "only the active account refreshes"
        );
        assert!(panel.can_sign_out(retry));
        assert!(
            !panel.can_sign_out(active),
            "another removal must wait for the retry"
        );
        assert!(
            !panel.can_sign_out(other),
            "another removal must wait for the retry"
        );

        let unknown = Uuid::new_v4();
        assert!(!panel.can_switch(unknown));
        assert!(!panel.can_refresh(unknown));
        assert!(!panel.can_sign_out(unknown));

        panel.snapshot.state = AccountState::Starting;
        assert!(
            !panel.can_check(),
            "an in-flight job excludes every account action"
        );
        assert!(!panel.can_switch(other));
        assert!(!panel.can_refresh(active));
        assert!(!panel.can_sign_out(retry));
    }

    #[test]
    fn the_primary_sign_in_action_tracks_state_and_saved_accounts() {
        let root = tempfile::tempdir().unwrap();
        let mut panel = AccountPanel::new(root.path());
        panel.snapshot.state = AccountState::SignedOut;
        assert_eq!(panel.sign_in_label(), Some("Sign in with Microsoft"));

        let account = Uuid::new_v4();
        panel.snapshot.accounts = vec![AccountSummary {
            id: account,
            name: "Forest".into(),
            verified: true,
        }];
        assert_eq!(panel.sign_in_label(), Some("Add Microsoft account"));

        panel.snapshot.state = AccountState::Error;
        assert_eq!(
            panel.sign_in_label(),
            Some("Retry sign-in with Microsoft"),
            "a recoverable error replaces the primary action in the same position"
        );

        panel.snapshot.removal_retry = Some(account);
        assert_eq!(
            panel.sign_in_label(),
            None,
            "an Add command must never stand in for a removal retry"
        );

        panel.snapshot.removal_retry = None;
        panel.snapshot.state = AccountState::Starting;
        assert_eq!(panel.sign_in_label(), None);
        panel.snapshot.state = AccountState::AwaitingBrowser;
        assert_eq!(panel.sign_in_label(), None);
        panel.snapshot.state = AccountState::Unavailable;
        assert_eq!(panel.sign_in_label(), None);
    }

    #[test]
    fn an_unconfigured_build_has_one_neutral_unavailable_message() {
        let root = tempfile::tempdir().unwrap();
        let mut panel = AccountPanel::new(root.path());
        panel.registration_configured = false;
        panel.snapshot.state = AccountState::Unavailable;
        panel.snapshot.message = "stale setup copy".into();
        assert_eq!(panel.unavailable_message(), UNAVAILABLE_ACCOUNT);
        assert!(!panel.unavailable_message().contains("Launcher"));

        panel.registration_configured = true;
        panel.snapshot.message = "The sign-in worker could not start.".into();
        assert_eq!(
            panel.unavailable_message(),
            "The sign-in worker could not start."
        );
    }

    fn summary(id: Uuid, name: &str, verified: bool) -> AccountSummary {
        AccountSummary {
            id,
            name: name.into(),
            verified,
        }
    }

    fn view(state: AccountState, message: &str) -> AccountView {
        AccountView {
            state,
            message: message.into(),
            name: None,
            user_code: None,
            accounts: Vec::new(),
            active_account: None,
            cancellable: false,
            removal_retry: None,
        }
    }

    fn keys(value: &serde_json::Value) -> Vec<&str> {
        let mut keys: Vec<_> = value
            .as_object()
            .expect("account projections serialize as JSON objects")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn empty_offline_pending_and_error_views_offer_only_their_own_actions() {
        let root = tempfile::tempdir().unwrap();
        let mut panel = AccountPanel::new(root.path());

        panel.snapshot = view(
            AccountState::SignedOut,
            "Sign in with the Microsoft account that owns Minecraft: Java Edition.",
        );
        assert!(!panel.signed_in());
        assert!(!panel.pending());
        assert!(!panel.unavailable());
        assert!(!panel.needs_poll(), "a settled empty view polls nothing");
        assert!(panel.can_add());
        assert!(panel.can_check());
        assert!(panel.client_setting_editable());
        assert_eq!(panel.toolbar_label(), "Sign in");
        assert!(
            panel
                .play_hint()
                .starts_with("Sign in to check this Minecraft account")
        );

        panel.snapshot = view(AccountState::Starting, "Starting Microsoft sign-in.");
        assert!(panel.pending());
        assert!(
            panel.needs_poll(),
            "an in-flight operation keeps the panel polling"
        );
        assert_eq!(panel.toolbar_label(), "Minecraft account");
        assert!(!panel.can_add());
        assert!(!panel.can_check());
        assert!(!panel.can_sign_out(Uuid::new_v4()));

        panel.snapshot = view(
            AccountState::AwaitingBrowser,
            "Open the browser and enter this code to authorize Carbon.",
        );
        assert!(panel.pending());
        assert!(!panel.can_check());
        assert!(!panel.can_add());

        panel.snapshot = view(
            AccountState::Error,
            "The Microsoft account change could not be completed.",
        );
        assert!(!panel.pending());
        assert!(!panel.needs_poll(), "a settled error must stop the poller");
        assert!(panel.can_add(), "a failed change must remain retryable");
        assert!(panel.can_check());
        assert_eq!(panel.toolbar_label(), "Sign in");
        assert_eq!(
            panel.snapshot.message,
            "The Microsoft account change could not be completed."
        );

        panel.snapshot = view(
            AccountState::Unavailable,
            "Minecraft account sign-in is not configured. Use account setup or the Minecraft Launcher.",
        );
        assert!(panel.unavailable());
        assert!(
            !panel.can_add(),
            "an unconfigured build cannot start sign-in"
        );
        assert!(!panel.can_check());
        assert_eq!(panel.toolbar_label(), "Minecraft account");
        assert!(
            panel
                .play_hint()
                .starts_with("Minecraft account sign-in is not configured")
        );
    }

    #[test]
    fn active_switch_and_removal_boundaries_follow_saved_identities_and_retry_targets() {
        let root = tempfile::tempdir().unwrap();
        let mut panel = AccountPanel::new(root.path());
        let active = Uuid::new_v4();
        let saved = Uuid::new_v4();
        let unknown = Uuid::new_v4();
        panel.snapshot = view(
            AccountState::SignedIn,
            "Minecraft: Java Edition account verified.",
        );
        panel.snapshot.accounts = vec![
            summary(active, "Forest", true),
            summary(saved, "Coast", true),
        ];
        panel.snapshot.active_account = Some(active);

        assert!(panel.signed_in());
        assert!(panel.account(active).is_some());
        assert!(panel.account(saved).is_some());
        assert!(
            panel.account(unknown).is_none(),
            "a switch target must already be a known account"
        );
        assert_eq!(panel.toolbar_label(), "Minecraft account");
        assert!(
            panel.play_hint().starts_with("This account is signed in"),
            "a verified active account must not be described as unverified"
        );
        assert!(
            panel.can_sign_out(saved),
            "removal is offered for any saved account, not only the active one"
        );
        assert!(!panel.can_sign_out(unknown));

        panel.snapshot.removal_retry = Some(saved);
        assert!(
            !panel.can_add(),
            "Add must never stand in for a removal retry"
        );
        assert!(!panel.can_check());
        assert!(panel.can_sign_out(saved));
        assert!(
            !panel.can_sign_out(active),
            "one removal retry blocks removing the other account"
        );

        panel.snapshot.removal_retry = None;
        assert!(panel.can_add(), "clearing the retry reopens Add");
        assert!(panel.can_check());
        assert!(panel.can_sign_out(active));

        panel.snapshot.accounts = vec![
            summary(active, "Forest", false),
            summary(saved, "Coast", true),
        ];
        assert!(
            !panel.signed_in(),
            "another verified account cannot vouch for the active one"
        );
        assert!(
            panel
                .play_hint()
                .starts_with("Verify the active Minecraft account")
        );

        panel.snapshot.accounts = vec![summary(saved, "Coast", true)];
        panel.snapshot.active_account = Some(active);
        assert!(
            panel.active_account().is_none(),
            "a removed active account must not resolve through a stale id"
        );
        assert!(!panel.signed_in());
        assert!(panel.can_check());
        assert!(!panel.can_sign_out(active));
        assert_eq!(panel.toolbar_label(), "Minecraft account");
    }

    #[test]
    fn removing_the_registration_pauses_actions_with_removal_copy() {
        let root = tempfile::tempdir().unwrap();
        let mut panel = AccountPanel::new(root.path());
        let account = Uuid::new_v4();
        panel.snapshot = view(
            AccountState::SignedIn,
            "Minecraft: Java Edition account verified.",
        );
        panel.snapshot.accounts = vec![summary(account, "Forest", true)];
        panel.snapshot.active_account = Some(account);

        panel.client_configured = false;
        panel.client_pending_restart = true;
        assert!(panel.custom_client_pending_restart());
        assert!(!panel.can_add());
        assert!(!panel.can_check());
        assert!(!panel.can_sign_out(account));
        assert!(panel.play_hint().starts_with("Restart Carbon Desktop"));
        assert!(panel.restart_message().contains("finish removing"));
        assert!(!panel.restart_message().contains("apply the saved"));
    }

    /// The account projection is the only state the panel renders or serializes.
    /// This is a structural, tempdir-only check: it does not exercise the OS
    /// keychain or a live provider, and no credential is ever asserted absent
    /// from storage that the panel does not own.
    #[test]
    fn account_projections_never_expose_synthetic_credentials_from_a_fixture_root() {
        let root = tempfile::tempdir().unwrap();
        let token = "synthetic-refresh-token-4f8c2d9b";
        std::fs::write(
            root.path().join("synthetic-credentials.json"),
            format!(r#"{{"kind":"synthetic","refresh_token":"{token}"}}"#),
        )
        .unwrap();
        std::fs::write(
            root.path().join("credentials.json"),
            format!(r#"{{"access_token":"{token}"}}"#),
        )
        .unwrap();

        let id = Uuid::new_v4();
        let mut projected = view(
            AccountState::SignedIn,
            "Minecraft: Java Edition account verified.",
        );
        projected.name = Some("Forest".into());
        projected.user_code = Some("ABCD-1234".into());
        projected.accounts = vec![summary(id, "Forest", true)];
        projected.active_account = Some(id);

        let value = serde_json::to_value(&projected).unwrap();
        assert_eq!(
            keys(&value),
            [
                "accounts",
                "activeAccount",
                "cancellable",
                "message",
                "name",
                "removalRetry",
                "state",
                "userCode",
            ],
            "the account projection has a fixed, token-free shape"
        );
        assert_eq!(
            keys(&value["accounts"][0]),
            ["id", "name", "verified"],
            "account summaries carry only public identity fields"
        );
        for key in value.as_object().unwrap().keys() {
            let key = key.to_ascii_lowercase();
            assert!(
                !key.contains("token")
                    && !key.contains("secret")
                    && !key.contains("credential")
                    && !key.contains("password"),
                "the account projection must not gain a credential field: {key}"
            );
        }

        let panel = AccountPanel::new(root.path());
        for rendered in [
            serde_json::to_string(&projected).unwrap(),
            serde_json::to_string(&panel.snapshot).unwrap(),
            panel.snapshot.message.clone(),
            panel.toolbar_label().to_owned(),
            panel.play_hint().to_owned(),
            panel.restart_message().to_owned(),
            panel.browser_error.clone().unwrap_or_default(),
            panel.launcher_error.clone().unwrap_or_default(),
        ] {
            assert!(
                !rendered.contains(token),
                "panel state must never echo credential material: {rendered}"
            );
        }
    }
}
