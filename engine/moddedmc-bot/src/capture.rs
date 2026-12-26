use pumpkin_data::packet::{CURRENT_MC_VERSION, clientbound::play as p};
use pumpkin_protocol::{
    RawPacket,
    ser::{NetworkReadExt as _, NetworkReadSliceExt as _},
};
use tokio::io::AsyncWriteExt as _;

const MAX_WINDOW: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub struct Capture {
    name: String,
    bytes: Vec<u8>,
    retain_fences: bool,
}

impl Capture {
    pub fn start(name: &str) -> Option<Self> {
        std::env::var_os("MODDEDMC_BOT_CAPTURE").map(|_| Self {
            name: name.into(),
            bytes: Vec::new(),
            retain_fences: std::env::var_os("MODDEDMC_BOT_CAPTURE_RETAIN").is_some(),
        })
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
            p::UPDATE_TAGS,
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
        if self.bytes.len() + 8 + packet.payload.len() > MAX_WINDOW {
            return Err("packet capture window exceeds 32 MiB".into());
        }
        self.bytes.extend_from_slice(&packet.id.to_be_bytes());
        self.bytes
            .extend_from_slice(&(packet.payload.len() as u32).to_be_bytes());
        self.bytes.extend_from_slice(&packet.payload);
        // Test-only readiness receipt: log only after the actual frame is stored.
        // The separate packet reader validates marker order and complete entry bytes.
        if packet.id == p::RECIPE_BOOK_ADD.0 {
            report_recipe_book_receipt(&packet.payload, self.retain_fences);
        }
        Ok(())
    }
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
    if let Some(entries) = full_recipe_replacement_count(payload) {
        Some(RecipeBookReceipt::Full(entries))
    } else if retain_fences {
        single_recipe_book_add(payload)
            .map(|(display, kind)| RecipeBookReceipt::Incremental(display, kind))
    } else {
        None
    }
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
