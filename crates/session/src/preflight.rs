// SPDX-License-Identifier: MPL-2.0
//! Fail-closed host validation for the Linux Bubblewrap boundary.
//!
//! This module is a data seam. [`HostFacts`] is what a host observer saw and
//! [`validate`] decides whether those facts are sufficient. No function here
//! reads the host, spawns Bubblewrap or creates a cgroup; a host observer is
//! the only intended producer of [`HostFacts`].
//!
//! Every check refuses with a named reason. A missing cgroup v2 delegation is
//! never replaced by a host process, a pidfd-only boundary or a "best effort"
//! sandbox.

use crate::boundary::{BoundaryKind, IsolationAvailability, UnsupportedReason};

/// The Bubblewrap version this build requires.
///
/// This is a configured floor, not the result of an external qualification
/// audit: a resolved executable older than this value is refused.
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

/// Whether the resolved executable carries POSIX file capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCapabilities {
    /// No file capability is attached to the executable.
    None,
    /// At least one file capability is attached. Never accepted: a capability
    /// such as `cap_sys_admin` hands the boundary more privilege than its
    /// declared payload should ever hold.
    Present,
}

/// How the resolved executable path reached the file that was inspected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BubblewrapProvenance {
    /// The inspected path names the executable itself.
    Direct,
    /// The inspected path was a symbolic link. Never accepted, even when the
    /// target looks trustworthy: replacing the link later silently changes
    /// which executable the boundary runs.
    ViaSymlink {
        /// The user ID that owns the symlink target.
        target_owner_uid: u32,
        /// The symlink target's permission bits (a `mode_t`), including the
        /// setuid, setgid and sticky bits.
        target_mode: u32,
    },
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
    ///
    /// The observer reports the path's own owner and mode. When `provenance`
    /// is [`BubblewrapProvenance::ViaSymlink`], those facts describe the link,
    /// not the target, and validation refuses on provenance alone.
    System {
        /// The user ID that owns the inspected path.
        owner_uid: u32,
        /// The group ID that owns the inspected path.
        owner_gid: u32,
        /// The inspected path's permission bits (a `mode_t`), including the
        /// setuid, setgid and sticky bits.
        mode: u32,
        /// Whether the setuid bit was reported separately. Validation refuses
        /// when either this flag or the setuid bit in `mode` is set.
        setuid: bool,
        /// Any POSIX file capabilities attached to the executable.
        file_capabilities: FileCapabilities,
        /// Whether the inspected path was the executable or a link to it.
        provenance: BubblewrapProvenance,
        /// The version the resolved executable reported.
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

const MODE_GROUP_WRITABLE: u32 = 0o020;
const MODE_WORLD_WRITABLE: u32 = 0o002;
const MODE_SETUID: u32 = 0o4000;

/// Validate the observed host facts for a Linux protected run.
///
/// The first refusal wins, in this order:
///
/// 1. root user;
/// 2. effective/real user mismatch;
/// 3. Bubblewrap location: missing, Flatpak, then any other location;
/// 4. symlink provenance;
/// 5. ownership by a user other than root;
/// 6. group-writable mode;
/// 7. world-writable mode;
/// 8. the setuid bit, reported by flag or mode;
/// 9. POSIX file capabilities;
/// 10. a version below [`MINIMUM_BUBBLEWRAP`];
/// 11. cgroup v2 hierarchy and delegation;
/// 12. unprivileged user namespaces.
///
/// Each refusal has its own reason so a report never conflates two causes.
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
            mode,
            setuid,
            file_capabilities,
            provenance,
            version,
            ..
        } => {
            if provenance != BubblewrapProvenance::Direct {
                return Err(UnsupportedReason::BubblewrapSymlinkProvenance);
            }
            if owner_uid != 0 {
                return Err(UnsupportedReason::BubblewrapNotSystemOwned);
            }
            if mode & MODE_GROUP_WRITABLE != 0 {
                return Err(UnsupportedReason::BubblewrapGroupWritable);
            }
            if mode & MODE_WORLD_WRITABLE != 0 {
                return Err(UnsupportedReason::BubblewrapWorldWritable);
            }
            if setuid || mode & MODE_SETUID != 0 {
                return Err(UnsupportedReason::BubblewrapSetuid);
            }
            if file_capabilities != FileCapabilities::None {
                return Err(UnsupportedReason::BubblewrapHasCapabilities);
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
                owner_gid: 0,
                mode: 0o755,
                setuid: false,
                file_capabilities: FileCapabilities::None,
                provenance: BubblewrapProvenance::Direct,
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
                owner_gid: 1000,
                mode: 0o755,
                setuid: false,
                file_capabilities: FileCapabilities::None,
                provenance: BubblewrapProvenance::Direct,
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
                owner_gid: 0,
                mode: 0o755,
                setuid: true,
                file_capabilities: FileCapabilities::None,
                provenance: BubblewrapProvenance::Direct,
                version: MINIMUM_BUBBLEWRAP,
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapSetuid);
    }

    #[test]
    fn rejects_a_setuid_mode_bit_reported_without_the_flag() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                owner_gid: 0,
                mode: 0o4755,
                setuid: false,
                file_capabilities: FileCapabilities::None,
                provenance: BubblewrapProvenance::Direct,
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
                owner_gid: 0,
                // World-writable without the group-write bit, so only the
                // world-writable check can refuse this fixture.
                mode: 0o757,
                setuid: false,
                file_capabilities: FileCapabilities::None,
                provenance: BubblewrapProvenance::Direct,
                version: MINIMUM_BUBBLEWRAP,
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapWorldWritable);
    }

    #[test]
    fn rejects_a_group_writable_bubblewrap() {
        // Root ownership used to be enough to accept a 0775 executable even
        // when the run user belongs to its group.
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                owner_gid: 1000,
                mode: 0o775,
                setuid: false,
                file_capabilities: FileCapabilities::None,
                provenance: BubblewrapProvenance::Direct,
                version: MINIMUM_BUBBLEWRAP,
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapGroupWritable);
    }

    #[test]
    fn rejects_a_bubblewrap_with_file_capabilities() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                owner_gid: 0,
                mode: 0o755,
                setuid: false,
                file_capabilities: FileCapabilities::Present,
                provenance: BubblewrapProvenance::Direct,
                version: MINIMUM_BUBBLEWRAP,
            },
            ..trusted()
        };
        refused(&host, UnsupportedReason::BubblewrapHasCapabilities);
    }

    #[test]
    fn rejects_a_symlinked_bubblewrap_even_with_a_trusted_target() {
        for provenance in [
            BubblewrapProvenance::ViaSymlink {
                target_owner_uid: 0,
                target_mode: 0o755,
            },
            BubblewrapProvenance::ViaSymlink {
                target_owner_uid: 1000,
                target_mode: 0o755,
            },
        ] {
            let host = HostFacts {
                bubblewrap: BubblewrapFacts::System {
                    owner_uid: 0,
                    owner_gid: 0,
                    mode: 0o777,
                    setuid: false,
                    file_capabilities: FileCapabilities::None,
                    provenance,
                    version: MINIMUM_BUBBLEWRAP,
                },
                ..trusted()
            };
            // Provenance is refused before the link's own permissive mode, so
            // a trustworthy target cannot rescue a symlinked executable.
            refused(&host, UnsupportedReason::BubblewrapSymlinkProvenance);
        }
    }

    #[test]
    fn rejects_bubblewrap_older_than_the_configured_floor() {
        let host = HostFacts {
            bubblewrap: BubblewrapFacts::System {
                owner_uid: 0,
                owner_gid: 0,
                mode: 0o755,
                setuid: false,
                file_capabilities: FileCapabilities::None,
                provenance: BubblewrapProvenance::Direct,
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
