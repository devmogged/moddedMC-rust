use pumpkin_data::packet::{CURRENT_MC_VERSION, clientbound::play as p};
use pumpkin_protocol::{
    RawPacket,
    java::server::config::SKnownPacks,
    ser::{NetworkReadExt as _, NetworkReadSliceExt as _},
};
use tokio::io::AsyncWriteExt as _;

mod registry;

use registry::{RegistryCapture, RegistryMode};

const MAX_WINDOW: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub struct Capture {
    name: String,
    bytes: Vec<u8>,
    registry: Option<RegistryCapture>,
    retain_play_tags: bool,
    retain_fences: bool,
}

impl Capture {
    pub fn start(name: &str) -> Result<Option<Self>, String> {
        let enabled = std::env::var_os("MODDEDMC_BOT_CAPTURE").is_some();
        let mode =
            RegistryMode::parse(std::env::var_os("MODDEDMC_BOT_REGISTRY_CAPTURE").as_deref())?;
        Self::with_mode(name, enabled, mode)
    }

    fn with_mode(
        name: &str,
        enabled: bool,
        mode: Option<RegistryMode>,
    ) -> Result<Option<Self>, String> {
        if mode.is_some()
            && (!enabled
                || name.is_empty()
                || name.len() > 16
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
        {
            return Err(
                "registry capture requires MODDEDMC_BOT_CAPTURE and a stock player name".into(),
            );
        }
        Ok(enabled.then(|| Self {
            name: name.into(),
            bytes: Vec::new(),
            registry: mode.map(RegistryCapture::new),
            retain_play_tags: mode.is_some(),
            retain_fences: std::env::var_os("MODDEDMC_BOT_CAPTURE_RETAIN").is_some(),
        }))
    }

    pub fn record_configuration(&mut self, packet: &RawPacket) -> Result<(), String> {
        if let Some(registry) = &mut self.registry {
            registry.record(packet)?;
        }
        Ok(())
    }

    pub fn known_packs_reply<'a>(&self, payload: &'a [u8]) -> Result<SKnownPacks<'a>, String> {
        self.registry.as_ref().map_or_else(
            || {
                Ok(SKnownPacks {
                    known_packs: Vec::new(),
                })
            },
            |registry| registry.reply(payload),
        )
    }

    pub async fn finish_configuration(&mut self) -> Result<(), String> {
        if let Some(registry) = self.registry.take() {
            registry.finish(&self.name).await?;
        }
        Ok(())
    }

    pub async fn receive(&mut self, packet: &RawPacket) -> Result<Option<String>, String> {
        if packet.id == p::SYSTEM_CHAT.0 {
            let mut payload = &packet.payload[..];
            if let Ok(component) = payload.get_component(&CURRENT_MC_VERSION) {
                let text = component.get_text();
                if let Some(index) = text.strip_prefix("moddedmc_harness_packet_fence_")
                    && index.parse::<u32>().is_ok()
                {
                    if self.retain_fences {
                        // Opt-in fixture snapshots preserve the distinct real
                        // windows; a repeated fence must not overwrite evidence.
                        let path = format!("bot-{}-fence-{index}.packets", self.name);
                        let mut file = tokio::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(path)
                            .await
                            .map_err(|e| e.to_string())?;
                        file.write_all(&self.bytes)
                            .await
                            .map_err(|e| e.to_string())?;
                        file.flush().await.map_err(|e| e.to_string())?;
                    }
                    tokio::fs::write(format!("bot-{}.packets", self.name), &self.bytes)
                        .await
                        .map_err(|e| e.to_string())?;
                    self.bytes.clear();
                    return Ok(Some(text));
                }
            }
        }
        self.record(packet)?;
        Ok(None)
    }

    pub fn record(&mut self, packet: &RawPacket) -> Result<(), String> {
        if packet.id == p::UPDATE_TAGS.0 && !self.retain_play_tags {
            return Ok(());
        }
        if [
            p::KEEP_ALIVE,
            p::BLOCK_CHANGED_ACK,
            p::BUNDLE_DELIMITER,
            p::PING,
            p::PONG_RESPONSE,
            p::LEVEL_CHUNK_WITH_LIGHT,
            p::CHUNK_BATCH_START,
            p::CHUNK_BATCH_FINISHED,
            p::CHUNKS_BIOMES,
            p::UPDATE_RECIPES,
        ]
        .iter()
        .any(|kind| kind.0 == packet.id)
        {
            return Ok(());
        }
        if packet.id == p::CUSTOM_PAYLOAD.0 {
            let mut payload = &packet.payload[..];
            if payload.get_str_borrowed().ok() == Some(crate::compact_chunk::CHANNEL) {
                return Ok(());
            }
        }
        record_frame(&mut self.bytes, packet)?;
        // Test-only readiness receipt: log only after the actual frame is stored.
        // The separate packet reader validates marker order and complete entry bytes.
        if packet.id == p::RECIPE_BOOK_ADD.0 {
            report_recipe_book_receipt(&packet.payload, self.retain_fences);
        }
        Ok(())
    }
}

fn check_frame(bytes: usize, payload: usize) -> Result<(), String> {
    if bytes
        .checked_add(8)
        .and_then(|size| size.checked_add(payload))
        .is_none_or(|size| size > MAX_WINDOW)
    {
        return Err("packet capture window exceeds 32 MiB".into());
    }
    Ok(())
}

fn record_frame(bytes: &mut Vec<u8>, packet: &RawPacket) -> Result<(), String> {
    check_frame(bytes.len(), packet.payload.len())?;
    bytes.extend_from_slice(&packet.id.to_be_bytes());
    bytes.extend_from_slice(&(packet.payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&packet.payload);
    Ok(())
}

#[expect(
    clippy::print_stdout,
    reason = "the capture-mode bot reports the observed receipt to the scenario runner"
)]
fn report_recipe_book_receipt(payload: &[u8], retain_fences: bool) {
    match recipe_book_receipt(payload, retain_fences) {
        Some(RecipeBookReceipt::Full(entries)) => {
            println!("[bot] captured full recipe-book replacement: {entries} entries");
        }
        Some(RecipeBookReceipt::Incremental(display, kind)) => {
            println!(
                "[bot] captured incremental recipe-book receipt: display {display} type {kind}"
            );
        }
        None => {}
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RecipeBookReceipt {
    Full(i32),
    Incremental(i32, i32),
}

// Full readiness is reported in capture mode. Incremental readiness needs
// retained captures as well; it is not safe to infer packet absence from a
// missing incremental log when MODDEDMC_BOT_CAPTURE_RETAIN is unset.
fn recipe_book_receipt(payload: &[u8], retain_fences: bool) -> Option<RecipeBookReceipt> {
    let full = full_recipe_replacement_count(payload).map(RecipeBookReceipt::Full);
    if !retain_fences {
        return full;
    }
    full.or_else(|| {
        single_recipe_book_add(payload)
            .map(|(display, kind)| RecipeBookReceipt::Incremental(display, kind))
    })
}

fn single_recipe_book_add(mut payload: &[u8]) -> Option<(i32, i32)> {
    if payload.get_var_int().ok()?.0 != 1 {
        return None;
    }
    let display = payload.get_var_int().ok()?.0;
    let kind = payload.get_var_int().ok()?.0;
    (display >= 0 && kind >= 0 && payload.len() >= 3 && payload.last() == Some(&0))
        .then_some((display, kind))
}

fn full_recipe_replacement_count(mut payload: &[u8]) -> Option<i32> {
    let count = payload.get_var_int().ok()?.0;
    (count > 1 && payload.len() >= 4 && payload.last() == Some(&1)).then_some(count)
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, ffi::OsStr};

    use bytes::Bytes;
    use pumpkin_data::packet::CURRENT_MC_VERSION;
    use pumpkin_protocol::{ClientPacket, java::client::play::CUpdateTagsPlay};

    use super::{Capture, MAX_WINDOW, RawPacket, RegistryMode, check_frame, p};

    #[test]
    fn registry_mode_is_explicit_and_requires_ordinary_capture() -> Result<(), String> {
        assert_eq!(RegistryMode::parse(None)?, None);
        assert_eq!(
            RegistryMode::parse(Some(OsStr::new("empty")))?,
            Some(RegistryMode::Empty)
        );
        assert_eq!(
            RegistryMode::parse(Some(OsStr::new("advertised-core")))?,
            Some(RegistryMode::AdvertisedCore)
        );
        for invalid in ["", "true", "core", "Advertised-core"] {
            assert!(RegistryMode::parse(Some(OsStr::new(invalid))).is_err());
        }
        assert!(Capture::with_mode("Test", false, None)?.is_none());
        assert!(Capture::with_mode("Test", false, Some(RegistryMode::Empty)).is_err());
        assert!(Capture::with_mode("../Test", true, Some(RegistryMode::Empty)).is_err());
        assert!(Capture::with_mode("abcdefghijklmnopq", true, Some(RegistryMode::Empty)).is_err());
        assert!(Capture::with_mode("Test_1", true, Some(RegistryMode::Empty))?.is_some());
        Ok(())
    }

    #[test]
    fn ordinary_capture_keeps_empty_reply_and_drops_tags() -> Result<(), String> {
        let sets = BTreeMap::from([("test:effect".to_owned(), vec![1u16, 2])]);
        let mut payload = Vec::new();
        CUpdateTagsPlay::mob_effects(&sets)
            .write_packet_data(&mut payload, &CURRENT_MC_VERSION)
            .map_err(|err| err.to_string())?;
        let update = RawPacket {
            id: p::UPDATE_TAGS.0,
            payload: payload.into(),
        };
        let terrain = RawPacket {
            id: p::LEVEL_CHUNK_WITH_LIGHT.0,
            payload: Bytes::from_static(b"terrain omitted"),
        };
        let mut ordinary = Capture::with_mode("Test", true, None)?.ok_or("missing capture")?;
        // The legacy mode never parses known packs, even a malformed offer.
        assert!(
            ordinary
                .known_packs_reply(b"malformed")?
                .known_packs
                .is_empty()
        );
        ordinary.record_configuration(&update)?;
        ordinary.record(&update)?;
        ordinary.record(&terrain)?;
        assert!(ordinary.bytes.is_empty());

        let mut opted = Capture::with_mode("Test", true, Some(RegistryMode::Empty))?
            .ok_or("missing registry capture")?;
        opted.record(&terrain)?;
        opted.record(&update)?;
        assert_eq!(&opted.bytes[..4], &p::UPDATE_TAGS.0.to_be_bytes());
        assert_eq!(
            &opted.bytes[4..8],
            &(update.payload.len() as u32).to_be_bytes()
        );
        assert_eq!(&opted.bytes[8..], update.payload.as_ref());
        Ok(())
    }

    #[test]
    fn captures_are_bounded_including_frame_header() {
        assert!(check_frame(0, MAX_WINDOW - 8).is_ok());
        assert!(check_frame(0, MAX_WINDOW - 7).is_err());
        assert!(check_frame(MAX_WINDOW - 8, 0).is_ok());
        assert!(check_frame(MAX_WINDOW - 7, 0).is_err());
        assert!(check_frame(usize::MAX, 0).is_err());
        assert!(check_frame(0, usize::MAX).is_err());
    }
}

#[cfg(test)]
mod recipe_receipt_tests {
    use super::*;

    #[test]
    fn incremental_receipt_reports_only_actual_single_display_with_replace_false() {
        assert_eq!(
            single_recipe_book_add(&[1, 228, 1, 1, 0, 2, 0]),
            Some((228, 1))
        );
        assert!(single_recipe_book_add(&[2, 1, 0, 0, 2, 0]).is_none());
        assert!(single_recipe_book_add(&[1, 1, 0, 0, 2, 1]).is_none());
        assert!(single_recipe_book_add(&[1, 1, 0]).is_none());
    }

    #[test]
    fn receipt_readiness_is_gated_by_retained_capture_only_for_incremental_frames() {
        let full = [2, 0, 1, 0, 1];
        let grant = [1, 0xe4, 0x01, 1, 8, 7, 2, 0];
        for retain in [false, true] {
            assert_eq!(
                recipe_book_receipt(&full, retain),
                Some(RecipeBookReceipt::Full(2))
            );
            assert_eq!(recipe_book_receipt(&[], retain), None);
        }
        assert_eq!(recipe_book_receipt(&grant, false), None);
        assert_eq!(
            recipe_book_receipt(&grant, true),
            Some(RecipeBookReceipt::Incremental(228, 1))
        );
    }

    #[test]
    fn full_replacement_receipt_refuses_incremental_empty_and_truncated_frames() {
        // Header-only synthetic controls; actual entry validation is independent.
        assert_eq!(full_recipe_replacement_count(&[2, 0, 1, 0, 1]), Some(2));
        for invalid in [
            &[1, 0, 1, 0, 1][..],
            &[2, 0, 1, 0, 0],
            &[2, 0, 1],
            &[0],
            &[128],
        ] {
            assert!(full_recipe_replacement_count(invalid).is_none());
        }
    }
}
