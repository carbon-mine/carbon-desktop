/* SPDX-License-Identifier: MPL-2.0 */
//! Opt-in import of saved multiplayer servers from a vanilla `servers.dat`.
//!
//! The selected file is untrusted local input. This module reads only the
//! bounded shape Carbon needs: a gzip-compressed, big-endian NBT document whose
//! root compound holds a `servers` list of compounds with `name`, `ip` and an
//! optional `icon`/`acceptTextures`. Every other tag is skipped without being
//! interpreted, every length is checked against a fixed budget before any
//! allocation, and decompression stops at a fixed output budget. A file that
//! cannot be read completely is refused as a whole.
//!
//! Import policy: addresses already saved for the instance are skipped and
//! counted, and an import that would grow the destination list past the
//! documented 64-entry bound is refused entirely rather than applied in part.
//! A half-imported server list is worse to explain than a refused one.

use crate::targets::{change_instance_targets, instance_targets, TargetAction};
use crate::{validate_target_label, SavedDestination, ServerAddress};
use flate2::bufread::GzDecoder;
use std::{
    collections::HashSet,
    fmt,
    fs::{self, File},
    io::{self, Read},
    path::Path,
};
use uuid::Uuid;

const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_DECOMPRESSED_BYTES: usize = 8 * 1024 * 1024;
const MAX_SERVERS: usize = 4096;
const MAX_SERVER_NAME_BYTES: usize = 64;
const MAX_SERVER_ADDRESS_BYTES: usize = 255;
const MAX_NBT_DEPTH: u8 = 8;

/// A typed, user-presentable reason the selected file was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ServersDatError {
    SourceUnreadable(String),
    SourceTooLarge {
        bytes: u64,
        limit: u64,
    },
    DecompressedTooLarge {
        limit: usize,
    },
    NotGzip,
    UnsupportedGzip(&'static str),
    Truncated,
    TrailingBytes,
    InvalidDeflate(&'static str),
    InvalidNbt(&'static str),
    UnsupportedTag(u8),
    UnexpectedTag {
        context: &'static str,
        expected: u8,
        found: u8,
    },
    DepthExceeded {
        limit: u8,
    },
    TooManyServers {
        count: usize,
        limit: usize,
    },
    NameTooLong {
        index: usize,
        bytes: usize,
        limit: usize,
    },
    AddressTooLong {
        index: usize,
        bytes: usize,
        limit: usize,
    },
    BadChecksum,
}

impl fmt::Display for ServersDatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceUnreadable(detail) => {
                write!(f, "The selected file could not be read: {detail}.")
            }
            Self::SourceTooLarge { bytes, limit } => write!(
                f,
                "The selected file is {bytes} bytes; Carbon reads at most {limit} bytes."
            ),
            Self::DecompressedTooLarge { limit } => write!(
                f,
                "The selected file expands beyond {limit} bytes. Nothing was imported."
            ),
            Self::NotGzip => {
                f.write_str("The selected file is not a gzip-compressed Minecraft server list.")
            }
            Self::UnsupportedGzip(reason) => {
                write!(f, "The selected file has an unsupported gzip header: {reason}.")
            }
            Self::Truncated => {
                f.write_str("The selected file ends before the saved server list is complete.")
            }
            Self::TrailingBytes => {
                f.write_str("The selected file has data after the saved server list.")
            }
            Self::InvalidDeflate(reason) => {
                write!(f, "The selected file is corrupt: {reason}.")
            }
            Self::InvalidNbt(reason) => {
                write!(f, "The selected file is not a readable Minecraft server list: {reason}.")
            }
            Self::UnsupportedTag(tag) => write!(
                f,
                "The selected file uses unsupported NBT tag type {tag}. Nothing was imported."
            ),
            Self::UnexpectedTag {
                context,
                expected,
                found,
            } => write!(
                f,
                "The selected file has NBT tag type {found} for {context}; expected {expected}."
            ),
            Self::DepthExceeded { limit } => write!(
                f,
                "The selected file nests NBT data deeper than {limit} levels."
            ),
            Self::TooManyServers { count, limit } => write!(
                f,
                "The selected file lists {count} servers; Carbon imports at most {limit} at once."
            ),
            Self::NameTooLong {
                index,
                bytes,
                limit,
            } => write!(
                f,
                "Server {index} in the selected file has a {bytes}-byte name; the limit is {limit} bytes."
            ),
            Self::AddressTooLong {
                index,
                bytes,
                limit,
            } => write!(
                f,
                "Server {index} in the selected file has a {bytes}-byte address; the limit is {limit} bytes."
            ),
            Self::BadChecksum => {
                f.write_str("The selected file is corrupt: its gzip checksum does not match.")
            }
        }
    }
}

impl std::error::Error for ServersDatError {}

/// Counts from a completed import, suitable for a status line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerImport {
    pub imported: usize,
    pub skipped: usize,
    pub listed: usize,
}

impl ServerImport {
    /// One sentence describing what changed, for the popup's message area.
    pub fn message(&self) -> String {
        match (self.imported, self.skipped) {
            (0, 0) => "The selected file does not list any saved servers.".to_owned(),
            (0, 1) => "No new saved servers were imported. 1 already saved was skipped.".to_owned(),
            (0, skipped) => {
                format!("No new saved servers were imported. {skipped} already saved were skipped.")
            }
            (1, 0) => "Imported 1 saved server.".to_owned(),
            (imported, 0) => format!("Imported {imported} saved servers."),
            (1, 1) => "Imported 1 saved server. Skipped 1 already saved.".to_owned(),
            (1, skipped) => {
                format!("Imported 1 saved server. Skipped {skipped} already saved.")
            }
            (imported, 1) => {
                format!("Imported {imported} saved servers. Skipped 1 already saved.")
            }
            (imported, skipped) => {
                format!("Imported {imported} saved servers. Skipped {skipped} already saved.")
            }
        }
    }
}

/// Import every usable saved server from `source` into `instance`'s saved
/// destinations, once, through the existing single-row compare-and-swap.
///
/// A bound instance, an unreadable or malformed file, an unusable address, or a
/// merged list over the 64-entry bound refuses the entire import before
/// publishing, so the existing preference document is left untouched.
pub fn import_saved_servers(
    root: &Path,
    instance: Uuid,
    source: &Path,
) -> Result<ServerImport, String> {
    let servers = read_saved_servers(source).map_err(|error| error.to_string())?;
    let listed = servers.len();
    let current = instance_targets(root, instance)?;

    let mut seen: HashSet<String> = current
        .destinations
        .iter()
        .map(|saved| saved.address.as_str().to_owned())
        .collect();
    let mut rows = Vec::new();
    let mut skipped = 0usize;
    for (position, server) in servers.iter().enumerate() {
        let index = position + 1;
        let address = ServerAddress::parse(&server.ip).map_err(|_| {
            format!(
                "Server {index} in the selected file has an address Carbon cannot use. Nothing was imported."
            )
        })?;
        if !seen.insert(address.as_str().to_owned()) {
            skipped += 1;
            continue;
        }
        let name = match validate_target_label(&server.name) {
            Ok(name) => name.to_owned(),
            // An empty or unusable display name falls back to the address so the
            // row is still identifiable; a final short fallback keeps the label
            // bound even for a very long address.
            Err(_) => match validate_target_label(&server.ip) {
                Ok(name) => name.to_owned(),
                Err(_) => format!("Server {index}"),
            },
        };
        rows.push(SavedDestination {
            id: Uuid::new_v4(),
            name,
            address,
        });
    }

    if rows.is_empty() {
        return Ok(ServerImport {
            imported: 0,
            skipped,
            listed,
        });
    }
    let imported = rows.len();
    change_instance_targets(
        root,
        instance,
        current.revision,
        TargetAction::ImportDestinations(rows),
    )?;
    Ok(ServerImport {
        imported,
        skipped,
        listed,
    })
}

fn read_saved_servers(source: &Path) -> Result<Vec<ImportedServer>, ServersDatError> {
    let bytes = read_source(source)?;
    let payload = decompress(bytes)?;
    parse_servers(&payload)
}

fn read_source(source: &Path) -> Result<Vec<u8>, ServersDatError> {
    let metadata = fs::metadata(source)
        .map_err(|error| ServersDatError::SourceUnreadable(error.to_string()))?;
    if !metadata.is_file() {
        return Err(ServersDatError::SourceUnreadable(
            "the path is not a regular file".to_owned(),
        ));
    }
    if metadata.len() > MAX_SOURCE_BYTES {
        return Err(ServersDatError::SourceTooLarge {
            bytes: metadata.len(),
            limit: MAX_SOURCE_BYTES,
        });
    }
    let mut bytes = Vec::new();
    File::open(source)
        .map_err(|error| ServersDatError::SourceUnreadable(error.to_string()))?
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ServersDatError::SourceUnreadable(error.to_string()))?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(ServersDatError::SourceTooLarge {
            bytes: bytes.len() as u64,
            limit: MAX_SOURCE_BYTES,
        });
    }
    Ok(bytes)
}

// --- gzip container -------------------------------------------------------

/// A gzip member header with every optional field absent.
const PLAIN_HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
const TRAILER_BYTES: usize = 8;
/// What flate2 reports when a member's trailer disagrees with its contents.
const CHECKSUM_MISMATCH: &str = "corrupt gzip stream does not have a matching checksum";

/// Inflates exactly one gzip member, refusing anything else in the file.
///
/// The deflate stream itself is flate2's; Carbon keeps the decisions the
/// decoder cannot make: which headers are acceptable, how much output is too
/// much, and that nothing may follow the member.
fn decompress(mut bytes: Vec<u8>) -> Result<Vec<u8>, ServersDatError> {
    let header = header_len(&bytes)?;
    // The header was judged above by rules that are deliberately not flate2's:
    // the header checksum is unchecked and the name and comment are not capped.
    // Swap in an equivalent header without optional fields so flate2 sees only
    // the deflate stream and its trailer.
    let stream = bytes.len() - header;
    bytes.copy_within(header.., PLAIN_HEADER.len());
    bytes.truncate(PLAIN_HEADER.len() + stream);
    bytes[..PLAIN_HEADER.len()].copy_from_slice(&PLAIN_HEADER);

    // One byte past the bound is read so an oversized stream is told apart
    // from one that ends exactly at it.
    let mut decoder = GzDecoder::new(bytes.as_slice());
    let mut payload = Vec::new();
    let read = (&mut decoder)
        .take(MAX_DECOMPRESSED_BYTES as u64 + 1)
        .read_to_end(&mut payload);
    if payload.len() > MAX_DECOMPRESSED_BYTES {
        return Err(ServersDatError::DecompressedTooLarge {
            limit: MAX_DECOMPRESSED_BYTES,
        });
    }
    let unread = decoder.get_ref().len();
    read.map_err(|error| member_error(&error, unread))?;
    // A single-member decoder stops after the trailer and leaves whatever
    // follows it unread, whether that is a second member or stray bytes.
    if unread != 0 {
        return Err(ServersDatError::TrailingBytes);
    }
    Ok(payload)
}

fn member_error(error: &io::Error, unread: usize) -> ServersDatError {
    if error.to_string() == CHECKSUM_MISMATCH {
        ServersDatError::BadChecksum
    } else if unread < TRAILER_BYTES {
        // The input ran out before the trailer did.
        ServersDatError::Truncated
    } else {
        ServersDatError::InvalidDeflate("the deflate stream cannot be decoded")
    }
}

/// Checks the member header and returns its length in bytes.
fn header_len(bytes: &[u8]) -> Result<usize, ServersDatError> {
    let mut reader = ByteReader::new(bytes);
    let magic = reader.take(2)?;
    if magic[0] != 0x1f || magic[1] != 0x8b {
        return Err(ServersDatError::NotGzip);
    }
    if reader.byte()? != 8 {
        return Err(ServersDatError::UnsupportedGzip(
            "the compression method is not deflate",
        ));
    }
    let flags = reader.byte()?;
    if flags & 0xe0 != 0 {
        return Err(ServersDatError::UnsupportedGzip(
            "reserved header flags are set",
        ));
    }
    reader.take(6)?; // modification time, extra flags, operating system
    if flags & 0x04 != 0 {
        let xlen = u16::from_le_bytes([reader.byte()?, reader.byte()?]) as usize;
        reader.take(xlen)?;
    }
    if flags & 0x08 != 0 {
        reader.skip_c_string()?;
    }
    if flags & 0x10 != 0 {
        reader.skip_c_string()?;
    }
    if flags & 0x02 != 0 {
        reader.take(2)?; // header CRC; the payload CRC in the trailer is the real check
    }
    Ok(reader.position())
}

struct ByteReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> ByteReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ServersDatError> {
        let end = self
            .at
            .checked_add(count)
            .ok_or(ServersDatError::Truncated)?;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or(ServersDatError::Truncated)?;
        self.at = end;
        Ok(slice)
    }

    fn byte(&mut self) -> Result<u8, ServersDatError> {
        Ok(self.take(1)?[0])
    }

    fn skip_c_string(&mut self) -> Result<(), ServersDatError> {
        let rest = &self.bytes[self.at..];
        let length = rest
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(ServersDatError::Truncated)?;
        self.at += length + 1;
        Ok(())
    }

    fn position(&self) -> usize {
        self.at
    }
}
// --- NBT ------------------------------------------------------------------

const TAG_BYTE: u8 = 1;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;

#[derive(Debug)]
struct ImportedServer {
    name: String,
    ip: String,
}

struct Nbt<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Nbt<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ServersDatError> {
        let end = self
            .at
            .checked_add(count)
            .ok_or(ServersDatError::Truncated)?;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or(ServersDatError::Truncated)?;
        self.at = end;
        Ok(slice)
    }

    fn byte(&mut self) -> Result<u8, ServersDatError> {
        Ok(self.take(1)?[0])
    }

    fn short(&mut self) -> Result<u16, ServersDatError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn int(&mut self) -> Result<i32, ServersDatError> {
        let bytes = self.take(4)?;
        Ok(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    /// Tag and field names are compared, never retained, so an oversized name
    /// costs no allocation beyond the input itself.
    fn name(&mut self) -> Result<&'a str, ServersDatError> {
        let length = self.short()? as usize;
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes)
            .map_err(|_| ServersDatError::InvalidNbt("a tag name is not valid UTF-8"))
    }

    fn skip_text(&mut self) -> Result<(), ServersDatError> {
        let length = self.short()? as usize;
        self.take(length)?;
        Ok(())
    }

    fn bounded_text(
        &mut self,
        limit: usize,
        context: &'static str,
        index: usize,
    ) -> Result<String, ServersDatError> {
        let length = self.short()? as usize;
        if length > limit {
            return Err(match context {
                "name" => ServersDatError::NameTooLong {
                    index,
                    bytes: length,
                    limit,
                },
                _ => ServersDatError::AddressTooLong {
                    index,
                    bytes: length,
                    limit,
                },
            });
        }
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| ServersDatError::InvalidNbt("a server field is not valid UTF-8"))
    }

    fn skip_payload(&mut self, tag: u8, depth: u8) -> Result<(), ServersDatError> {
        match tag {
            0 => Err(ServersDatError::InvalidNbt("a tag ends inside a value")),
            1 => {
                self.take(1)?;
                Ok(())
            }
            2 => {
                self.take(2)?;
                Ok(())
            }
            3 | 5 => {
                self.take(4)?;
                Ok(())
            }
            4 | 6 => {
                self.take(8)?;
                Ok(())
            }
            7 => {
                let length = self.int()?;
                if length < 0 {
                    return Err(ServersDatError::InvalidNbt(
                        "a byte array has a negative length",
                    ));
                }
                self.take(length as usize)?;
                Ok(())
            }
            8 => self.skip_text(),
            9 => {
                let element = self.byte()?;
                let length = self.int()?;
                if length < 0 {
                    return Err(ServersDatError::InvalidNbt("a list has a negative length"));
                }
                let length = length as usize;
                if element == 0 && length > 0 {
                    return Err(ServersDatError::InvalidNbt(
                        "a list mixes an empty element type with entries",
                    ));
                }
                if length as u64 > self.remaining() as u64 {
                    return Err(ServersDatError::Truncated);
                }
                if depth >= MAX_NBT_DEPTH {
                    return Err(ServersDatError::DepthExceeded {
                        limit: MAX_NBT_DEPTH,
                    });
                }
                for _ in 0..length {
                    self.skip_payload(element, depth + 1)?;
                }
                Ok(())
            }
            10 => {
                if depth >= MAX_NBT_DEPTH {
                    return Err(ServersDatError::DepthExceeded {
                        limit: MAX_NBT_DEPTH,
                    });
                }
                loop {
                    let child = self.byte()?;
                    if child == 0 {
                        return Ok(());
                    }
                    self.name()?;
                    self.skip_payload(child, depth + 1)?;
                }
            }
            11 | 12 => {
                let length = self.int()?;
                if length < 0 {
                    return Err(ServersDatError::InvalidNbt(
                        "an array has a negative length",
                    ));
                }
                let width = if tag == 11 { 4 } else { 8 };
                let bytes = (length as u64) * width;
                if bytes > self.remaining() as u64 {
                    return Err(ServersDatError::Truncated);
                }
                self.take(bytes as usize)?;
                Ok(())
            }
            other => Err(ServersDatError::UnsupportedTag(other)),
        }
    }
}

fn parse_servers(bytes: &[u8]) -> Result<Vec<ImportedServer>, ServersDatError> {
    let mut nbt = Nbt::new(bytes);
    let root = nbt.byte()?;
    if root != TAG_COMPOUND {
        return Err(ServersDatError::UnexpectedTag {
            context: "the root document",
            expected: TAG_COMPOUND,
            found: root,
        });
    }
    nbt.skip_text()?;
    let mut servers = None;
    loop {
        let tag = nbt.byte()?;
        if tag == 0 {
            break;
        }
        let name = nbt.name()?;
        if name == "servers" {
            if tag != TAG_LIST {
                return Err(ServersDatError::UnexpectedTag {
                    context: "the servers field",
                    expected: TAG_LIST,
                    found: tag,
                });
            }
            if servers.is_some() {
                return Err(ServersDatError::InvalidNbt(
                    "the servers list appears more than once",
                ));
            }
            servers = Some(parse_server_list(&mut nbt)?);
        } else {
            nbt.skip_payload(tag, 1)?;
        }
    }
    if nbt.remaining() != 0 {
        return Err(ServersDatError::TrailingBytes);
    }
    servers.ok_or(ServersDatError::InvalidNbt(
        "the saved server list is missing",
    ))
}

fn parse_server_list(nbt: &mut Nbt<'_>) -> Result<Vec<ImportedServer>, ServersDatError> {
    let element = nbt.byte()?;
    let length = nbt.int()?;
    if length < 0 {
        return Err(ServersDatError::InvalidNbt(
            "the servers list has a negative length",
        ));
    }
    let length = length as usize;
    if length > MAX_SERVERS {
        return Err(ServersDatError::TooManyServers {
            count: length,
            limit: MAX_SERVERS,
        });
    }
    if length == 0 {
        return Ok(Vec::new());
    }
    if element != TAG_COMPOUND {
        return Err(ServersDatError::UnexpectedTag {
            context: "the servers list element",
            expected: TAG_COMPOUND,
            found: element,
        });
    }
    if length as u64 > nbt.remaining() as u64 {
        return Err(ServersDatError::Truncated);
    }
    let mut servers = Vec::with_capacity(length);
    for position in 0..length {
        servers.push(parse_server(nbt, position + 1)?);
    }
    Ok(servers)
}

fn parse_server(nbt: &mut Nbt<'_>, index: usize) -> Result<ImportedServer, ServersDatError> {
    let mut name = None;
    let mut ip = None;
    loop {
        let tag = nbt.byte()?;
        if tag == 0 {
            break;
        }
        let field = nbt.name()?;
        match field {
            "name" => {
                if tag != TAG_STRING {
                    return Err(ServersDatError::UnexpectedTag {
                        context: "a server name",
                        expected: TAG_STRING,
                        found: tag,
                    });
                }
                name = Some(nbt.bounded_text(MAX_SERVER_NAME_BYTES, "name", index)?);
            }
            "ip" => {
                if tag != TAG_STRING {
                    return Err(ServersDatError::UnexpectedTag {
                        context: "a server address",
                        expected: TAG_STRING,
                        found: tag,
                    });
                }
                ip = Some(nbt.bounded_text(MAX_SERVER_ADDRESS_BYTES, "address", index)?);
            }
            "icon" => {
                if tag != TAG_STRING {
                    return Err(ServersDatError::UnexpectedTag {
                        context: "a server icon",
                        expected: TAG_STRING,
                        found: tag,
                    });
                }
                // Icons are never decoded for the import; only their length is bounded.
                nbt.skip_text()?;
            }
            "acceptTextures" => {
                if tag != TAG_BYTE {
                    return Err(ServersDatError::UnexpectedTag {
                        context: "acceptTextures",
                        expected: TAG_BYTE,
                        found: tag,
                    });
                }
                nbt.byte()?;
            }
            _ => nbt.skip_payload(tag, 2)?,
        }
    }
    Ok(ImportedServer {
        name: name.ok_or(ServersDatError::InvalidNbt("a server has no name"))?,
        ip: ip.ok_or(ServersDatError::InvalidNbt("a server has no address"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targets::{TargetAction, TargetKey};
    use crate::{change, set_server_address, ProfileAction, VanillaVersion};
    use std::io::Write;
    use std::path::{Path, PathBuf};

    fn create(root: &Path, name: &str) -> Uuid {
        change(
            root,
            ProfileAction::Create {
                name: name.to_owned(),
                version: VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == name)
        .unwrap()
        .id
    }

    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
        instance: Uuid,
    }

    fn fixture() -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir_all(&root).unwrap();
        let instance = create(&root, "Import target");
        Fixture {
            _temp: temp,
            root,
            instance,
        }
    }

    fn preferences(root: &Path, instance: Uuid) -> PathBuf {
        root.join("personal")
            .join(format!("targets-{instance}.json"))
    }

    fn write_source(dir: &Path, bytes: &[u8]) -> PathBuf {
        let path = dir.join("servers.dat");
        fs::write(&path, bytes).unwrap();
        path
    }

    fn add(name: &str, address: &str) -> TargetAction {
        TargetAction::SaveDestination {
            id: None,
            name: name.to_owned(),
            address: ServerAddress::parse(address).unwrap(),
        }
    }

    // --- synthetic fixtures: no committed binaries ---

    #[derive(Default)]
    struct NbtWriter {
        bytes: Vec<u8>,
    }

    impl NbtWriter {
        fn byte(&mut self, value: u8) {
            self.bytes.push(value);
        }
        fn short(&mut self, value: usize) {
            self.bytes.extend_from_slice(&(value as u16).to_be_bytes());
        }
        fn int(&mut self, value: i32) {
            self.bytes.extend_from_slice(&value.to_be_bytes());
        }
        fn text(&mut self, value: &str) {
            self.short(value.len());
            self.bytes.extend_from_slice(value.as_bytes());
        }
        fn raw_text(&mut self, value: &[u8]) {
            self.short(value.len());
            self.bytes.extend_from_slice(value);
        }
        fn named(&mut self, tag: u8, name: &str) {
            self.byte(tag);
            self.text(name);
        }
        fn end(&mut self) {
            self.byte(0);
        }
    }

    fn servers_nbt_with(element: u8, entries: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = NbtWriter::default();
        writer.byte(TAG_COMPOUND);
        writer.text("");
        writer.named(3, "DataVersion"); // TAG_Int
        writer.int(3953);
        writer.named(TAG_LIST, "servers");
        writer.byte(element);
        writer.int(entries.len() as i32);
        if element == TAG_COMPOUND {
            for (name, ip) in entries {
                writer.named(TAG_STRING, "name");
                writer.text(name);
                writer.named(TAG_STRING, "ip");
                writer.text(ip);
                writer.named(TAG_STRING, "icon");
                writer.text("data:image/png;base64,AAAA");
                writer.named(TAG_BYTE, "acceptTextures");
                writer.byte(1);
                writer.end();
            }
        }
        writer.end();
        writer.bytes
    }

    fn servers_nbt(entries: &[(&str, &str)]) -> Vec<u8> {
        servers_nbt_with(TAG_COMPOUND, entries)
    }

    fn servers_nbt_with_raw_name(name: &[u8], ip: &str) -> Vec<u8> {
        let mut writer = NbtWriter::default();
        writer.byte(TAG_COMPOUND);
        writer.text("");
        writer.named(TAG_LIST, "servers");
        writer.byte(TAG_COMPOUND);
        writer.int(1);
        writer.named(TAG_STRING, "name");
        writer.raw_text(name);
        writer.named(TAG_STRING, "ip");
        writer.text(ip);
        writer.end();
        writer.end();
        writer.bytes
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = flate2::Crc::new();
        crc.update(bytes);
        crc.sum()
    }

    fn deflate_stored(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if payload.is_empty() {
            out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
            return out;
        }
        let chunks: Vec<&[u8]> = payload.chunks(65_535).collect();
        for (index, chunk) in chunks.iter().enumerate() {
            out.push(u8::from(index + 1 == chunks.len()));
            let length = chunk.len() as u16;
            out.extend_from_slice(&length.to_le_bytes());
            out.extend_from_slice(&(!length).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        out
    }

    /// A member whose payload is stored rather than compressed, so every
    /// byte of the container is under the test's control.
    fn gzip_wrap(deflate: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        out.extend_from_slice(deflate);
        out.extend_from_slice(&crc32(payload).to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out
    }

    fn fixture_dat(payload: &[u8]) -> Vec<u8> {
        gzip_wrap(&deflate_stored(payload), payload)
    }

    /// What a compressor really writes: deflate blocks with Huffman codes.
    fn compressed_dat(payload: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(payload).unwrap();
        encoder.finish().unwrap()
    }

    /// A valid list holding one server, for reuse across container tests.
    fn one_server_nbt() -> Vec<u8> {
        servers_nbt(&[("Alpha", "alpha.example.net")])
    }
    // --- import behaviour --------------------------------------------------

    #[test]
    fn imports_two_servers_and_round_trips() {
        let fixture = fixture();
        let payload = servers_nbt(&[("Alpha", "alpha.example.net"), ("Beta", "192.0.2.7:25566")]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));

        let summary = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap();
        assert_eq!(
            summary,
            ServerImport {
                imported: 2,
                skipped: 0,
                listed: 2
            }
        );
        assert_eq!(summary.message(), "Imported 2 saved servers.");

        let snapshot = instance_targets(&fixture.root, fixture.instance).unwrap();
        assert_eq!(snapshot.destinations.len(), 2);
        assert_eq!(snapshot.destinations[0].name, "Alpha");
        assert_eq!(
            snapshot.destinations[0].address,
            ServerAddress::parse("alpha.example.net").unwrap()
        );
        assert_eq!(snapshot.destinations[1].name, "Beta");
        assert_ne!(snapshot.destinations[0].id, snapshot.destinations[1].id);
        assert!(snapshot
            .destinations
            .iter()
            .all(|row| row.id.get_version() == Some(uuid::Version::Random)));
        assert!(snapshot.revision.is_some());
    }

    #[test]
    fn duplicate_address_is_skipped_not_an_error() {
        let fixture = fixture();
        change_instance_targets(
            &fixture.root,
            fixture.instance,
            None,
            add("Already here", "ALPHA.example.net"),
        )
        .unwrap();
        let payload = servers_nbt(&[
            ("Alpha again", "alpha.example.net"),
            ("Beta", "beta.example.net"),
        ]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));

        let summary = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap();
        assert_eq!(
            summary,
            ServerImport {
                imported: 1,
                skipped: 1,
                listed: 2
            }
        );
        let snapshot = instance_targets(&fixture.root, fixture.instance).unwrap();
        assert_eq!(snapshot.destinations.len(), 2);
        assert_eq!(snapshot.destinations[0].name, "Already here");
        assert_eq!(snapshot.destinations[1].name, "Beta");
    }

    #[test]
    fn merged_list_over_limit_refuses_entire_import() {
        let fixture = fixture();
        let mut revision = None;
        for index in 0..63 {
            revision = change_instance_targets(
                &fixture.root,
                fixture.instance,
                revision,
                add(
                    &format!("Saved {index:02}"),
                    &format!("saved{index}.example.net"),
                ),
            )
            .unwrap()
            .revision;
        }
        let before = fs::read(preferences(&fixture.root, fixture.instance)).unwrap();
        let payload = servers_nbt(&[
            ("Incoming one", "incoming-one.example.net"),
            ("Incoming two", "incoming-two.example.net"),
        ]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));

        let error = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap_err();
        assert!(error.contains("63 saved servers"), "{error}");
        assert!(error.contains("adds 2"), "{error}");
        assert!(error.contains("limit is 64"), "{error}");
        assert!(error.contains("Nothing was imported"), "{error}");
        let after = fs::read(preferences(&fixture.root, fixture.instance)).unwrap();
        assert_eq!(before, after, "a refused import must not publish anything");
        let snapshot = instance_targets(&fixture.root, fixture.instance).unwrap();
        assert_eq!(snapshot.destinations.len(), 63);
    }

    #[test]
    fn exact_bound_is_allowed_and_the_next_server_refuses() {
        let fixture = fixture();
        let mut revision = None;
        for index in 0..62 {
            revision = change_instance_targets(
                &fixture.root,
                fixture.instance,
                revision,
                add(
                    &format!("Saved {index:02}"),
                    &format!("saved{index}.example.net"),
                ),
            )
            .unwrap()
            .revision;
        }
        let payload = servers_nbt(&[("One", "one.example.net"), ("Two", "two.example.net")]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));
        let summary = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap();
        assert_eq!(summary.imported, 2);
        let snapshot = instance_targets(&fixture.root, fixture.instance).unwrap();
        assert_eq!(snapshot.destinations.len(), 64);

        let more = servers_nbt(&[("Three", "three.example.net")]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&more));
        let error = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap_err();
        assert!(error.contains("64 saved servers"), "{error}");
        assert!(error.contains("adds 1"), "{error}");
    }

    #[test]
    fn gzip_bomb_is_rejected_without_allocating_it() {
        let fixture = fixture();
        // Highly compressible, as a real bomb is, so the source stays small.
        let bytes = compressed_dat(&vec![b'A'; MAX_DECOMPRESSED_BYTES + 1]);
        assert!(
            bytes.len() < 1024 * 1024,
            "the bomb fixture should be far smaller than its output"
        );
        let source = write_source(fixture._temp.path(), &bytes);
        let error = read_saved_servers(&source).unwrap_err();
        assert_eq!(
            error,
            ServersDatError::DecompressedTooLarge {
                limit: MAX_DECOMPRESSED_BYTES
            }
        );
        assert!(!preferences(&fixture.root, fixture.instance).exists());
    }

    #[test]
    fn output_exactly_at_the_byte_limit_is_not_oversized() {
        // Padding inside the decompressed document reaches the NBT reader,
        // which proves the whole payload survived the output budget.
        let mut payload = servers_nbt(&[("Alpha", "alpha.example.net")]);
        payload.resize(MAX_DECOMPRESSED_BYTES, 0);
        let directory = tempfile::tempdir().unwrap();
        let source = write_source(directory.path(), &compressed_dat(&payload));
        let error = read_saved_servers(&source).unwrap_err();
        assert_eq!(error, ServersDatError::TrailingBytes);
    }

    // --- gzip container -----------------------------------------------------

    fn refuse(bytes: &[u8]) -> ServersDatError {
        let directory = tempfile::tempdir().unwrap();
        let source = write_source(directory.path(), bytes);
        read_saved_servers(&source).expect_err("a malformed file should be refused")
    }

    #[test]
    fn a_single_member_with_compressed_blocks_is_imported() {
        let fixture = fixture();
        let payload = servers_nbt(&[("Alpha", "alpha.example.net"), ("Beta", "beta.example.net")]);
        let source = write_source(fixture._temp.path(), &compressed_dat(&payload));

        let summary = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap();
        assert_eq!(summary.imported, 2);
        let snapshot = instance_targets(&fixture.root, fixture.instance).unwrap();
        assert_eq!(snapshot.destinations[1].name, "Beta");
    }

    #[test]
    fn optional_header_fields_are_skipped_like_before() {
        let mut bytes = vec![
            0x1f,
            0x8b,
            8,
            0x04 | 0x08 | 0x10 | 0x02,
            0,
            0,
            0,
            0,
            0,
            0xff,
        ];
        bytes.extend_from_slice(&3u16.to_le_bytes());
        bytes.extend_from_slice(b"abc");
        bytes.extend_from_slice(b"servers.dat\0");
        // Longer than flate2 allows; the length has never been Carbon's concern.
        bytes.extend_from_slice(&vec![b'x'; 70_000]);
        bytes.push(0);
        bytes.extend_from_slice(&[0xde, 0xad]); // header checksum, wrong on purpose
        let payload = one_server_nbt();
        bytes.extend_from_slice(&deflate_stored(&payload));
        bytes.extend_from_slice(&crc32(&payload).to_le_bytes());
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());

        assert_eq!(decompress(bytes.clone()).unwrap(), payload);
    }

    #[test]
    fn anything_after_the_single_member_is_refused() {
        let good = compressed_dat(&one_server_nbt());
        let mut second_member = good.clone();
        second_member.extend_from_slice(&good);
        let mut garbage = good.clone();
        garbage.extend_from_slice(b"not a server list");
        let mut padding = good.clone();
        padding.extend_from_slice(&[0; 512]);
        for bytes in [second_member, garbage, padding] {
            assert_eq!(refuse(&bytes), ServersDatError::TrailingBytes);
        }
    }

    #[test]
    fn every_truncation_is_refused_as_truncated() {
        for bytes in [
            fixture_dat(&one_server_nbt()),
            compressed_dat(&one_server_nbt()),
        ] {
            for cut in 0..bytes.len() {
                assert_eq!(
                    refuse(&bytes[..cut]),
                    ServersDatError::Truncated,
                    "cut to {cut} of {} bytes",
                    bytes.len()
                );
            }
        }
    }

    #[test]
    fn corrupt_members_are_refused_with_their_reason() {
        let good = fixture_dat(&one_server_nbt());
        let mut cases: Vec<(&str, Vec<u8>, ServersDatError)> = Vec::new();

        let mut bad_crc = good.clone();
        let crc = good.len() - 8;
        bad_crc[crc] ^= 0xff;
        cases.push(("checksum", bad_crc, ServersDatError::BadChecksum));

        let mut bad_size = good.clone();
        bad_size[good.len() - 1] ^= 0x01;
        cases.push((
            "size in the trailer",
            bad_size,
            ServersDatError::BadChecksum,
        ));

        let mut bad_stored_length = good.clone();
        bad_stored_length[13] ^= 0xff; // the complement of the stored length
        cases.push((
            "stored block length",
            bad_stored_length,
            ServersDatError::InvalidDeflate("the deflate stream cannot be decoded"),
        ));

        let mut reserved_block = good.clone();
        reserved_block[10] = 0x07; // final block of the reserved type
        cases.push((
            "reserved block type",
            reserved_block,
            ServersDatError::InvalidDeflate("the deflate stream cannot be decoded"),
        ));

        let mut bad_method = good.clone();
        bad_method[2] = 9;
        cases.push((
            "compression method",
            bad_method,
            ServersDatError::UnsupportedGzip("the compression method is not deflate"),
        ));

        let mut reserved_flag = good.clone();
        reserved_flag[3] = 0x20;
        cases.push((
            "reserved header flag",
            reserved_flag,
            ServersDatError::UnsupportedGzip("reserved header flags are set"),
        ));

        cases.push((
            "a zip file",
            b"PK\x03\x04not-a-server-list".to_vec(),
            ServersDatError::NotGzip,
        ));
        cases.push((
            "an uncompressed list",
            one_server_nbt(),
            ServersDatError::NotGzip,
        ));

        for (label, bytes, expected) in cases {
            assert_eq!(refuse(&bytes), expected, "{label}");
        }
    }

    #[test]
    fn malformed_documents_are_refused() {
        let fixture = fixture();
        let directory = fixture._temp.path();

        type Case<'a> = (&'a str, Vec<u8>, fn(&ServersDatError) -> bool);
        let cases: Vec<Case> = vec![
            (
                "wrong list element type",
                fixture_dat(&servers_nbt_with(
                    TAG_STRING,
                    &[("Alpha", "alpha.example.net")],
                )),
                |error| {
                    matches!(
                        error,
                        ServersDatError::UnexpectedTag {
                            context: "the servers list element",
                            ..
                        }
                    )
                },
            ),
            (
                "bad UTF-8",
                fixture_dat(&servers_nbt_with_raw_name(
                    &[0xff, 0xfe],
                    "alpha.example.net",
                )),
                |error| matches!(error, ServersDatError::InvalidNbt(_)),
            ),
            (
                "unknown tag id",
                fixture_dat(&{
                    let mut writer = NbtWriter::default();
                    writer.byte(TAG_COMPOUND);
                    writer.text("");
                    writer.named(13, "mystery");
                    writer.int(0);
                    writer.end();
                    writer.bytes
                }),
                |error| matches!(error, ServersDatError::UnsupportedTag(13)),
            ),
        ];
        for (label, bytes, expected) in cases {
            let source = write_source(directory, &bytes);
            let error =
                read_saved_servers(&source).expect_err(&format!("{label} should be refused"));
            assert!(expected(&error), "{label} produced {error:?}");
            assert!(
                !preferences(&fixture.root, fixture.instance).exists(),
                "{label} must not write preferences"
            );
        }
    }

    #[test]
    fn name_over_limit_and_missing_servers_are_refused() {
        let directory = fixture()._temp;
        let long_name = "n".repeat(MAX_SERVER_NAME_BYTES + 1);
        let source = write_source(
            directory.path(),
            &fixture_dat(&servers_nbt(&[(long_name.as_str(), "alpha.example.net")])),
        );
        let error = read_saved_servers(&source).unwrap_err();
        assert!(matches!(
            &error,
            ServersDatError::NameTooLong {
                index: 1,
                bytes: 65,
                limit: 64
            }
        ));
        assert!(error.to_string().contains("Server 1"));

        let empty = {
            let mut writer = NbtWriter::default();
            writer.byte(TAG_COMPOUND);
            writer.text("");
            writer.end();
            writer.bytes
        };
        let source = write_source(directory.path(), &fixture_dat(&empty));
        let error = read_saved_servers(&source).unwrap_err();
        assert!(matches!(error, ServersDatError::InvalidNbt(_)));
    }

    #[test]
    fn source_over_the_byte_limit_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("huge.dat");
        fs::write(&path, vec![0u8; MAX_SOURCE_BYTES as usize + 1]).unwrap();
        let error = read_saved_servers(&path).unwrap_err();
        assert!(matches!(error, ServersDatError::SourceTooLarge { .. }));
    }

    #[test]
    fn bound_instance_refuses_without_writing() {
        let fixture = fixture();
        let address = ServerAddress::parse("bound.example.net").unwrap();
        set_server_address(&fixture.root, fixture.instance, None, Some(address.clone())).unwrap();
        let payload = servers_nbt(&[("Alpha", "alpha.example.net")]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));

        let error = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap_err();
        assert!(
            error.contains("This dedicated instance uses its saved server address."),
            "{error}"
        );
        assert!(!preferences(&fixture.root, fixture.instance).exists());
    }

    #[test]
    fn existing_rows_labels_and_selection_survive() {
        let fixture = fixture();
        let saves = fixture
            .root
            .join("instances-v1")
            .join(fixture.instance.to_string())
            .join("game/saves");
        fs::create_dir_all(saves.join("Home")).unwrap();
        fs::write(saves.join("Home/level.dat"), b"synthetic level").unwrap();

        let saved = change_instance_targets(
            &fixture.root,
            fixture.instance,
            None,
            add("Kept server", "kept.example.net"),
        )
        .unwrap();
        let kept = saved.destinations[0].clone();
        change_instance_targets(
            &fixture.root,
            fixture.instance,
            saved.revision,
            TargetAction::LabelWorld {
                directory: "Home".to_owned(),
                label: Some("Home label".to_owned()),
            },
        )
        .unwrap();
        let snapshot = instance_targets(&fixture.root, fixture.instance).unwrap();
        change_instance_targets(
            &fixture.root,
            fixture.instance,
            snapshot.revision,
            TargetAction::Select(Some(TargetKey::Server(kept.id))),
        )
        .unwrap();

        let payload = servers_nbt(&[("Imported", "imported.example.net")]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));
        assert_eq!(
            import_saved_servers(&fixture.root, fixture.instance, &source)
                .unwrap()
                .imported,
            1
        );

        let after = instance_targets(&fixture.root, fixture.instance).unwrap();
        assert_eq!(after.destinations[0], kept);
        assert_eq!(after.destinations.len(), 2);
        assert_eq!(after.selected, Some(TargetKey::Server(kept.id)));
        assert_eq!(after.worlds.len(), 1);
        assert_eq!(after.worlds[0].name, "Home label");
    }

    #[test]
    fn empty_name_falls_back_to_the_address() {
        let fixture = fixture();
        let payload = servers_nbt(&[("", "gamma.example.net")]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));
        let summary = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap();
        assert_eq!(summary.imported, 1);
        let snapshot = instance_targets(&fixture.root, fixture.instance).unwrap();
        assert_eq!(snapshot.destinations[0].name, "gamma.example.net");
    }

    #[test]
    fn unusable_address_refuses_the_whole_file() {
        let fixture = fixture();
        let payload = servers_nbt(&[("Good", "good.example.net"), ("Bad", "not a host!")]);
        let source = write_source(fixture._temp.path(), &fixture_dat(&payload));
        let error = import_saved_servers(&fixture.root, fixture.instance, &source).unwrap_err();
        assert!(error.contains("Server 2"), "{error}");
        assert!(error.contains("Nothing was imported"), "{error}");
        assert!(!preferences(&fixture.root, fixture.instance).exists());
    }
}
