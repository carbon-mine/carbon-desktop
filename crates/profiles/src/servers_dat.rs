/* SPDX-License-Identifier: MPL-2.0 */
//! Opt-in import of saved multiplayer servers from a vanilla `servers.dat`.
//!
//! The selected file is untrusted local input. This module reads only the
//! bounded shape Carbon needs: a gzip-compressed, big-endian NBT document whose
//! root compound holds a `servers` list of compounds with `name`, `ip` and an
//! optional `icon`/`acceptTextures`. Every other tag is skipped without being
//! interpreted, and every length is checked against a fixed budget before any
//! allocation. A file that cannot be read completely is refused as a whole.
//!
//! Import policy: addresses already saved for the instance are skipped and
//! counted, and an import that would grow the destination list past the
//! documented 64-entry bound is refused entirely rather than applied in part.
//! A half-imported server list is worse to explain than a refused one.

use crate::targets::{change_instance_targets, instance_targets, TargetAction};
use crate::{validate_target_label, SavedDestination, ServerAddress};
use std::{
    collections::HashSet,
    fmt,
    fs::{self, File},
    io::Read,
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
    InvalidHuffman(&'static str),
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
            Self::InvalidHuffman(reason) => {
                write!(f, "The selected file uses an invalid compression code table: {reason}.")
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
    let payload = decompress(&bytes)?;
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

fn decompress(bytes: &[u8]) -> Result<Vec<u8>, ServersDatError> {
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
        reader.take(2)?; // header CRC; the payload CRC below is the real check
    }
    let deflate = reader.rest();
    let (payload, consumed) = inflate(deflate)?;
    if consumed > deflate.len() {
        return Err(ServersDatError::Truncated);
    }
    let trailer = &deflate[consumed..];
    if trailer.len() < 8 {
        return Err(ServersDatError::Truncated);
    }
    if trailer.len() > 8 {
        return Err(ServersDatError::TrailingBytes);
    }
    let expected_crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    if crc32(&payload) != expected_crc {
        return Err(ServersDatError::BadChecksum);
    }
    let expected_size = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if payload.len() as u32 != expected_size {
        return Err(ServersDatError::BadChecksum);
    }
    Ok(payload)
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

    fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at..]
    }
}

// --- bounded DEFLATE ------------------------------------------------------

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

struct Bits<'a> {
    data: &'a [u8],
    bit: usize,
}

impl<'a> Bits<'a> {
    fn bit(&mut self) -> Result<u32, ServersDatError> {
        let byte = *self
            .data
            .get(self.bit >> 3)
            .ok_or(ServersDatError::Truncated)?;
        let value = (byte >> (self.bit & 7)) & 1;
        self.bit += 1;
        Ok(u32::from(value))
    }

    /// Little-endian multi-bit value, as DEFLATE stores non-Huffman fields.
    fn bits(&mut self, count: u8) -> Result<u32, ServersDatError> {
        let mut value = 0u32;
        for index in 0..count {
            value |= self.bit()? << index;
        }
        Ok(value)
    }

    fn align(&mut self) {
        self.bit = (self.bit + 7) & !7;
    }

    fn aligned_bytes(&mut self, count: usize) -> Result<&'a [u8], ServersDatError> {
        let start = self.bit >> 3;
        let end = start.checked_add(count).ok_or(ServersDatError::Truncated)?;
        let slice = self
            .data
            .get(start..end)
            .ok_or(ServersDatError::Truncated)?;
        self.bit = end * 8;
        Ok(slice)
    }
}

struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, ServersDatError> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            if length > 15 {
                return Err(ServersDatError::InvalidHuffman(
                    "a code is longer than 15 bits",
                ));
            }
            if length > 0 {
                counts[usize::from(length)] += 1;
            }
        }
        let total: usize = lengths.iter().filter(|length| **length > 0).count();
        if total == 0 {
            return Err(ServersDatError::InvalidHuffman("the code table is empty"));
        }
        let mut left: i32 = 1;
        for count in counts.iter().skip(1) {
            left = (left << 1) - i32::from(*count);
            if left < 0 {
                return Err(ServersDatError::InvalidHuffman(
                    "the code table is over-subscribed",
                ));
            }
        }
        if left > 0 && total != 1 {
            return Err(ServersDatError::InvalidHuffman(
                "the code table is incomplete",
            ));
        }
        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0u16; total];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length > 0 {
                let slot = usize::from(offsets[usize::from(length)]);
                if slot >= symbols.len() {
                    return Err(ServersDatError::InvalidHuffman(
                        "the code table is inconsistent",
                    ));
                }
                symbols[slot] = symbol as u16;
                offsets[usize::from(length)] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, ServersDatError> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: usize = 0;
        for length in 1..=15 {
            code |= bits.bit()? as i32;
            let count = i32::from(self.counts[length]);
            if code - first < count {
                let slot = index + (code - first) as usize;
                return self
                    .symbols
                    .get(slot)
                    .copied()
                    .ok_or(ServersDatError::InvalidHuffman(
                        "the code table is inconsistent",
                    ));
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(ServersDatError::InvalidHuffman(
            "a code is longer than 15 bits",
        ))
    }
}

fn inflate(data: &[u8]) -> Result<(Vec<u8>, usize), ServersDatError> {
    let mut bits = Bits { data, bit: 0 };
    let mut out = Vec::new();
    loop {
        let final_block = bits.bit()? == 1;
        match bits.bits(2)? {
            0 => stored_block(&mut bits, &mut out)?,
            1 => {
                let (literals, distances) = fixed_tables()?;
                compressed_block(&mut bits, &mut out, &literals, distances.as_ref())?;
            }
            2 => {
                let (literals, distances) = dynamic_tables(&mut bits)?;
                compressed_block(&mut bits, &mut out, &literals, distances.as_ref())?;
            }
            _ => {
                return Err(ServersDatError::InvalidDeflate(
                    "the reserved block type is used",
                ));
            }
        }
        if final_block {
            break;
        }
    }
    let consumed = bits.bit.div_ceil(8);
    if consumed > data.len() {
        return Err(ServersDatError::Truncated);
    }
    Ok((out, consumed))
}

fn stored_block(bits: &mut Bits<'_>, out: &mut Vec<u8>) -> Result<(), ServersDatError> {
    bits.align();
    let length = bits.bits(16)? as usize;
    let complement = bits.bits(16)? as usize;
    if length != (!complement & 0xffff) {
        return Err(ServersDatError::InvalidDeflate(
            "a stored block has inconsistent lengths",
        ));
    }
    let chunk = bits.aligned_bytes(length)?;
    if out.len() + length > MAX_DECOMPRESSED_BYTES {
        return Err(ServersDatError::DecompressedTooLarge {
            limit: MAX_DECOMPRESSED_BYTES,
        });
    }
    out.extend_from_slice(chunk);
    Ok(())
}

fn fixed_tables() -> Result<(Huffman, Option<Huffman>), ServersDatError> {
    let mut literals = [0u8; 288];
    for (symbol, length) in literals.iter_mut().enumerate() {
        *length = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let distances = [5u8; 32];
    Ok((Huffman::new(&literals)?, Some(Huffman::new(&distances)?)))
}

fn dynamic_tables(bits: &mut Bits<'_>) -> Result<(Huffman, Option<Huffman>), ServersDatError> {
    let literal_count = bits.bits(5)? as usize + 257;
    let distance_count = bits.bits(5)? as usize + 1;
    let code_count = bits.bits(4)? as usize + 4;
    if literal_count > 286 {
        return Err(ServersDatError::InvalidDeflate(
            "a dynamic block declares too many literal codes",
        ));
    }
    if distance_count > 32 {
        return Err(ServersDatError::InvalidDeflate(
            "a dynamic block declares too many distance codes",
        ));
    }
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut code_lengths = [0u8; 19];
    for &symbol in ORDER.iter().take(code_count) {
        code_lengths[symbol] = bits.bits(3)? as u8;
    }
    let code_table = Huffman::new(&code_lengths)?;

    let mut lengths = vec![0u8; literal_count + distance_count];
    let mut at = 0usize;
    while at < lengths.len() {
        let symbol = code_table.decode(bits)?;
        match symbol {
            0..=15 => {
                lengths[at] = symbol as u8;
                at += 1;
            }
            16 => {
                let Some(&previous) = at.checked_sub(1).and_then(|index| lengths.get(index)) else {
                    return Err(ServersDatError::InvalidHuffman(
                        "a repeat has no previous code length",
                    ));
                };
                let repeat = 3 + bits.bits(2)? as usize;
                if at + repeat > lengths.len() {
                    return Err(ServersDatError::InvalidDeflate(
                        "a code length repeat runs past the table",
                    ));
                }
                for slot in &mut lengths[at..at + repeat] {
                    *slot = previous;
                }
                at += repeat;
            }
            17 => {
                let repeat = 3 + bits.bits(3)? as usize;
                if at + repeat > lengths.len() {
                    return Err(ServersDatError::InvalidDeflate(
                        "a zero repeat runs past the table",
                    ));
                }
                at += repeat;
            }
            18 => {
                let repeat = 11 + bits.bits(7)? as usize;
                if at + repeat > lengths.len() {
                    return Err(ServersDatError::InvalidDeflate(
                        "a long zero repeat runs past the table",
                    ));
                }
                at += repeat;
            }
            _ => {
                return Err(ServersDatError::InvalidHuffman(
                    "a repeat symbol is above 18",
                ));
            }
        }
    }

    let literals = Huffman::new(&lengths[..literal_count])?;
    let distance_lengths = &lengths[literal_count..];
    let distances = if distance_lengths.iter().all(|length| *length == 0) {
        None
    } else {
        Some(Huffman::new(distance_lengths)?)
    };
    Ok((literals, distances))
}

fn compressed_block(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    literals: &Huffman,
    distances: Option<&Huffman>,
) -> Result<(), ServersDatError> {
    loop {
        let symbol = literals.decode(bits)?;
        match symbol {
            0..=255 => {
                if out.len() >= MAX_DECOMPRESSED_BYTES {
                    return Err(ServersDatError::DecompressedTooLarge {
                        limit: MAX_DECOMPRESSED_BYTES,
                    });
                }
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let index = usize::from(symbol - 257);
                let length =
                    usize::from(LENGTH_BASE[index]) + bits.bits(LENGTH_EXTRA[index])? as usize;
                let Some(distances) = distances else {
                    return Err(ServersDatError::InvalidDeflate(
                        "a match uses a missing distance code",
                    ));
                };
                let distance_symbol = distances.decode(bits)? as usize;
                if distance_symbol >= DISTANCE_BASE.len() {
                    return Err(ServersDatError::InvalidDeflate(
                        "a match uses an invalid distance code",
                    ));
                }
                let distance = usize::from(DISTANCE_BASE[distance_symbol])
                    + bits.bits(DISTANCE_EXTRA[distance_symbol])? as usize;
                if distance > out.len() {
                    return Err(ServersDatError::InvalidDeflate(
                        "a match points before the start of the output",
                    ));
                }
                if out.len() + length > MAX_DECOMPRESSED_BYTES {
                    return Err(ServersDatError::DecompressedTooLarge {
                        limit: MAX_DECOMPRESSED_BYTES,
                    });
                }
                let start = out.len() - distance;
                for offset in 0..length {
                    let byte = out[start + offset];
                    out.push(byte);
                }
            }
            _ => {
                return Err(ServersDatError::InvalidDeflate(
                    "a literal code is above 285",
                ));
            }
        }
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc = CRC_TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

const CRC_TABLE: [u32; 256] = build_crc_table();

const fn build_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 {
                0xedb8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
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

    // --- synthetic fixtures: no committed binaries, no new dependencies ---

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

    #[derive(Default)]
    struct BitWriter {
        bytes: Vec<u8>,
        bit: usize,
    }

    impl BitWriter {
        fn bit(&mut self, set: bool) {
            if self.bit.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if set {
                let last = self.bytes.len() - 1;
                self.bytes[last] |= 1 << (self.bit % 8);
            }
            self.bit += 1;
        }
        /// Data fields are little-endian bit sequences.
        fn bits(&mut self, value: u32, count: u8) {
            for index in 0..count {
                self.bit((value >> index) & 1 == 1);
            }
        }
        /// Huffman codes are stored most-significant bit first.
        fn code(&mut self, value: u32, count: u8) {
            for index in (0..count).rev() {
                self.bit((value >> index) & 1 == 1);
            }
        }
    }

    fn crc32_repeat(byte: u8, count: usize) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for _ in 0..count {
            crc = CRC_TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
        }
        !crc
    }

    /// A real compressed bomb: one literal then repeated 258-byte back
    /// references, so the source stays small while the output exceeds the cap.
    fn gzip_bomb(minimum: usize) -> Vec<u8> {
        let mut writer = BitWriter::default();
        writer.bits(1, 1); // final block
        writer.bits(1, 2); // fixed Huffman
        writer.code(0x30 + u32::from(b'A'), 8);
        let mut produced = 1usize;
        while produced <= minimum {
            writer.code(0xc5, 8); // length 258 (no extra bits)
            writer.code(0, 5); // distance 1 (no extra bits)
            produced += 258;
        }
        writer.code(0, 7); // end of block
        let deflate = writer.bytes;
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        out.extend_from_slice(&deflate);
        out.extend_from_slice(&crc32_repeat(b'A', produced).to_le_bytes());
        out.extend_from_slice(&(produced as u32).to_le_bytes());
        out
    }

    /// A dynamic-Huffman block with exactly two one-bit literal codes: `a` and
    /// end-of-block, plus an empty distance table.
    fn dynamic_dat() -> Vec<u8> {
        let mut writer = BitWriter::default();
        writer.bits(1, 1); // final block
        writer.bits(2, 2); // dynamic Huffman
        writer.bits(0, 5); // HLIT = 257 - 257
        writer.bits(0, 5); // HDIST = 1 - 1
        writer.bits(18 - 4, 4);
        const ORDER: [usize; 19] = [
            16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
        ];
        for &symbol in ORDER.iter().take(18) {
            let length = match symbol {
                18 => 1,
                0 => 2,
                1 => 2,
                _ => 0,
            };
            writer.bits(length, 3);
        }
        // Code-length codes: symbol 18 -> 0, symbol 0 -> 10, symbol 1 -> 11.
        writer.code(0, 1);
        writer.bits(97 - 11, 7); // 97 zeros
        writer.code(0b11, 2); // length 1 at index 97 ('a')
        writer.code(0, 1);
        writer.bits(127, 7); // 138 zeros
        writer.code(0, 1);
        writer.bits(9, 7); // 20 more zeros, 158 in total
        writer.code(0b11, 2); // length 1 at index 256 (end of block)
        writer.code(0b10, 2); // the single distance code has length 0
        writer.code(0, 1); // 'a'
        writer.code(1, 1); // end of block
        gzip_wrap(&writer.bytes, b"a")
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
        let bytes = gzip_bomb(MAX_DECOMPRESSED_BYTES + 1);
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
    fn malformed_files_are_refused() {
        let fixture = fixture();
        let good = fixture_dat(&servers_nbt(&[("Alpha", "alpha.example.net")]));
        let directory = fixture._temp.path();

        let mut truncated_gzip = good.clone();
        truncated_gzip.truncate(good.len() - 3);
        let mut truncated_stream = good.clone();
        truncated_stream.truncate(good.len() / 2);
        let mut trailing = good.clone();
        trailing.push(0);
        let mut bad_crc = good.clone();
        let crc_position = good.len() - 8;
        bad_crc[crc_position] ^= 0xff;

        type Case<'a> = (&'a str, Vec<u8>, fn(&ServersDatError) -> bool);
        let cases: Vec<Case> = vec![
            ("truncated trailer", truncated_gzip, |error| {
                matches!(error, ServersDatError::Truncated)
            }),
            ("truncated stream", truncated_stream, |error| {
                matches!(
                    error,
                    ServersDatError::Truncated | ServersDatError::BadChecksum
                )
            }),
            ("trailing gzip bytes", trailing, |error| {
                matches!(error, ServersDatError::TrailingBytes)
            }),
            ("checksum", bad_crc, |error| {
                matches!(error, ServersDatError::BadChecksum)
            }),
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
    fn dynamic_huffman_block_is_read() {
        // The block inflates to the literal `a`, so seeing that byte as the
        // root tag proves the dynamic Huffman tables were decoded correctly.
        let directory = tempfile::tempdir().unwrap();
        let source = write_source(directory.path(), &dynamic_dat());
        let error = read_saved_servers(&source).unwrap_err();
        assert!(matches!(
            &error,
            ServersDatError::UnexpectedTag {
                expected: TAG_COMPOUND,
                found: b'a',
                ..
            }
        ));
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
