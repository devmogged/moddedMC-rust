//! Optional raw configuration receipt, separate from the play packet ID space.
use std::{collections::HashSet, ffi::OsStr, path::Path};

use pumpkin_data::packet::{CURRENT_MC_VERSION, clientbound::config as c};
use pumpkin_protocol::{
    ClientPacket, RawPacket, ServerPacket,
    java::server::config::SKnownPacks,
    ser::{NetworkReadExt, NetworkReadSliceExt as _},
};
use tokio::io::AsyncWriteExt as _;

use super::{check_frame, record_frame};

const MAX_REGISTRIES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RegistryMode {
    Empty,
    AdvertisedCore,
}

impl RegistryMode {
    pub(super) fn parse(setting: Option<&OsStr>) -> Result<Option<Self>, String> {
        match setting {
            None => Ok(None),
            Some(value) if value == "empty" => Ok(Some(Self::Empty)),
            Some(value) if value == "advertised-core" => Ok(Some(Self::AdvertisedCore)),
            Some(_) => Err("MODDEDMC_BOT_REGISTRY_CAPTURE must be empty or advertised-core".into()),
        }
    }

    const fn file_component(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::AdvertisedCore => "advertised-core",
        }
    }

    fn reply(self, original: &[u8]) -> Result<SKnownPacks<'_>, String> {
        check_frame(0, original.len())?;
        // The pinned C/S known packs codecs share this same bounded tuple-list body.
        let mut payload = original;
        let offer = SKnownPacks::read(&mut payload, &CURRENT_MC_VERSION)
            .map_err(|err| format!("invalid known packs offer: {err}"))?;
        if !payload.is_empty() {
            return Err("trailing bytes in known packs offer".into());
        }
        // Reject noncanonical VarInts/string lengths as well as malformed tuples.
        let mut canonical = Vec::new();
        offer
            .write_packet_data(&mut canonical, &CURRENT_MC_VERSION)
            .map_err(|err| format!("cannot encode known packs offer: {err}"))?;
        if canonical != original {
            return Err("noncanonical known packs offer".into());
        }
        let mut tuples = HashSet::new();
        for pack in &offer.known_packs {
            if pack.namespace.is_empty()
                || pack.id.is_empty()
                || pack.version.is_empty()
                || !tuples.insert((pack.namespace, pack.id, pack.version))
            {
                return Err("empty or duplicate known packs tuple".into());
            }
        }
        if self == Self::Empty {
            return Ok(SKnownPacks {
                known_packs: Vec::new(),
            });
        }

        // Exercise the server's known-core protocol branch, not local core resource loading.
        // Never invent a tuple or echo any other advertised pack.
        let version = CURRENT_MC_VERSION.to_string();
        // The tuples above are unique, so at most one can match.
        let pack = offer
            .known_packs
            .into_iter()
            .find(|pack| {
                pack.namespace == "minecraft" && pack.id == "core" && pack.version == version
            })
            .ok_or("exact vanilla core pack was not offered")?;
        Ok(SKnownPacks {
            known_packs: vec![pack],
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Offer,
    Registries,
    Tags,
    Complete,
}

pub(super) struct RegistryCapture {
    mode: RegistryMode,
    phase: Phase,
    registry_ids: HashSet<String>,
    bytes: Vec<u8>,
}

impl RegistryCapture {
    pub(super) fn new(mode: RegistryMode) -> Self {
        Self {
            mode,
            phase: Phase::Offer,
            registry_ids: HashSet::new(),
            bytes: Vec::new(),
        }
    }

    pub(super) fn reply<'a>(&self, payload: &'a [u8]) -> Result<SKnownPacks<'a>, String> {
        self.mode.reply(payload)
    }

    pub(super) fn record(&mut self, packet: &RawPacket) -> Result<(), String> {
        if ![
            c::SELECT_KNOWN_PACKS,
            c::REGISTRY_DATA,
            c::UPDATE_TAGS,
            c::FINISH_CONFIGURATION,
        ]
        .iter()
        .any(|kind| kind.0 == packet.id)
        {
            // Branding, resources, extension negotiation and unrelated traffic are not retained.
            return Ok(());
        }
        check_frame(self.bytes.len(), packet.payload.len())?;
        let next = match packet.id {
            id if id == c::SELECT_KNOWN_PACKS.0 && self.phase == Phase::Offer => {
                self.reply(&packet.payload)?;
                Phase::Registries
            }
            id if id == c::REGISTRY_DATA.0 && self.phase == Phase::Registries => {
                self.register_id(&packet.payload)?;
                Phase::Registries
            }
            id if id == c::UPDATE_TAGS.0
                && self.phase == Phase::Registries
                && !self.registry_ids.is_empty() =>
            {
                let mut payload = &packet.payload[..];
                let count = payload.get_var_int().map_err(|err| err.to_string())?.0;
                if count < 0
                    || count as usize > MAX_REGISTRIES
                    || (count == 0 && !payload.is_empty())
                    || count as usize > payload.len() / 2
                {
                    return Err("invalid configuration tags header".into());
                }
                Phase::Tags
            }
            id if id == c::FINISH_CONFIGURATION.0
                && self.phase == Phase::Tags
                && packet.payload.is_empty() =>
            {
                Phase::Complete
            }
            _ => return Err("unexpected or malformed configuration registry packet".into()),
        };
        record_frame(&mut self.bytes, packet)?;
        self.phase = next;
        Ok(())
    }

    fn register_id(&mut self, mut payload: &[u8]) -> Result<(), String> {
        let id = payload.get_str_borrowed().map_err(|err| err.to_string())?;
        let count = payload.get_var_int().map_err(|err| err.to_string())?.0;
        if id.is_empty()
            || id.len() > 256
            || count < 0
            || (count == 0 && !payload.is_empty())
            || count as usize > payload.len() / 2
            || self.registry_ids.len() >= MAX_REGISTRIES
        {
            return Err("invalid configuration registry header or count".into());
        }
        if !self.registry_ids.insert(id.to_owned()) {
            return Err("duplicate configuration registry ID".into());
        }
        Ok(())
    }

    pub(super) async fn finish(self, name: &str) -> Result<(), String> {
        if self.phase != Phase::Complete {
            return Err("configuration registry capture is incomplete".into());
        }
        let path = format!("bot-{name}.{}.config.packets", self.mode.file_component());
        write_new_capture(Path::new(&path), &self.bytes).await
    }
}

async fn write_new_capture(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await
        .map_err(|err| err.to_string())?;
    file.write_all(bytes).await.map_err(|err| err.to_string())?;
    file.flush().await.map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use bytes::Bytes;
    use pumpkin_data::{packet::CURRENT_MC_VERSION, registry::RegistryEntryData};
    use pumpkin_protocol::{
        ClientPacket, KnownPack, RawPacket,
        java::client::config::{CFinishConfig, CKnownPacks, CRegistryData, CUpdateTags},
        packet::MultiVersionJavaPacket,
    };

    use super::{RegistryCapture, RegistryMode, c, write_new_capture};

    fn packet<P: ClientPacket + MultiVersionJavaPacket>(value: &P) -> Result<RawPacket, String> {
        let mut payload = Vec::new();
        value
            .write_packet_data(&mut payload, &CURRENT_MC_VERSION)
            .map_err(|err| err.to_string())?;
        Ok(RawPacket {
            id: P::to_id(CURRENT_MC_VERSION),
            payload: payload.into(),
        })
    }

    fn offer() -> Result<RawPacket, String> {
        let version = CURRENT_MC_VERSION.to_string();
        packet(&CKnownPacks::new(&[
            KnownPack {
                namespace: "test",
                id: "unrelated",
                version: "1",
            },
            KnownPack {
                namespace: "minecraft",
                id: "core",
                version: &version,
            },
        ]))
    }

    fn registry(id: &str) -> Result<RawPacket, String> {
        packet(&CRegistryData::new(
            &id.to_owned(),
            &[RegistryEntryData {
                entry_id: "test:entry".to_owned(),
                data: Some(vec![10, 0].into_boxed_slice()),
            }],
        ))
    }

    fn tags() -> Result<RawPacket, String> {
        let sets = BTreeMap::from([("test:effects".to_owned(), vec![1u16, 2])]);
        packet(&CUpdateTags::new(&[]).with_mob_effect_tags(&sets))
    }

    #[test]
    fn exact_advertised_core_only_and_empty_reply() -> Result<(), String> {
        let offered = offer()?;
        let empty = RegistryMode::Empty.reply(&offered.payload)?;
        assert!(empty.known_packs.is_empty());

        let selected = RegistryMode::AdvertisedCore.reply(&offered.payload)?;
        assert_eq!(selected.known_packs.len(), 1);
        let core = &selected.known_packs[0];
        assert_eq!(core.namespace, "minecraft");
        assert_eq!(core.id, "core");
        assert_eq!(core.version, CURRENT_MC_VERSION.to_string());
        let expected_packet = packet(&CKnownPacks::new(&[KnownPack {
            namespace: core.namespace,
            id: core.id,
            version: core.version,
        }]))?;
        assert_eq!(packet(&selected)?.payload, expected_packet.payload);
        assert_eq!(packet(&empty)?.payload.as_ref(), &[0]);

        let wrong = packet(&CKnownPacks::new(&[KnownPack {
            namespace: "minecraft",
            id: "core",
            version: "other-version",
        }]))?;
        assert!(RegistryMode::AdvertisedCore.reply(&wrong.payload).is_err());
        assert!(
            RegistryMode::Empty
                .reply(&wrong.payload)?
                .known_packs
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn malformed_and_duplicate_offers_are_refused() -> Result<(), String> {
        let version = CURRENT_MC_VERSION.to_string();
        let duplicate = packet(&CKnownPacks::new(&[
            KnownPack {
                namespace: "minecraft",
                id: "core",
                version: &version,
            },
            KnownPack {
                namespace: "minecraft",
                id: "core",
                version: &version,
            },
        ]))?;
        let one = offer()?;
        let mut trailing = one.payload.to_vec();
        trailing.push(0);
        let malformed = [
            &duplicate.payload[..],
            &one.payload[..one.payload.len() - 1],
            trailing.as_slice(),
            &[65],
            &[0x80, 0],
            &[0xff, 0xff, 0xff, 0xff, 0x0f],
        ];
        for mode in [RegistryMode::Empty, RegistryMode::AdvertisedCore] {
            for bytes in malformed {
                assert!(mode.reply(bytes).is_err());
            }
        }
        assert!(RegistryMode::AdvertisedCore.reply(&[0]).is_err());
        assert!(RegistryMode::Empty.reply(&[0])?.known_packs.is_empty());
        Ok(())
    }

    #[test]
    fn raw_configuration_frames_are_complete_ordered_and_filtered() -> Result<(), String> {
        let offer = offer()?;
        let registry1 = registry("minecraft:chat_type")?;
        let registry2 = registry("minecraft:painting_variant")?;
        let tags = tags()?;
        let finish = packet(&CFinishConfig)?;
        let mut capture = RegistryCapture::new(RegistryMode::AdvertisedCore);
        let unrelated = RawPacket {
            id: c::CUSTOM_PAYLOAD.0,
            payload: Bytes::from_static(b"not retained"),
        };
        capture.record(&unrelated)?;

        let frames = [&offer, &registry1, &registry2, &tags, &finish];
        for frame in frames {
            capture.record(frame)?;
            capture.record(&unrelated)?;
        }

        let mut raw = &capture.bytes[..];
        for frame in frames {
            let (header, rest) = raw.split_at_checked(8).ok_or("missing frame header")?;
            assert_eq!(&header[..4], &frame.id.to_be_bytes());
            let length = u32::from_be_bytes(
                header[4..8]
                    .try_into()
                    .map_err(|_| "invalid length header")?,
            ) as usize;
            let (payload, rest) = rest.split_at_checked(length).ok_or("truncated frame")?;
            assert_eq!(payload, frame.payload.as_ref());
            raw = rest;
        }
        assert!(raw.is_empty());
        assert!(capture.record(&finish).is_err());
        Ok(())
    }

    #[test]
    fn duplicates_wrong_order_and_bad_headers_fail_closed() -> Result<(), String> {
        let first = offer()?;
        let registry = registry("minecraft:painting_variant")?;
        let tags = tags()?;
        let finish = packet(&CFinishConfig)?;
        let mut capture = RegistryCapture::new(RegistryMode::Empty);
        for frame in [&registry, &tags, &finish] {
            assert!(capture.record(frame).is_err());
        }
        capture.record(&first)?;
        assert!(capture.record(&first).is_err());
        assert!(capture.record(&tags).is_err());
        let malformed = RawPacket {
            id: c::REGISTRY_DATA.0,
            payload: Bytes::from_static(b"\x05abc"),
        };
        assert!(capture.record(&malformed).is_err());
        capture.record(&registry)?;
        assert!(capture.record(&registry).is_err());
        let malformed_tags = RawPacket {
            id: c::UPDATE_TAGS.0,
            payload: Bytes::from_static(b"\x02"),
        };
        assert!(capture.record(&malformed_tags).is_err());
        assert!(capture.record(&finish).is_err());
        capture.record(&tags)?;
        assert!(capture.record(&tags).is_err());
        assert!(capture.record(&registry).is_err());
        let malformed_finish = RawPacket {
            id: c::FINISH_CONFIGURATION.0,
            payload: Bytes::from_static(b"\x00"),
        };
        assert!(capture.record(&malformed_finish).is_err());
        capture.record(&finish)?;
        Ok(())
    }

    #[tokio::test]
    async fn receipt_file_refuses_overwriting_existing_evidence() -> Result<(), String> {
        assert!(
            RegistryCapture::new(RegistryMode::Empty)
                .finish("NoFile")
                .await
                .is_err()
        );
        let root = std::env::temp_dir().join(format!("registry-capture-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir(&root)
            .await
            .map_err(|err| err.to_string())?;
        let path = root.join("bot-Test.empty.config.packets");
        let result = async {
            write_new_capture(&path, b"first").await?;
            assert!(write_new_capture(&path, b"second").await.is_err());
            let saved = tokio::fs::read(&path)
                .await
                .map_err(|err| err.to_string())?;
            assert_eq!(saved, b"first");
            Ok(())
        }
        .await;
        tokio::fs::remove_dir_all(root)
            .await
            .map_err(|err| err.to_string())?;
        result
    }
}
