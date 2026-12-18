//! Pure planning for a MultiMC-family instance migration.
//!
//! The plan turns a discovered source instance and the preview's opt-in choices
//! into one typed row per source field, a complete destination record and the
//! source trees publication may copy. It performs no I/O: discovery already
//! validated the source, and every destination path is validated again when the
//! migration is published. A setting the source did not override keeps the
//! existing Carbon default (2048 MiB, 1280x720) and its row says so.

use crate::source::SourceInstance;
use carbon_profiles::{
    migration::MigrationTree,
    normalized_name,
    validation::{
        MAX_MEMORY_MIB, MAX_WINDOW_HEIGHT, MAX_WINDOW_WIDTH, MIN_MEMORY_MIB, MIN_WINDOW_HEIGHT,
        MIN_WINDOW_WIDTH,
    },
    ImportedPack, LoaderSpec, NewProfile, ServerAddress, VanillaVersion,
};

/// Personal data and requirement choices made in the preview.
///
/// Worlds, screenshots and the saved server address are private data and stay
/// with the source unless the player opts in. Worlds are selected one at a time
/// by the names discovery recorded in [`SourceInstance::world_names`]; an empty
/// list copies no world and a name the source does not contain refuses the
/// plan. Options and the maximize request are never carried in this slice.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PlanOptions {
    /// World folders under `saves` the player selected, by name.
    pub worlds: Vec<String>,
    pub include_screenshots: bool,
    pub include_server_address: bool,
}

/// One source field shown as a plan row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanField {
    Name,
    Version,
    Memory,
    Window,
    Maximize,
    ServerAddress,
    Loader,
    Mods,
    Config,
    DefaultConfigs,
    Kubejs,
    ResourcePacks,
    ShaderPacks,
    Worlds,
    Screenshots,
    Options,
    Source,
}

/// What the plan does with one row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    /// The value is carried into the destination record or copied content.
    Mapped,
    /// The value is deliberately not carried.
    Omitted,
    /// The value makes the migration unpublishable.
    Refused,
}

/// Why a row has its decision. Variants never contain local paths.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlanReason {
    /// The value maps exactly.
    Mapped,
    /// The instance did not override this setting.
    SourceDidNotOverride,
    /// The category is empty in the source.
    Empty,
    /// The declared version is not one of the five supported identifiers.
    VersionUnsupported { declared: String },
    /// The player did not opt in to this personal data.
    OptInNotSelected,
    /// Only one loader requirement fits the destination record.
    AdditionalLoaderRequirement,
    /// The value stays with the source instead of being copied.
    NotCarried,
    /// The selected heap is outside the accepted destination range.
    MemoryOutsideRange { selected: u32 },
    /// The selected window is outside the accepted destination ranges.
    WindowOutsideRange { width: u32, height: u32 },
    /// The display name violates the destination name rule.
    NameRejected { detail: String },
    /// The saved address is not a valid destination.
    AddressRejected { detail: String },
    /// Sibling entries differ only by letter case.
    CaseCollision { paths: Vec<String> },
    /// A selected world is not one of the world folders discovery recorded.
    WorldMissing { names: Vec<String> },
}

/// One typed row of the migration preview.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlanRow {
    pub field: PlanField,
    pub decision: Decision,
    /// The value selected in the source, without local paths.
    pub selected: String,
    /// The value that applies in the destination.
    pub effective: String,
    pub reason: PlanReason,
}

impl PlanRow {
    fn new(
        field: PlanField,
        decision: Decision,
        selected: impl Into<String>,
        effective: impl Into<String>,
        reason: PlanReason,
    ) -> Self {
        Self {
            field,
            decision,
            selected: selected.into(),
            effective: effective.into(),
            reason,
        }
    }
}

/// The complete result of planning one migration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationPlan {
    pub rows: Vec<PlanRow>,
    /// The complete mapped record, or `None` when a required field was refused
    /// or omitted.
    pub record: Option<NewProfile>,
    /// Source trees publication copies when the record is accepted.
    pub trees: Vec<MigrationTree>,
    pub mapped: usize,
    pub omitted: usize,
    pub refused: usize,
}

impl MigrationPlan {
    pub fn row(&self, field: PlanField) -> Option<&PlanRow> {
        self.rows.iter().find(|row| row.field == field)
    }

    pub fn publishable(&self) -> bool {
        self.record.is_some()
    }
}

const MEMORY_RANGE: &str = "512 to 16384 MiB";
const WINDOW_RANGE: &str = "width 320 to 7680, height 240 to 4320 pixels";

/// Plan one migration from a discovered instance.
pub fn plan(source: &SourceInstance, options: PlanOptions) -> MigrationPlan {
    let mut rows = Vec::new();
    let mut publishable = true;

    let name = match normalized_name(&source.display_name) {
        Ok(value) => {
            rows.push(PlanRow::new(
                PlanField::Name,
                Decision::Mapped,
                &source.display_name,
                value,
                PlanReason::Mapped,
            ));
            Some(value.to_owned())
        }
        Err(detail) => {
            publishable = false;
            rows.push(PlanRow::new(
                PlanField::Name,
                Decision::Refused,
                &source.display_name,
                "1 to 80 characters without control or directional formatting characters",
                PlanReason::NameRejected { detail },
            ));
            None
        }
    };

    let version = VanillaVersion::ALL
        .into_iter()
        .find(|candidate| candidate.id() == source.version);
    match version {
        Some(candidate) => rows.push(PlanRow::new(
            PlanField::Version,
            Decision::Mapped,
            &source.version,
            candidate.id(),
            PlanReason::Mapped,
        )),
        None => {
            publishable = false;
            rows.push(PlanRow::new(
                PlanField::Version,
                Decision::Omitted,
                &source.version,
                "not migrated; choose a supported version",
                PlanReason::VersionUnsupported {
                    declared: source.version.clone(),
                },
            ));
        }
    }

    let mut memory_mib = 2048;
    match source.settings.memory_mib {
        Some(selected) if (MIN_MEMORY_MIB..=MAX_MEMORY_MIB).contains(&selected) => {
            memory_mib = selected;
            rows.push(PlanRow::new(
                PlanField::Memory,
                Decision::Mapped,
                format!("{selected} MiB"),
                format!("{selected} MiB"),
                PlanReason::Mapped,
            ));
        }
        Some(selected) => {
            publishable = false;
            rows.push(PlanRow::new(
                PlanField::Memory,
                Decision::Refused,
                format!("{selected} MiB"),
                MEMORY_RANGE,
                PlanReason::MemoryOutsideRange { selected },
            ));
        }
        None => rows.push(PlanRow::new(
            PlanField::Memory,
            Decision::Omitted,
            "not overridden",
            "2048 MiB (Carbon default)",
            PlanReason::SourceDidNotOverride,
        )),
    }

    let mut window = (1280, 720);
    match source.settings.window {
        Some(size)
            if (MIN_WINDOW_WIDTH..=MAX_WINDOW_WIDTH).contains(&size.width)
                && (MIN_WINDOW_HEIGHT..=MAX_WINDOW_HEIGHT).contains(&size.height) =>
        {
            window = (size.width, size.height);
            rows.push(PlanRow::new(
                PlanField::Window,
                Decision::Mapped,
                format!("{}x{}", size.width, size.height),
                format!("{}x{}", size.width, size.height),
                PlanReason::Mapped,
            ));
        }
        Some(size) => {
            publishable = false;
            rows.push(PlanRow::new(
                PlanField::Window,
                Decision::Refused,
                format!("{}x{}", size.width, size.height),
                WINDOW_RANGE,
                PlanReason::WindowOutsideRange {
                    width: size.width,
                    height: size.height,
                },
            ));
        }
        None => rows.push(PlanRow::new(
            PlanField::Window,
            Decision::Omitted,
            "not overridden",
            "1280x720 (Carbon default)",
            PlanReason::SourceDidNotOverride,
        )),
    }

    rows.push(PlanRow::new(
        PlanField::Maximize,
        Decision::Omitted,
        if source.settings.launch_maximized {
            "yes"
        } else {
            "no"
        },
        "not migrated",
        PlanReason::NotCarried,
    ));

    let mut server_address = None;
    match source.settings.server_address.as_deref() {
        None => rows.push(PlanRow::new(
            PlanField::ServerAddress,
            Decision::Omitted,
            "none",
            "no address",
            PlanReason::SourceDidNotOverride,
        )),
        Some(raw) if !options.include_server_address => rows.push(PlanRow::new(
            PlanField::ServerAddress,
            Decision::Omitted,
            raw,
            "not imported",
            PlanReason::OptInNotSelected,
        )),
        Some(raw) => match ServerAddress::parse(raw) {
            Ok(address) => {
                rows.push(PlanRow::new(
                    PlanField::ServerAddress,
                    Decision::Mapped,
                    raw,
                    address.as_str(),
                    PlanReason::Mapped,
                ));
                server_address = Some(address);
            }
            Err(detail) => {
                publishable = false;
                rows.push(PlanRow::new(
                    PlanField::ServerAddress,
                    Decision::Refused,
                    raw,
                    "a DNS name, IPv4 address or bracketed IPv6 address",
                    PlanReason::AddressRejected { detail },
                ));
            }
        },
    }

    let mut imported_pack = None;
    let mut loader_rows = 0;
    for component in &source.components {
        if component.uid == crate::source::MINECRAFT_UID {
            continue;
        }
        let selected = match component
            .version
            .as_deref()
            .or(component.cached_version.as_deref())
        {
            Some(value) => format!("{} {value}", component.uid),
            None => component.uid.clone(),
        };
        if loader_rows == 0 {
            let family = loader_family(&component.uid);
            let version = component
                .version
                .as_deref()
                .or(component.cached_version.as_deref());
            let loader = family
                .zip(version)
                .and_then(|(family, version)| LoaderSpec::from_provider(family, version).ok());
            imported_pack = Some(ImportedPack {
                name: source.display_name.clone(),
                loader,
                pending_files: 0,
            });
            rows.push(PlanRow::new(
                PlanField::Loader,
                Decision::Mapped,
                selected,
                "recorded as an imported-pack requirement",
                PlanReason::Mapped,
            ));
        } else {
            rows.push(PlanRow::new(
                PlanField::Loader,
                Decision::Omitted,
                selected,
                "only one loader requirement fits the record",
                PlanReason::AdditionalLoaderRequirement,
            ));
        }
        loader_rows += 1;
    }
    if loader_rows == 0 {
        rows.push(PlanRow::new(
            PlanField::Loader,
            Decision::Omitted,
            "none",
            "no loader requirement",
            PlanReason::SourceDidNotOverride,
        ));
    }

    let counts = source.categories;
    // A selection the discovered inventory does not contain is refused rather
    // than copied from a guessed path: the plan never widens what the user saw.
    let mut unknown_worlds: Vec<String> = options
        .worlds
        .iter()
        .filter(|name| !source.world_names.contains(*name))
        .cloned()
        .collect();
    unknown_worlds.sort();
    unknown_worlds.dedup();
    let categories = [
        (PlanField::Mods, "mods", counts.mods, true, "files"),
        (PlanField::Config, "config", counts.config, true, "files"),
        (
            PlanField::DefaultConfigs,
            "defaultconfigs",
            counts.default_configs,
            true,
            "files",
        ),
        (PlanField::Kubejs, "kubejs", counts.kubejs, true, "files"),
        (
            PlanField::ResourcePacks,
            "resourcepacks",
            counts.resource_packs,
            true,
            "files",
        ),
        (
            PlanField::ShaderPacks,
            "shaderpacks",
            counts.shader_packs,
            true,
            "files",
        ),
        (
            PlanField::Worlds,
            "saves",
            counts.worlds,
            !options.worlds.is_empty(),
            "folders",
        ),
        (
            PlanField::Screenshots,
            "screenshots",
            counts.screenshots,
            options.include_screenshots,
            "files",
        ),
    ];
    let mut trees = Vec::new();
    let game = source.game_directory.folder_name();
    for (field, directory, count, included, unit) in categories {
        let selected = if count == 1 {
            format!("1 {}", unit.trim_end_matches('s'))
        } else {
            format!("{count} {unit}")
        };
        if field == PlanField::Worlds && !unknown_worlds.is_empty() {
            publishable = false;
            rows.push(PlanRow::new(
                field,
                Decision::Refused,
                unknown_worlds.join(", "),
                "select only worlds the source contains",
                PlanReason::WorldMissing {
                    names: unknown_worlds.clone(),
                },
            ));
        } else if count == 0 {
            rows.push(PlanRow::new(
                field,
                Decision::Omitted,
                selected,
                "nothing to copy",
                PlanReason::Empty,
            ));
        } else if !included {
            rows.push(PlanRow::new(
                field,
                Decision::Omitted,
                selected,
                "not copied",
                PlanReason::OptInNotSelected,
            ));
        } else if field == PlanField::Worlds {
            let chosen = source
                .world_names
                .iter()
                .filter(|world| options.worlds.contains(*world))
                .count();
            rows.push(PlanRow::new(
                field,
                Decision::Mapped,
                options.worlds.join(", "),
                if chosen == count {
                    selected
                } else {
                    format!("{chosen} of {count} folders")
                },
                PlanReason::Mapped,
            ));
            for world in &source.world_names {
                if options.worlds.contains(world) {
                    trees.push(MigrationTree {
                        source: format!("{game}/{directory}/{world}"),
                        destination: format!("{directory}/{world}"),
                    });
                }
            }
        } else {
            rows.push(PlanRow::new(
                field,
                Decision::Mapped,
                selected.clone(),
                selected,
                PlanReason::Mapped,
            ));
            trees.push(MigrationTree {
                source: format!("{game}/{directory}"),
                destination: directory.to_owned(),
            });
        }
    }

    rows.push(PlanRow::new(
        PlanField::Options,
        Decision::Omitted,
        if source.settings.options_file {
            "options.txt"
        } else {
            "none"
        },
        "kept with the source",
        PlanReason::NotCarried,
    ));

    if source.case_collisions.is_empty() {
        rows.push(PlanRow::new(
            PlanField::Source,
            Decision::Mapped,
            "no case-only aliases",
            "accepted",
            PlanReason::Mapped,
        ));
    } else {
        publishable = false;
        let paths: Vec<String> = source
            .case_collisions
            .iter()
            .flat_map(|collision| collision.paths.clone())
            .collect();
        rows.push(PlanRow::new(
            PlanField::Source,
            Decision::Refused,
            "case-only aliases",
            "unique relative names",
            PlanReason::CaseCollision {
                paths: paths.clone(),
            },
        ));
    }

    let record = if publishable {
        name.zip(version).map(|(name, version)| {
            let mut record = NewProfile::new(name, version)
                .with_memory(memory_mib)
                .with_window(window.0, window.1)
                .with_server_address(server_address);
            if let Some(pack) = imported_pack {
                record = record.with_imported_pack(pack);
            }
            record
        })
    } else {
        None
    };
    if record.is_none() {
        trees.clear();
    }
    let count = |decision: Decision| rows.iter().filter(|row| row.decision == decision).count();
    MigrationPlan {
        mapped: count(Decision::Mapped),
        omitted: count(Decision::Omitted),
        refused: count(Decision::Refused),
        rows,
        record,
        trees,
    }
}

/// Map a Prism component identifier to a loader provider family.
fn loader_family(uid: &str) -> Option<&'static str> {
    match uid {
        "net.fabricmc.fabric-loader" => Some("fabric"),
        "net.minecraftforge" => Some("forge"),
        "net.neoforged" => Some("neoforge"),
        "org.quiltmc.quilt-loader" => Some("quilt"),
        _ => None,
    }
}
