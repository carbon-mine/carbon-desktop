// SPDX-License-Identifier: MPL-2.0
//! Create and recognize app-owned clone staging or backup reservations.
//!
//! The operation service must journal its IDs first, supply a pinned, private
//! parent and serialize changes to that parent. A matching reservation marker
//! establishes neither copy completeness nor permission to reclaim contents.

use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, DirBuilder, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use uuid::{Uuid, Variant, Version};

const MARKER: &str = ".carbon-reservation-v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReservationKind {
    CloneStage,
    Backup,
}

/// Validated IDs supplied by the operation's private journal. The source
/// instance, operation nonce and fresh destination must be distinct.
#[derive(Clone, Copy)]
pub struct Reservation {
    kind: ReservationKind,
    operation: Uuid,
    instance: Uuid,
    destination: Uuid,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ReserveError {
    /// The generated name was already occupied. Its contents were untouched.
    Occupied,
    /// Directory creation failed. Inspect the recorded name before retry.
    Unavailable,
    /// Creation succeeded but opening, marking or synchronization failed.
    /// Keep both the operation journal and the reservation.
    RecoveryRequired,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ReservationState {
    Absent,
    /// The marker matches the journal IDs and this opened directory.
    Matching,
    /// The reservation is inaccessible, incomplete, malformed or mismatched.
    Unproven,
}

impl Reservation {
    pub fn new(
        kind: ReservationKind,
        operation: Uuid,
        instance: Uuid,
        destination: Uuid,
    ) -> Option<Self> {
        if [operation, instance, destination].iter().all(|id| {
            id.get_variant() == Variant::RFC4122 && id.get_version() == Some(Version::Random)
        }) && operation != instance
            && operation != destination
            && instance != destination
        {
            Some(Self {
                kind,
                operation,
                instance,
                destination,
            })
        } else {
            None
        }
    }

    fn leaf(&self) -> String {
        match self.kind {
            ReservationKind::CloneStage => format!(".clone-{}", self.destination),
            ReservationKind::Backup => self.destination.to_string(),
        }
    }

    /// Reserve a fresh child under the app-owned parent. An error after mkdir
    /// preserves any partial evidence. Continue copying through the returned
    /// handle only while the owning service still holds its transaction lease.
    pub fn reserve(&self, parent: &Dir) -> Result<Dir, ReserveError> {
        let leaf = self.leaf();
        let builder = DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use cap_std::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        parent.create_dir_with(&leaf, &builder).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                ReserveError::Occupied
            } else {
                ReserveError::Unavailable
            }
        })?;
        let directory = parent
            .open_dir_nofollow(&leaf)
            .map_err(|_| ReserveError::RecoveryRequired)?;
        self.write_marker(&directory)
            .map_err(|_| ReserveError::RecoveryRequired)?;
        sync_directory(parent).map_err(|_| ReserveError::RecoveryRequired)?;
        Ok(directory)
    }

    fn write_marker(&self, directory: &Dir) -> io::Result<()> {
        let expected = self.marker_bytes(directory)?;
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = directory.open_with(MARKER, &options)?;
        file.write_all(expected.as_bytes())?;
        file.sync_all()?;
        sync_directory(directory)
    }

    /// Inspect one journal-recorded name without creating or changing any file.
    pub fn inspect(&self, parent: &Dir) -> ReservationState {
        let leaf = self.leaf();
        match parent.symlink_metadata(&leaf) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return ReservationState::Absent
            }
            Ok(meta) if meta.is_dir() && ordinary(&meta) => {}
            _ => return ReservationState::Unproven,
        }
        match parent
            .open_dir_nofollow(&leaf)
            .and_then(|dir| self.matches(&dir))
        {
            Ok(true) => ReservationState::Matching,
            _ => ReservationState::Unproven,
        }
    }

    fn matches(&self, directory: &Dir) -> io::Result<bool> {
        let expected = self.marker_bytes(directory)?;
        let meta = directory.symlink_metadata(MARKER)?;
        if !meta.is_file() || !ordinary(&meta) {
            return Ok(false);
        }
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = directory.open_with(MARKER, &options)?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || !ordinary(&meta)
            || meta.nlink() != 1
            || meta.len() != expected.len() as u64
        {
            return Ok(false);
        }
        let mut bytes = Vec::with_capacity(expected.len());
        file.take(expected.len() as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes == expected.as_bytes())
    }

    fn marker_bytes(&self, directory: &Dir) -> io::Result<String> {
        let meta = directory.dir_metadata()?;
        if !meta.is_dir() || !ordinary(&meta) || meta.ino() == 0 {
            return Err(io::Error::other(
                "Unable to identify the reservation directory",
            ));
        }
        let kind = match self.kind {
            ReservationKind::CloneStage => "clone-stage",
            ReservationKind::Backup => "backup",
        };
        Ok(format!(
            "carbon-reservation-v1\n{kind}\n{}\n{}\n{}\n{:016x}:{:016x}\n",
            self.operation,
            self.instance,
            self.destination,
            meta.dev(),
            meta.ino()
        ))
    }
}

fn ordinary(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn sync_directory(directory: &Dir) -> io::Result<()> {
    #[cfg(unix)]
    // A capability directory may use O_PATH on Linux. Open "." through
    // that handle to obtain a descriptor on which fsync is supported.
    return directory.open(".")?.sync_all();
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}
