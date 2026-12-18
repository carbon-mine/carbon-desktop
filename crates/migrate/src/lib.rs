//! Read-only discovery for one Prism or MultiMC instance selected for migration.
//!
//! This crate answers one question: what does a MultiMC-family instance
//! directory contain? It reads `instance.cfg` and `mmc-pack.json`, resolves the
//! game directory, validates the component map and counts the categories a later
//! migration slice may copy. It does not build the preview, copy files or publish
//! a profile; those belong to later CDESK-44 slices.
//!
//! Prism and MultiMC share the same instance metadata, so one code path serves
//! both. The layout shapes are distinguished only by the conventional game
//! directory name pinned against the reviewed releases: Prism 11.1.1 writes
//! `minecraft` and MultiMC writes `.minecraft`. Nothing is inferred from folder
//! names above the instance, from another launcher's manifest or from jars.
//!
//! Discovery is deliberately narrow:
//!
//! * every open is read-only, and no symlink or Windows reparse point is
//!   followed in either direction;
//! * metadata is bounded, and a short read is a typed refusal instead of a
//!   partial record;
//! * missing, malformed or contradictory metadata is refused with a typed
//!   reason, and no refusal writes anything;
//! * a source containing a link, a special file or an unsupported world entry
//!   is refused rather than repaired.
//!
//! The discovered record is the complete input for the pure preview planned in
//! the next slice, so settings that migration may omit are recorded here rather
//! than re-read later.

#![forbid(unsafe_code)]

pub mod plan;
pub mod source;
pub use plan::{plan, Decision, MigrationPlan, PlanField, PlanOptions, PlanReason, PlanRow};

pub use source::{
    discover, CaseCollision, CategoryCounts, DiscoveryError, GameDirectory, LauncherShape,
    SourceComponent, SourceInstance, SourceSettings, WindowSize,
};

#[cfg(test)]
mod tests;
