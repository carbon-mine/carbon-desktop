// SPDX-License-Identifier: MPL-2.0
use super::{storage, Profile};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    net::{Ipv4Addr, Ipv6Addr},
    path::Path,
};
use uuid::Uuid;

const INVALID: &str =
    "Enter a DNS name, IPv4 address, or bracketed IPv6 address. A port must be from 1 to 65535.";

/// A normalized Minecraft Java destination. Parsing performs no DNS lookup.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerAddress(String);

impl ServerAddress {
    pub fn parse_optional(input: &str) -> Result<Option<Self>, String> {
        if input.trim_matches(' ').is_empty() {
            Ok(None)
        } else {
            Self::parse(input).map(Some)
        }
    }

    pub fn parse(input: &str) -> Result<Self, String> {
        let address = input.trim_matches(' ');
        if address.is_empty() || address.len() > 260 || !address.is_ascii() {
            return Err(INVALID.into());
        }
        let (host, port) = match address.strip_prefix('[') {
            Some(bracketed) => {
                let (host, tail) = bracketed.split_once(']').ok_or(INVALID)?;
                let ipv6 = host.parse::<Ipv6Addr>().map_err(|_| INVALID)?;
                let port = if tail.is_empty() {
                    None
                } else {
                    Some(tail.strip_prefix(':').ok_or(INVALID)?)
                };
                (format!("[{ipv6}]"), port)
            }
            None => {
                let (host, port) = address
                    .split_once(':')
                    .map_or((address, None), |(host, port)| (host, Some(port)));
                (normalize_host(host).ok_or(INVALID)?, port)
            }
        };
        if let Some(port) = port {
            let port = port
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| port.parse::<u16>().ok())
                .flatten()
                .filter(|port| *port > 0)
                .ok_or(INVALID)?;
            Ok(Self(format!("{host}:{port}")))
        } else {
            Ok(Self(host))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ServerAddress {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ServerAddress> for String {
    fn from(value: ServerAddress) -> Self {
        value.0
    }
}

impl fmt::Display for ServerAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

fn normalize_host(host: &str) -> Option<String> {
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Some(ip.to_string());
    }
    let labels = host.strip_suffix('.').unwrap_or(host);
    if labels.len() > 253
        || labels
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    let valid = labels.split('.').all(|label| {
        let bytes = label.as_bytes();
        bytes.len() <= 63
            && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
            && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    });
    valid.then(|| host.to_ascii_lowercase())
}

pub fn server_profile(root: &Path, id: Uuid) -> Result<Profile, String> {
    let (_lock, library) = storage::open(root)?;
    Ok(library.profiles[library.position(id)?].clone())
}

pub struct ServerBindingUpdate {
    pub profile: Profile,
    pub changed: bool,
}

impl ServerBindingUpdate {
    pub fn message(&self) -> &'static str {
        if !self.changed {
            "No server address changes."
        } else if self.profile.server_address.is_some() {
            "Server address saved."
        } else {
            "Server address removed."
        }
    }
}

/// Transact only the binding, using the value observed when the editor opened.
pub fn set_server_address(
    root: &Path,
    id: Uuid,
    expected: Option<&ServerAddress>,
    address: Option<ServerAddress>,
) -> Result<ServerBindingUpdate, String> {
    let (_lock, mut library) = storage::open(root)?;
    let position = library.position(id)?;
    let profile = &mut library.profiles[position];
    if profile.server_address.as_ref() != expected {
        return Err(
            "The server address changed in another window. Reload this instance and try again."
                .into(),
        );
    }
    if profile.server_address == address {
        return Ok(ServerBindingUpdate {
            profile: profile.clone(),
            changed: false,
        });
    }
    profile.server_address = address;
    let updated = profile.clone();
    storage::save(&root.join("personal"), &library)?;
    Ok(ServerBindingUpdate {
        profile: updated,
        changed: true,
    })
}

/// A local explanation only. It never asks the account provider, server, or network.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ServerJoinReadiness {
    NoServer,
    UnqualifiedPack,
    ProtectedLaunchUnavailable,
}

impl ServerJoinReadiness {
    pub const fn message(self) -> &'static str {
        match self {
            Self::NoServer => "Set a server address to keep it with this instance.",
            Self::UnqualifiedPack => "Join server is unavailable. This local pack still needs supported client files or a qualified loader.",
            Self::ProtectedLaunchUnavailable => "Join server is unavailable while protected Minecraft launch is unavailable.",
        }
    }
}

impl Profile {
    pub fn server_join_readiness(&self) -> ServerJoinReadiness {
        if self.server_address.is_none() {
            ServerJoinReadiness::NoServer
        } else if self
            .imported_pack
            .as_ref()
            .is_some_and(|pack| pack.loader.is_some() || pack.pending_files != 0)
        {
            ServerJoinReadiness::UnqualifiedPack
        } else {
            ServerJoinReadiness::ProtectedLaunchUnavailable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImportedPack, LoaderSpec, VanillaVersion};

    fn instance(server_address: Option<&str>, pack: Option<(Option<&str>, usize)>) -> Profile {
        Profile {
            icon_id: None,
            imported_pack: pack.map(|(family, pending_files)| ImportedPack {
                name: "Synthetic pack".into(),
                loader: family.map(|key| LoaderSpec::from_pack_dependency(key, "0.16.10").unwrap()),
                pending_files,
            }),
            server_address: server_address.map(|address| ServerAddress::parse(address).unwrap()),
            id: Uuid::from_u128(1),
            name: "Synthetic instance".into(),
            version: VanillaVersion::Release26_3,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    #[test]
    fn saved_destination_normalization_is_exact_at_each_boundary() {
        for (input, expected) in [
            ("  Play.Example.ORG  ", "play.example.org"),
            ("play.example.org.", "play.example.org."),
            ("LOCALHOST", "localhost"),
            ("a-b.example", "a-b.example"),
            ("192.0.2.40:25565", "192.0.2.40:25565"),
            ("[2001:0DB8::0001]:1", "[2001:db8::1]:1"),
            ("[::1]", "[::1]"),
            (
                "definitely-not-resolvable.invalid",
                "definitely-not-resolvable.invalid",
            ),
        ] {
            let address = ServerAddress::parse(input).unwrap();
            assert_eq!(address.as_str(), expected);
            assert_eq!(address.to_string(), expected);
        }

        // A 63-character label is the largest accepted label. The longest accepted
        // DNS host keeps four labels and a port inside the 260-character input limit.
        let longest_label = format!("{}.example", "a".repeat(63));
        assert!(ServerAddress::parse(&longest_label).is_ok());
        let longest_host = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61)
        );
        assert_eq!(longest_host.len(), 253);
        let host_with_port = format!("{longest_host}:25565");
        assert_eq!(host_with_port.len(), 259);
        assert!(ServerAddress::parse(&host_with_port).is_ok());

        let label_64 = format!("{}.example", "a".repeat(64));
        assert!(ServerAddress::parse(&label_64).is_err());
        let host_254 = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(62)
        );
        assert_eq!(host_254.len(), 254);
        assert!(ServerAddress::parse(&host_254).is_err());
        assert!(ServerAddress::parse(&format!("{host_254}:1")).is_err());
        assert!(ServerAddress::parse(&"a".repeat(261)).is_err());

        for input in [
            "",
            " ",
            "https://server.example",
            "server.example/path",
            "example.net?query",
            "example.net#world",
            "user@server.example",
            "a..example",
            ".example",
            "a-.example",
            "-a.example",
            "server_example",
            "1.2.3.999",
            "12345",
            "server.example:65536",
            "server.example:0",
            "server.example:",
            "server.example:+80",
            "server.example: 25565",
            "2001:db8::1",
            "[::1]junk",
            "[::1]:",
            "[fe80::1%eth0]",
            "server\n.example",
            "\tserver.example",
            "s\u{e9}rver.example",
        ] {
            assert!(ServerAddress::parse(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn optional_saved_destination_treats_only_spaces_as_absent() {
        assert_eq!(ServerAddress::parse_optional("").unwrap(), None);
        assert_eq!(ServerAddress::parse_optional("   ").unwrap(), None);
        assert_eq!(
            ServerAddress::parse_optional(" play.example.org ").unwrap(),
            Some(ServerAddress::parse("play.example.org").unwrap())
        );
        assert!(ServerAddress::parse_optional("\t").is_err());
    }

    #[test]
    fn saved_destination_serialization_reuses_only_normalized_text() {
        let address = ServerAddress::parse(" PLAY.Example.ORG:25565 ").unwrap();
        let encoded = serde_json::to_value(&address).unwrap();
        assert_eq!(encoded, serde_json::json!("play.example.org:25565"));
        let decoded: ServerAddress = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, address);
        assert_eq!(
            serde_json::from_str::<ServerAddress>("\"LOCALHOST\"")
                .unwrap()
                .as_str(),
            "localhost"
        );
        for invalid in [
            "\"\"",
            "\"https://server.example\"",
            "\"a..b\"",
            "\"server.example:0\"",
        ] {
            assert!(
                serde_json::from_str::<ServerAddress>(invalid).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn join_readiness_reports_only_the_local_blocker() {
        use ServerJoinReadiness::{NoServer, ProtectedLaunchUnavailable, UnqualifiedPack};

        assert_eq!(instance(None, None).server_join_readiness(), NoServer);
        assert_eq!(
            instance(None, Some((Some("fabric-loader"), 3))).server_join_readiness(),
            NoServer
        );
        assert_eq!(
            instance(Some("play.example.org"), None).server_join_readiness(),
            ProtectedLaunchUnavailable
        );
        assert_eq!(
            instance(Some("play.example.org"), Some((None, 0))).server_join_readiness(),
            ProtectedLaunchUnavailable
        );
        for pack in [(Some("fabric-loader"), 0), (None, 1), (Some("neoforge"), 2)] {
            assert_eq!(
                instance(Some("play.example.org"), Some(pack)).server_join_readiness(),
                UnqualifiedPack
            );
        }
        // A missing bound address is reported first, even when the pack is pending.
        assert_eq!(
            instance(None, Some((None, 1))).server_join_readiness(),
            NoServer
        );

        for (readiness, encoded) in [
            (NoServer, "noServer"),
            (UnqualifiedPack, "unqualifiedPack"),
            (ProtectedLaunchUnavailable, "protectedLaunchUnavailable"),
        ] {
            assert_eq!(serde_json::to_value(readiness).unwrap(), encoded);
            assert!(!readiness.message().is_empty());
        }
        assert!(NoServer.message().starts_with("Set a server address"));
        assert!(UnqualifiedPack
            .message()
            .starts_with("Join server is unavailable."));
        assert!(ProtectedLaunchUnavailable
            .message()
            .starts_with("Join server is unavailable"));
        assert_ne!(NoServer.message(), UnqualifiedPack.message());
        assert_ne!(
            UnqualifiedPack.message(),
            ProtectedLaunchUnavailable.message()
        );
    }
}
