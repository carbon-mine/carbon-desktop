//! Pure offline binding for pinned Fabric and Quilt loader metadata.
//!
//! This is the narrow CDESK-34 preparation prerequisite: one exact
//! [`RuntimeTarget`] is bound to one already-pinned, family-specific HTTPS
//! [`FileIdentity`]. It records descriptor data only. It performs no fetch,
//! byte verification, filesystem write, archive parse, process launch or
//! qualification.
//!
//! ## Deliberate gaps
//!
//! The qualification contract does not establish a provider wire schema, an
//! approved host list, a metadata byte ceiling, or an observation-time shape
//! for this prerequisite, so none is invented here. A later resolver must still
//! parse the verified document, reject unknown or conflicting profile fields,
//! and bind the document's exact game, loader, libraries, main class and
//! arguments before any install or launch is attempted. A descriptor length is
//! required to be non-zero, but no upper bound is applied because no reviewed
//! metadata limit exists in the contract.

use carbon_compat::{
    FileIdentity, FileOrigin, GameVersion, LoaderFamily, LoaderSpec, RuntimeTarget,
};
use std::{error::Error, fmt};

fn supported_family(family: LoaderFamily) -> bool {
    matches!(family, LoaderFamily::Fabric | LoaderFamily::Quilt)
}

fn family_label(family: LoaderFamily) -> &'static str {
    family.provider_id()
}

/// A typed reason a pinned loader metadata descriptor or binding was rejected.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoaderMetadataError {
    /// The selected runtime target has no exact loader build.
    LoaderNotSelected,
    /// The family is outside the CDESK-34 Fabric and Quilt scope.
    UnsupportedFamily(LoaderFamily),
    /// The descriptor belongs to a different family than the selected target.
    FamilyMismatch {
        selected: LoaderFamily,
        descriptor: LoaderFamily,
    },
    /// The descriptor was pinned for a different exact Minecraft version.
    GameVersionMismatch {
        selected: GameVersion,
        descriptor: GameVersion,
    },
    /// The descriptor was pinned for a different exact loader build.
    LoaderVersionMismatch {
        selected: LoaderSpec,
        descriptor: LoaderSpec,
    },
    /// The descriptor does not declare a non-zero pinned byte length.
    UnpinnedDescriptor,
    /// A descriptor origin is not one exact HTTPS source.
    InsecureOrigin,
}

impl fmt::Display for LoaderMetadataError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LoaderNotSelected => {
                formatter.write_str("loader metadata requires one exact selected loader build")
            }
            Self::UnsupportedFamily(family) => write!(
                formatter,
                "{} loader metadata is outside the Fabric and Quilt scope",
                family_label(*family)
            ),
            Self::FamilyMismatch {
                selected,
                descriptor,
            } => write!(
                formatter,
                "selected {} loader does not match a {} metadata descriptor",
                family_label(*selected),
                family_label(*descriptor)
            ),
            Self::GameVersionMismatch {
                selected,
                descriptor,
            } => write!(
                formatter,
                "loader metadata descriptor targets Minecraft {descriptor}, not the selected Minecraft {selected}"
            ),
            Self::LoaderVersionMismatch {
                selected,
                descriptor,
            } => write!(
                formatter,
                "loader metadata descriptor targets {descriptor}, not the selected {selected}"
            ),
            Self::UnpinnedDescriptor => formatter
                .write_str("loader metadata descriptor requires a non-zero pinned byte length"),
            Self::InsecureOrigin => {
                formatter.write_str("loader metadata descriptor requires only exact HTTPS origins")
            }
        }
    }
}

impl Error for LoaderMetadataError {}

/// One already-pinned metadata descriptor for an exact game and loader build.
///
/// The descriptor records the declared HTTPS source and both digests through
/// [`FileIdentity`]. It grants no acquisition, write, install or launch
/// authority, and the origin is descriptor data rather than an approved host
/// claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoaderMetadataDescriptor {
    game_version: GameVersion,
    loader: LoaderSpec,
    identity: FileIdentity,
}

impl LoaderMetadataDescriptor {
    /// Validate and record one pinned descriptor for a supported family.
    ///
    /// Digests are validated by the shared [`FileIdentity`] types. This checks
    /// the constraints the existing model establishes: a supported family, a
    /// non-zero byte length, and exact HTTPS origins.
    pub fn pinned(
        game_version: GameVersion,
        loader: LoaderSpec,
        identity: FileIdentity,
    ) -> Result<Self, LoaderMetadataError> {
        if !supported_family(loader.family()) {
            return Err(LoaderMetadataError::UnsupportedFamily(loader.family()));
        }
        if identity.size() == 0 {
            return Err(LoaderMetadataError::UnpinnedDescriptor);
        }
        for origin in identity.origins() {
            FileOrigin::https(origin.as_str()).map_err(|_| LoaderMetadataError::InsecureOrigin)?;
        }
        Ok(Self {
            game_version,
            loader,
            identity,
        })
    }

    pub fn game_version(&self) -> &GameVersion {
        &self.game_version
    }

    pub fn loader(&self) -> &LoaderSpec {
        &self.loader
    }

    pub fn family(&self) -> LoaderFamily {
        self.loader.family()
    }

    pub fn identity(&self) -> &FileIdentity {
        &self.identity
    }
}

/// One exact runtime target bound to its matching pinned descriptor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PinnedLoaderMetadata {
    target: RuntimeTarget,
    loader: LoaderSpec,
    descriptor: LoaderMetadataDescriptor,
}

impl PinnedLoaderMetadata {
    /// Bind the exact selected target to the descriptor pinned for it.
    ///
    /// Missing loaders, unsupported families, family mismatches, and different
    /// game or loader versions fail closed. A successful binding is metadata
    /// only and does not authorize a download, install or launch.
    pub fn bind(
        target: RuntimeTarget,
        descriptor: LoaderMetadataDescriptor,
    ) -> Result<Self, LoaderMetadataError> {
        let loader = target
            .loader()
            .cloned()
            .ok_or(LoaderMetadataError::LoaderNotSelected)?;
        if !supported_family(loader.family()) {
            return Err(LoaderMetadataError::UnsupportedFamily(loader.family()));
        }
        if loader.family() != descriptor.family() {
            return Err(LoaderMetadataError::FamilyMismatch {
                selected: loader.family(),
                descriptor: descriptor.family(),
            });
        }
        if target.game_version() != descriptor.game_version() {
            return Err(LoaderMetadataError::GameVersionMismatch {
                selected: target.game_version().clone(),
                descriptor: descriptor.game_version().clone(),
            });
        }
        if &loader != descriptor.loader() {
            return Err(LoaderMetadataError::LoaderVersionMismatch {
                selected: loader,
                descriptor: descriptor.loader().clone(),
            });
        }
        Ok(Self {
            target,
            loader,
            descriptor,
        })
    }

    pub fn target(&self) -> &RuntimeTarget {
        &self.target
    }

    pub fn game_version(&self) -> &GameVersion {
        self.target.game_version()
    }

    pub fn loader(&self) -> &LoaderSpec {
        &self.loader
    }

    pub fn descriptor(&self) -> &LoaderMetadataDescriptor {
        &self.descriptor
    }

    pub fn identity(&self) -> &FileIdentity {
        self.descriptor.identity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_compat::{Sha1Digest, Sha512Digest};

    const SHA1: &str = "1405f71d09f4bb2ddec7ac1b1b86e4dc414a9fcb";
    const SHA512: &str = "54e9cbff620dd44b88d61ae04859d808f6d21b5127b061343eb6928604d123d14432d051dd1783f263299e4f2b25a8ea9628967c837e6e10334eb251860bd524";

    fn game(value: &str) -> GameVersion {
        GameVersion::parse(value).unwrap()
    }

    fn fabric(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("fabric", version).unwrap()
    }

    fn quilt(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("quilt", version).unwrap()
    }

    fn forge(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("forge", version).unwrap()
    }

    fn neoforge(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("neoforge", version).unwrap()
    }

    fn identity(origin: &str, size: u64) -> FileIdentity {
        FileIdentity::new(
            FileOrigin::https(origin).unwrap(),
            size,
            Sha1Digest::parse(SHA1).unwrap(),
            Sha512Digest::parse(SHA512).unwrap(),
        )
    }

    fn target(game_version: &str, loader: LoaderSpec) -> RuntimeTarget {
        RuntimeTarget::new(game(game_version), Some(loader))
    }

    fn descriptor(game_version: &str, loader: LoaderSpec, size: u64) -> LoaderMetadataDescriptor {
        LoaderMetadataDescriptor::pinned(
            game(game_version),
            loader,
            identity("https://example.invalid/loader-metadata.json", size),
        )
        .unwrap()
    }

    #[test]
    fn exact_fabric_and_quilt_targets_bind_to_their_pinned_descriptor() {
        for (game_version, loader) in [
            ("1.21.1", fabric("0.16.10")),
            ("1.21.1", quilt("0.27.1-beta.1")),
        ] {
            let selected = target(game_version, loader.clone());
            let pinned = descriptor(game_version, loader.clone(), 42);
            let bound = PinnedLoaderMetadata::bind(selected.clone(), pinned.clone()).unwrap();

            assert_eq!(bound.target(), &selected);
            assert_eq!(bound.game_version().as_str(), game_version);
            assert_eq!(bound.loader(), &loader);
            assert_eq!(bound.descriptor(), &pinned);
            assert_eq!(bound.identity().size(), 42);
            assert_eq!(
                bound.identity().origin().as_str(),
                "https://example.invalid/loader-metadata.json"
            );
        }
    }

    #[test]
    fn competing_families_fail_closed_naming_both() {
        let selected = target("1.21.1", fabric("0.16.10"));
        let pinned = descriptor("1.21.1", quilt("0.27.1-beta.1"), 42);

        let error = PinnedLoaderMetadata::bind(selected, pinned).unwrap_err();
        assert_eq!(
            error,
            LoaderMetadataError::FamilyMismatch {
                selected: LoaderFamily::Fabric,
                descriptor: LoaderFamily::Quilt,
            }
        );
        let text = error.to_string();
        assert!(text.contains("fabric"), "{text}");
        assert!(text.contains("quilt"), "{text}");
    }

    #[test]
    fn different_game_or_loader_versions_are_refused() {
        let selected = target("1.21.1", fabric("0.16.10"));

        let other_game = descriptor("1.20.1", fabric("0.16.10"), 42);
        assert_eq!(
            PinnedLoaderMetadata::bind(selected.clone(), other_game).unwrap_err(),
            LoaderMetadataError::GameVersionMismatch {
                selected: game("1.21.1"),
                descriptor: game("1.20.1"),
            }
        );

        let other_loader = descriptor("1.21.1", fabric("0.16.9"), 42);
        assert_eq!(
            PinnedLoaderMetadata::bind(selected, other_loader).unwrap_err(),
            LoaderMetadataError::LoaderVersionMismatch {
                selected: fabric("0.16.10"),
                descriptor: fabric("0.16.9"),
            }
        );
    }

    #[test]
    fn forge_and_neoforge_are_outside_this_scope() {
        for loader in [forge("47.2.0"), neoforge("21.1.1")] {
            assert_eq!(
                LoaderMetadataDescriptor::pinned(
                    game("1.21.1"),
                    loader.clone(),
                    identity("https://example.invalid/loader-metadata.json", 42),
                )
                .unwrap_err(),
                LoaderMetadataError::UnsupportedFamily(loader.family())
            );

            let pinned = descriptor("1.21.1", fabric("0.16.10"), 42);
            assert_eq!(
                PinnedLoaderMetadata::bind(target("1.21.1", loader.clone()), pinned).unwrap_err(),
                LoaderMetadataError::UnsupportedFamily(loader.family())
            );
        }
    }

    #[test]
    fn a_vanilla_target_has_no_loader_metadata_to_bind() {
        let selected = RuntimeTarget::new(game("1.21.1"), None);
        let pinned = descriptor("1.21.1", fabric("0.16.10"), 42);
        assert_eq!(
            PinnedLoaderMetadata::bind(selected, pinned).unwrap_err(),
            LoaderMetadataError::LoaderNotSelected
        );
    }

    #[test]
    fn unpinned_lengths_and_insecure_origins_are_refused() {
        assert_eq!(
            LoaderMetadataDescriptor::pinned(
                game("1.21.1"),
                fabric("0.16.10"),
                identity("https://example.invalid/loader-metadata.json", 0),
            )
            .unwrap_err(),
            LoaderMetadataError::UnpinnedDescriptor
        );

        let insecure = FileIdentity::new(
            FileOrigin::declared("http://example.invalid/loader-metadata.json").unwrap(),
            42,
            Sha1Digest::parse(SHA1).unwrap(),
            Sha512Digest::parse(SHA512).unwrap(),
        );
        assert_eq!(
            LoaderMetadataDescriptor::pinned(game("1.21.1"), fabric("0.16.10"), insecure)
                .unwrap_err(),
            LoaderMetadataError::InsecureOrigin
        );

        let mixed = FileIdentity::with_origins(
            [
                FileOrigin::https("https://example.invalid/loader-metadata.json").unwrap(),
                FileOrigin::declared("http://mirror.invalid/loader-metadata.json").unwrap(),
            ],
            42,
            Sha1Digest::parse(SHA1).unwrap(),
            Sha512Digest::parse(SHA512).unwrap(),
        )
        .unwrap();
        assert_eq!(
            LoaderMetadataDescriptor::pinned(game("1.21.1"), fabric("0.16.10"), mixed).unwrap_err(),
            LoaderMetadataError::InsecureOrigin
        );
    }
}
