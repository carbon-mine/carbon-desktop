// SPDX-License-Identifier: MPL-2.0
//! Redacted isolation boundary identity and availability.
//!
//! These values name the operating-system boundary a protected run is admitted
//! under and the probes it must pass. They are safe to copy and serialize: the
//! public surface never carries a host path, process ID, handle or credential.
//!
//! Availability is a pure value. Producing one never starts a process, creates
//! a directory or probes a network; the platform preflight supplies the facts.

use serde::{ser::SerializeStruct, Serialize};
use std::fmt;
use uuid::Uuid;

/// The operating-system boundary a protected run is admitted under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BoundaryKind {
    /// A Windows AppContainer together with one job object.
    WindowsAppContainer,
    /// A Linux Bubblewrap sandbox together with one cgroup v2 leaf.
    LinuxBubblewrap,
}

impl BoundaryKind {
    /// The probe rows this boundary must pass before it is advertised.
    ///
    /// Every kind names its list explicitly. There is no wildcard fallback that
    /// could quietly advertise a boundary whose probes were never defined.
    pub const fn required_probes(self) -> &'static [ProbeKind] {
        match self {
            Self::WindowsAppContainer => WINDOWS_APP_CONTAINER_PROBES,
            Self::LinuxBubblewrap => LINUX_BUBBLEWRAP_PROBES,
        }
    }
}

const WINDOWS_APP_CONTAINER_PROBES: &[ProbeKind] = &[
    ProbeKind::Filesystem,
    ProbeKind::ProcessDrain,
    ProbeKind::Network,
    ProbeKind::HostServices,
    ProbeKind::Capabilities,
];

const LINUX_BUBBLEWRAP_PROBES: &[ProbeKind] = &[
    ProbeKind::Filesystem,
    ProbeKind::ProcessDrain,
    ProbeKind::Network,
    ProbeKind::HostServices,
    ProbeKind::Capabilities,
];

/// One independent property a boundary must demonstrate before this build may
/// call it supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProbeKind {
    /// The payload sees only the declared mounts and writable paths.
    Filesystem,
    /// The boundary reports empty after its process tree ends or is stopped.
    ProcessDrain,
    /// The payload cannot reach a non-loopback network.
    Network,
    /// Host session services, credentials and devices are absent.
    HostServices,
    /// The payload holds no capabilities and cannot gain more.
    Capabilities,
}

/// A stable identity for one run's OS boundary.
///
/// It is assembled from the reserved run, the boot that created the boundary
/// and an opaque boundary token. It deliberately excludes the process ID, the
/// executable, the cgroup path and every handle. `Debug` and serialization
/// expose only the run UUID.
#[derive(Clone, Copy)]
pub struct BoundaryId {
    pub(crate) run: Uuid,
    pub(crate) boot: [u8; 16],
    pub(crate) token: u64,
}

impl PartialEq for BoundaryId {
    fn eq(&self, other: &Self) -> bool {
        self.run == other.run && self.boot == other.boot && self.token == other.token
    }
}

impl Eq for BoundaryId {}

impl BoundaryId {
    /// The redacted run this boundary belongs to.
    pub const fn run(&self) -> Uuid {
        self.run
    }
}

impl fmt::Debug for BoundaryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoundaryId")
            .field("run", &self.run)
            .finish()
    }
}

impl Serialize for BoundaryId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut structure = serializer.serialize_struct("BoundaryId", 1)?;
        structure.serialize_field("run", &self.run)?;
        structure.end()
    }
}

/// Whether this build can admit a protected run under a real OS boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IsolationAvailability {
    /// The boundary is present and every listed probe must pass.
    Supported {
        kind: BoundaryKind,
        probes: &'static [ProbeKind],
    },
    /// The boundary cannot be used. The reason is a stable identifier, never a
    /// formatted host path.
    Unsupported { reason: UnsupportedReason },
}

/// Why a protected boundary is unavailable. Each value maps to one stable
/// detail identifier for reports and setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsupportedReason {
    AppContainerUnavailable,
    BubblewrapMissing,
    BubblewrapFlatpak,
    BubblewrapNotSystem,
    BubblewrapNotSystemOwned,
    BubblewrapGroupWritable,
    BubblewrapSetuid,
    BubblewrapWorldWritable,
    BubblewrapHasCapabilities,
    BubblewrapSymlinkProvenance,
    BubblewrapTooOld,
    CgroupV2Unavailable,
    CgroupDelegationMissing,
    RootUser,
    EffectiveUserMismatch,
    UserNamespacesDenied,
    ProbeFailed,
}

impl UnsupportedReason {
    /// The stable, user-safe identifier for this reason.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppContainerUnavailable => "appcontainer_unavailable",
            Self::BubblewrapMissing => "bubblewrap_missing",
            Self::BubblewrapFlatpak => "bubblewrap_flatpak",
            Self::BubblewrapNotSystem => "bubblewrap_not_system",
            Self::BubblewrapNotSystemOwned => "bubblewrap_not_system_owned",
            Self::BubblewrapGroupWritable => "bubblewrap_group_writable",
            Self::BubblewrapSetuid => "bubblewrap_setuid",
            Self::BubblewrapWorldWritable => "bubblewrap_world_writable",
            Self::BubblewrapHasCapabilities => "bubblewrap_has_capabilities",
            Self::BubblewrapSymlinkProvenance => "bubblewrap_symlink_provenance",
            Self::BubblewrapTooOld => "bubblewrap_too_old",
            Self::CgroupV2Unavailable => "cgroup_v2_unavailable",
            Self::CgroupDelegationMissing => "cgroup_delegation_missing",
            Self::RootUser => "root_user",
            Self::EffectiveUserMismatch => "effective_user_mismatch",
            Self::UserNamespacesDenied => "userns_denied",
            Self::ProbeFailed => "probe_failed",
        }
    }
}

impl Serialize for UnsupportedReason {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boundary() -> BoundaryId {
        BoundaryId {
            run: Uuid::from_u128(0x1234_5678_9abc_def0_1122_3344_5566_7788),
            boot: [7; 16],
            token: 424_242,
        }
    }

    #[test]
    fn every_kind_lists_all_probes_explicitly() {
        for kind in [
            BoundaryKind::WindowsAppContainer,
            BoundaryKind::LinuxBubblewrap,
        ] {
            let probes = kind.required_probes();
            assert_eq!(probes.len(), 5);
            for probe in [
                ProbeKind::Filesystem,
                ProbeKind::ProcessDrain,
                ProbeKind::Network,
                ProbeKind::HostServices,
                ProbeKind::Capabilities,
            ] {
                assert_eq!(
                    probes
                        .iter()
                        .filter(|candidate| **candidate == probe)
                        .count(),
                    1,
                    "{kind:?} must name {probe:?} exactly once"
                );
            }
        }
    }

    #[test]
    fn debug_exposes_only_the_run() {
        let id = boundary();
        assert_eq!(
            format!("{id:?}"),
            format!("BoundaryId {{ run: {} }}", id.run())
        );
        let debug = format!("{id:?}");
        assert!(!debug.contains("424242"));
        assert!(!debug.contains("boot"));
        assert!(!debug.contains("token"));
    }

    #[test]
    fn boundary_id_is_copy_and_keeps_its_run() {
        fn assert_copy<T: Copy>(_: T) {}
        let id = boundary();
        assert_copy(id);
        assert_eq!(id.run(), boundary().run());
    }

    #[test]
    fn distinct_boundaries_stay_distinct() {
        let first = boundary();
        let boot_changed = BoundaryId {
            boot: [8; 16],
            ..first
        };
        let token_changed = BoundaryId { token: 1, ..first };
        assert_ne!(first, boot_changed);
        assert_ne!(first, token_changed);
    }

    #[test]
    fn unsupported_reasons_have_stable_safe_ids() {
        let reasons = [
            UnsupportedReason::AppContainerUnavailable,
            UnsupportedReason::BubblewrapMissing,
            UnsupportedReason::BubblewrapFlatpak,
            UnsupportedReason::BubblewrapNotSystem,
            UnsupportedReason::BubblewrapNotSystemOwned,
            UnsupportedReason::BubblewrapGroupWritable,
            UnsupportedReason::BubblewrapSetuid,
            UnsupportedReason::BubblewrapWorldWritable,
            UnsupportedReason::BubblewrapHasCapabilities,
            UnsupportedReason::BubblewrapSymlinkProvenance,
            UnsupportedReason::BubblewrapTooOld,
            UnsupportedReason::CgroupV2Unavailable,
            UnsupportedReason::CgroupDelegationMissing,
            UnsupportedReason::RootUser,
            UnsupportedReason::EffectiveUserMismatch,
            UnsupportedReason::UserNamespacesDenied,
            UnsupportedReason::ProbeFailed,
        ];
        for (index, reason) in reasons.iter().enumerate() {
            let id = reason.as_str();
            assert!(!id.is_empty());
            assert!(
                id.chars().all(|character| character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || character == '_'),
                "{id} is not a stable snake_case identifier"
            );
            assert!(
                reasons[index + 1..]
                    .iter()
                    .all(|other| other.as_str() != id),
                "{id} is used by more than one reason"
            );
        }
    }

    #[test]
    fn refusal_ids_are_stable_and_distinct() {
        assert_eq!(
            UnsupportedReason::CgroupDelegationMissing.as_str(),
            "cgroup_delegation_missing"
        );
        assert_eq!(
            UnsupportedReason::UserNamespacesDenied.as_str(),
            "userns_denied"
        );
        assert_eq!(
            UnsupportedReason::BubblewrapMissing.as_str(),
            "bubblewrap_missing"
        );
    }
}
