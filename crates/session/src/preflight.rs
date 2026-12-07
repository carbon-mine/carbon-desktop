// SPDX-License-Identifier: MPL-2.0
//! Fail-closed host validation for the Linux Bubblewrap boundary.
//!
//! This module is a data seam. [`HostFacts`] is what a host observer saw and
//! [`validate`] decides whether those facts are sufficient. No function here
//! reads the host, spawns Bubblewrap or creates a cgroup; the 20.2 observer is
//! the only intended producer of [`HostFacts`].
//!
//! Every check refuses with a named reason. A missing cgroup v2 delegation is
//! never replaced by a host process, a pidfd-only boundary or a "best effort"
//! sandbox.

use crate::boundary::{BoundaryKind, IsolationAvailability, UnsupportedReason};

/// The minimum Bubblewrap version this repository has qualified.
pub const MINIMUM_BUBBLEWRAP: BubblewrapVersion = BubblewrapVersion::new(0, 9, 0);

/// A Bubblewrap version as reported by the resolved executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BubblewrapVersion {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl BubblewrapVersion {
    pub const fn new(major: u16, minor: u16, patch: u16) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

/// Facts a host observer collected before a Linux protected run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostFacts {
    /// The process's real user ID as the kernel reports it.
    pub real_uid: u32,
    /// The process's effective user ID as the kernel reports it.
    pub effective_uid: u32,
    pub bubblewrap: BubblewrapFacts,
    pub cgroup: CgroupFacts,
    pub user_namespaces: UserNamespaces,
}

/// Where the Bubblewrap executable came from and how it is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BubblewrapFacts {
    /// No Bubblewrap executable was found.
    Missing,
    /// The executable belongs to a Flatpak or portal runtime. Never accepted.
    Flatpak,
    /// A resolved executable outside the system location. Never accepted.
    OtherLocation,
    /// The system `/usr/bin/bwrap` as observed on disk.
    System {
        owner_uid: u32,
        setuid: bool,
        world_writable: bool,
        version: BubblewrapVersion,
    },
}

/// The app-owned cgroup v2 state observed before admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CgroupFacts {
    /// No cgroup v2 unified hierarchy was observed.
    V2Unavailable,
    /// A unified hierarchy exists, but the app's delegated leaf is absent.
    DelegationMissing,
    /// A delegated app leaf whose files were inspected. All three must be
    /// usable: `cgroup.controllers` readable, `cgroup.subtree_control`
    /// writable and `cgroup.procs` writable.
    Delegated {
        controllers_readable: bool,
        subtree_control_writable: bool,
        procs_writable: bool,
    },
}

/// Whether unprivileged user namespaces are permitted for this user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserNamespaces {
    /// The host permits unprivileged user namespaces for this user.
    Allowed,
    /// The host denies them, or the observer could not prove they are allowed.
    Denied,
}

/// Validate the observed host facts for a Linux protected run.
///
/// The first refusal wins, in this order: root user, effective/real mismatch,
/// Bubblewrap location, ownership, mode and version, cgroup v2 hierarchy and
/// delegation, then unprivileged user namespaces.
pub fn validate(host: &HostFacts) -> Result<(), UnsupportedReason> {
    if host.real_uid == 0 {
        return Err(UnsupportedReason::RootUser);
    }
    if host.effective_uid != host.real_uid {
        return Err(UnsupportedReason::EffectiveUserMismatch);
    }
    match host.bubblewrap {
        BubblewrapFacts::Missing => return Err(UnsupportedReason::BubblewrapMissing),
        BubblewrapFacts::Flatpak => return Err(UnsupportedReason::BubblewrapFlatpak),
        BubblewrapFacts::OtherLocation => return Err(UnsupportedReason::BubblewrapNotSystem),
        BubblewrapFacts::System {
            owner_uid,
            setuid,
            world_writable,
            version,
        } => {
            if owner_uid != 0 {
                return Err(UnsupportedReason::BubblewrapNotSystemOwned);
            }
            if setuid {
                return Err(UnsupportedReason::BubblewrapSetuid);
            }
            if world_writable {
                return Err(UnsupportedReason::BubblewrapWorldWritable);
            }
            if version < MINIMUM_BUBBLEWRAP {
                return Err(UnsupportedReason::BubblewrapTooOld);
            }
        }
    }
    match host.cgroup {
        CgroupFacts::V2Unavailable => return Err(UnsupportedReason::CgroupV2Unavailable),
        CgroupFacts::DelegationMissing => {
            return Err(UnsupportedReason::CgroupDelegationMissing);
        }
        CgroupFacts::Delegated {
            controllers_readable,
            subtree_control_writable,
            procs_writable,
        } => {
            if !controllers_readable || !subtree_control_writable || !procs_writable {
                return Err(UnsupportedReason::CgroupDelegationMissing);
            }
        }
    }
    if host.user_namespaces == UserNamespaces::Denied {
        return Err(UnsupportedReason::UserNamespacesDenied);
    }
    Ok(())
}

/// The pure availability query for a Linux Bubblewrap boundary.
///
/// On success the fixed probe list is what the boundary must still pass; this
/// query itself does not run them.
pub fn availability(host: &HostFacts) -> IsolationAvailability {
    match validate(host) {
        Ok(()) => IsolationAvailability::Supported {
            kind: BoundaryKind::LinuxBubblewrap,
            probes: BoundaryKind::LinuxBubblewrap.required_probes(),
        },
        Err(reason) => IsolationAvailability::Unsupported { reason },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trusted() -> HostFacts {
        HostFacts {
            real_uid: 1000,
            effective_uid: 1000,
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                setuid: false,
                world_writable: false,
                version: MINIMUM_BUBBLEWRAP,
            },
            cgroup: CgroupFacts::Delegated {
                controllers_readable: true,
                subtree_control_writable: true,
                procs_writable: true,
            },
            user_namespaces: UserNamespaces::Allowed,
        }
    }

    #[track_caller]
    fn refused(host: &HostFacts, reason: UnsupportedReason) {
        assert_eq!(validate(host), Err(reason));
        assert_eq!(
            availability(host),
            IsolationAvailability::Unsupported { reason }
        );
    }

    #[test]
    fn accepts_only_a_trusted_system_boundary() {
        assert_eq!(validate(&trusted()), Ok(()));
        assert_eq!(
            availability(&trusted()),
            IsolationAvailability::Supported {
                kind: BoundaryKind::LinuxBubblewrap,
                probes: BoundaryKind::LinuxBubblewrap.required_probes(),
            }
        );
    }

    #[test]
    fn rejects_a_root_process() {
        let host = HostFacts {
            real_uid: 0,
            effective_uid: 0,
            ..trusted()
        };
        refused(&host, UnsupportedReason::RootUser);
    }

    #[test]
    fn rejects_an_effective_uid_that_differs_from_the_real_uid() {
        let host = HostFacts {
            effective_uid: 1001,
            ..trusted()
        };
        refused(&host, UnsupportedReason::EffectiveUserMismatch);
    }

    #[test]
    fn rejects_missing_bubblewrap() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::Missing,
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapMissing);
    }

    #[test]
    fn rejects_a_flatpak_bubblewrap() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::Flatpak,
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapFlatpak);
    }

    #[test]
    fn rejects_bubblewrap_outside_the_system_location() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::OtherLocation,
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapNotSystem);
    }

    #[test]
    fn rejects_bubblewrap_not_owned_by_root() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 1000,
                setuid: false,
                world_writable: false,
                version: MINIMUM_BUBBLEWRAP,
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapNotSystemOwned);
    }

    #[test]
    fn rejects_a_setuid_bubblewrap() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                setuid: true,
                world_writable: false,
                version: MINIMUM_BUBBLEWRAP,
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapSetuid);
    }

    #[test]
    fn rejects_a_world_writable_bubblewrap() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                setuid: false,
                world_writable: true,
                version: MINIMUM_BUBBLEWRAP,
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapWorldWritable);
    }

    #[test]
    fn rejects_bubblewrap_older_than_the_qualified_minimum() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                setuid: false,
                world_writable: false,
                version: BubblewrapVersion::new(0, 8, 9),
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapTooOld);
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(BubblewrapVersion::new(0, 10, 0) > MINIMUM_BUBBLEWRAP);
        assert!(BubblewrapVersion::new(0, 8, 9) < MINIMUM_BUBBLEWRAP);
    }

    #[test]
    fn rejects_a_host_without_cgroup_v2() {
        let host = HostFacts {
            cgroup: CgroupFacts::V2Unavailable,
            ..trusted()
        };
        refused(&host, UnsupportedReason::CgroupV2Unavailable);
    }

    #[test]
    fn rejects_a_missing_cgroup_delegation_without_a_fallback() {
        // A pidfd or a host process can never stand in for the delegated leaf.
        let host = HostFacts {
            cgroup: CgroupFacts::DelegationMissing,
            ..trusted()
        };
        refused(&host, UnsupportedReason::CgroupDelegationMissing);
    }

    #[test]
    fn rejects_each_incomplete_delegation_file() {
        for cgroup in [
            CgroupFacts::Delegated {
                controllers_readable: false,
                subtree_control_writable: true,
                procs_writable: true,
            },
            CgroupFacts::Delegated {
                controllers_readable: true,
                subtree_control_writable: false,
                procs_writable: true,
            },
            CgroupFacts::Delegated {
                controllers_readable: true,
                subtree_control_writable: true,
                procs_writable: false,
            },
        ] {
            let host = HostFacts {
                cgroup,
                ..trusted()
            };
            refused(&host, UnsupportedReason::CgroupDelegationMissing);
        }
    }

    #[test]
    fn rejects_denied_user_namespaces() {
        let host = HostFacts {
            user_namespaces: UserNamespaces::Denied,
            ..trusted()
        };
        refused(&host, UnsupportedReason::UserNamespacesDenied);
    }

    #[test]
    fn the_root_refusal_wins_over_other_faults() {
        let host = HostFacts {
            real_uid: 0,
            effective_uid: 1000,
            bubblewrap: BubblewrapFacts::Missing,
            cgroup: CgroupFacts::V2Unavailable,
            ..trusted()
        };
        refused(&host, UnsupportedReason::RootUser);
    }

    #[test]
    fn the_effective_user_refusal_wins_over_bubblewrap() {
        let host = HostFacts {
            effective_uid: 1001,
            bubblewrap: BubblewrapFacts::Missing,
            ..trusted()
        };
        refused(&host, UnsupportedReason::EffectiveUserMismatch);
    }
}
