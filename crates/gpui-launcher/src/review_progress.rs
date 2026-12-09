// SPDX-License-Identifier: MPL-2.0
//! Minimal progress shape for the opt-in community world review build.
//!
//! `accessibility::Accessibility::progress` names the launcher's progress
//! entity in its type. The review component never renders a meter, so this
//! module supplies only the surface that method compiles against instead of
//! pulling the launcher task state into the library.

use gpui::{Context, IntoElement, Render, Window, div};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Update {
    Busy(&'static str),
    Transfer(Transfer),
}

impl Update {
    pub fn label(self) -> &'static str {
        match self {
            Self::Busy(label) => label,
            Self::Transfer(_) => "Review build has no progress meter",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transfer;

impl Transfer {
    pub fn counts(self) -> String {
        String::new()
    }

    pub fn fraction(self) -> Option<f64> {
        None
    }
}

pub struct Meter {
    pub target: Update,
}

impl Render for Meter {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
