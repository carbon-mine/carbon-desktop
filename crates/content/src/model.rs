use crate::ContentError;
use carbon_compat::{
    is_safe_path_component, ContentKind, ProviderVersionId, Sha1Digest, Sha512Digest,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Sidecar filename inside `instances-v1/<id>/`.
pub const INDEX_FILE: &str = "content-index.json";
/// Staging filename for the next atomic sidecar write.
pub(crate) const INDEX_NEXT: &str = "content-index.next";
/// A sidecar larger than this is refused before parsing.
pub const MAX_INDEX_BYTES: u64 = 1024 * 1024;
/// Maximum number of records in one sidecar.
pub const MAX_ENTRIES: usize = 4096;
/// Maximum size of one managed file.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum total declared size of all managed files.
pub const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The recorded origin of one managed file.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ContentSource {
    /// Exact provider identity; never a slug, search label or range.
    Provider {
        #[serde(rename = "projectId")]
        project_id: String,
        #[serde(rename = "versionId")]
        version_id: String,
    },
    /// A file chosen from the local filesystem.
    Local,
}

impl ContentSource {
    pub fn project_id(&self) -> Option<&str> {
        match self {
            Self::Provider { project_id, .. } => Some(project_id),
            Self::Local => None,
        }
    }

    pub fn version_id(&self) -> Option<&str> {
        match self {
            Self::Provider { version_id, .. } => Some(version_id),
            Self::Local => None,
        }
    }
}

impl std::fmt::Display for ContentSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider {
                project_id,
                version_id,
            } => write!(formatter, "Modrinth {project_id} {version_id}"),
            Self::Local => formatter.write_str("Local file"),
        }
    }
}

/// One validated record in the sidecar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentEntry {
    pub(crate) filename: String,
    pub(crate) kind: ContentKind,
    pub(crate) size: u64,
    pub(crate) sha1: Sha1Digest,
    pub(crate) sha512: Sha512Digest,
    pub(crate) source: ContentSource,
    pub(crate) enabled: bool,
    pub(crate) pinned_at: Option<u64>,
    pub(crate) installed_at: u64,
}

impl ContentEntry {
    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn kind(&self) -> ContentKind {
        self.kind
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha1(&self) -> &Sha1Digest {
        &self.sha1
    }

    pub fn sha512(&self) -> &Sha512Digest {
        &self.sha512
    }

    pub fn source(&self) -> &ContentSource {
        &self.source
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn pinned_at(&self) -> Option<u64> {
        self.pinned_at
    }

    pub fn installed_at(&self) -> u64 {
        self.installed_at
    }
}

/// The validated schema-v1 sidecar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentIndex {
    pub(crate) format: u32,
    pub(crate) generation: u64,
    pub(crate) entries: Vec<ContentEntry>,
}

impl ContentIndex {
    pub(crate) fn empty() -> Self {
        Self {
            format: 1,
            generation: 0,
            entries: Vec::new(),
        }
    }

    /// Parse one bounded sidecar body. Unknown fields, bad identities, unsafe
    /// names, case aliases and over-limit records are typed refusals.
    pub fn parse(bytes: &[u8]) -> Result<Self, ContentError> {
        let wire: WireIndex =
            serde_json::from_slice(bytes).map_err(|_| ContentError::IndexInvalid)?;
        if wire.format != 1 {
            return Err(ContentError::IndexInvalid);
        }
        if wire.entries.len() > MAX_ENTRIES {
            return Err(ContentError::LimitExceeded);
        }
        let mut entries = Vec::with_capacity(wire.entries.len());
        for entry in wire.entries {
            entries.push(ContentEntry {
                kind: ContentKind::from_provider_type(&entry.kind)
                    .ok_or(ContentError::IndexInvalid)?,
                filename: entry.filename,
                size: entry.size,
                sha1: Sha1Digest::parse(&entry.sha1).map_err(|_| ContentError::IndexInvalid)?,
                sha512: Sha512Digest::parse(&entry.sha512)
                    .map_err(|_| ContentError::IndexInvalid)?,
                source: entry.source,
                enabled: entry.enabled,
                pinned_at: entry.pinned_at,
                installed_at: entry.installed_at,
            });
        }
        let index = Self {
            format: wire.format,
            generation: wire.generation,
            entries,
        };
        index.validate()?;
        Ok(index)
    }

    /// Encode one schema-v1 sidecar body after re-validating every record.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ContentError> {
        self.validate()?;
        let wire = WireIndex {
            format: self.format,
            generation: self.generation,
            entries: self
                .entries
                .iter()
                .map(|entry| WireEntry {
                    filename: entry.filename.clone(),
                    kind: entry.kind.provider_type().to_owned(),
                    size: entry.size,
                    sha1: entry.sha1.as_str().to_owned(),
                    sha512: entry.sha512.as_str().to_owned(),
                    source: entry.source.clone(),
                    enabled: entry.enabled,
                    pinned_at: entry.pinned_at,
                    installed_at: entry.installed_at,
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&wire).map_err(|_| ContentError::IndexInvalid)?;
        if bytes.len() as u64 > MAX_INDEX_BYTES {
            return Err(ContentError::IndexOversized);
        }
        Ok(bytes)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn entries(&self) -> &[ContentEntry] {
        &self.entries
    }

    pub(crate) fn find(&self, filename: &str) -> Option<&ContentEntry> {
        self.entries.iter().find(|entry| entry.filename == filename)
    }

    fn validate(&self) -> Result<(), ContentError> {
        if self.format != 1 {
            return Err(ContentError::IndexInvalid);
        }
        if self.entries.len() > MAX_ENTRIES {
            return Err(ContentError::LimitExceeded);
        }
        let mut names = BTreeSet::new();
        let mut total = 0u64;
        for entry in &self.entries {
            let is_jar = entry.filename.to_ascii_lowercase().ends_with(".jar");
            if !is_safe_path_component(&entry.filename)
                || (entry.kind == ContentKind::Mod && !is_jar)
            {
                return Err(ContentError::InvalidFilename);
            }
            if !names.insert(entry.filename.to_ascii_lowercase()) {
                return Err(ContentError::NameConflict);
            }
            if let ContentSource::Provider {
                project_id,
                version_id,
            } = &entry.source
            {
                ProviderVersionId::parse(project_id).map_err(|_| ContentError::IndexInvalid)?;
                ProviderVersionId::parse(version_id).map_err(|_| ContentError::IndexInvalid)?;
            }
            if entry.size > MAX_FILE_BYTES {
                return Err(ContentError::LimitExceeded);
            }
            total = total
                .checked_add(entry.size)
                .ok_or(ContentError::LimitExceeded)?;
            if total > MAX_TOTAL_BYTES {
                return Err(ContentError::LimitExceeded);
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WireIndex {
    format: u32,
    generation: u64,
    entries: Vec<WireEntry>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WireEntry {
    filename: String,
    kind: String,
    size: u64,
    sha1: String,
    sha512: String,
    source: ContentSource,
    enabled: bool,
    #[serde(default)]
    pinned_at: Option<u64>,
    installed_at: u64,
}
