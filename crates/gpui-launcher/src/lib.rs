// SPDX-License-Identifier: MPL-2.0
pub mod scenery;

// The CDESK-123 review surface reuses the production theme, icon and
// accessibility primitives. They compile into the library only for the explicit,
// non-default review feature so `cargo test`/`cargo clippy` with that feature
// own the view, its unit tests and its example. The production launcher keeps
// its own copies and never enables this module tree.
#[cfg(feature = "dev-community-worlds-review")]
pub mod accessibility;
#[cfg(all(feature = "dev-community-worlds-review", target_os = "macos"))]
pub mod accessibility_macos;
#[cfg(feature = "dev-community-worlds-review")]
pub mod community_worlds_view;
#[cfg(feature = "dev-community-worlds-review")]
pub mod icons;
// The review build shares `accessibility.rs`, whose progress helper names this
// module. It is a public shim only because the shared module is public; the
// production launcher keeps its real progress entity in the binary crate.
#[cfg(feature = "dev-community-worlds-review")]
#[path = "review_progress.rs"]
pub mod progress;
pub mod setup_validation;
#[cfg(feature = "dev-community-worlds-review")]
pub mod theme;
