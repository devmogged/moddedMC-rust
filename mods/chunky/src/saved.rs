//! Chunky's world iterator, generation map and rescan use different notions
//! of "full". Keep the saved header intact until the caller chooses a policy.
use moddedmc_api::{
    abi::{
        REGION_CURRENT_VERSION, REGION_IN_MEMORY, REGION_LIGHT_TAG, REGION_POSITIVE_UPDATE,
        REGION_PUMP, REGION_STATUS_EMPTY, REGION_STATUS_FULL, REGION_STATUS_MASK,
        REGION_STATUS_PARTIAL, REGION_STATUS_UNKNOWN,
    },
    chunks::Chunks,
};

use crate::ChunkPos;

pub(super) fn read(chunks: Chunks, world: &str, region: ChunkPos) -> Option<[u8; 1024]> {
    let (tx, rx) = std::sync::mpsc::channel();
    if !chunks.region_metadata(world, region.0, region.1, move |slots| {
        let _ = tx.send(slots);
    }) {
        return None;
    }
    rx.recv().ok().flatten()
}

pub(super) enum Terrain {
    Unknown,
    Missing,
    Partial,
    Unfinished,
    Full { current: bool },
}

impl Terrain {
    pub(super) fn decode(byte: u8) -> Self {
        if byte == REGION_STATUS_EMPTY {
            return Self::Missing;
        }
        let flags = byte & !REGION_STATUS_MASK;
        let tags = REGION_LIGHT_TAG | REGION_POSITIVE_UPDATE;
        // A native header has no NBT tags. A queued or loaded chunk
        // supersedes the disk and carries no saved fields at all.
        let (finished, current) = match flags & !REGION_CURRENT_VERSION {
            REGION_IN_MEMORY if flags == REGION_IN_MEMORY => (true, true),
            REGION_PUMP => (true, flags & REGION_CURRENT_VERSION != 0),
            nbt if nbt & !tags == 0 => (nbt == tags, flags & REGION_CURRENT_VERSION != 0),
            _ => return Self::Unknown,
        };
        match byte & REGION_STATUS_MASK {
            REGION_STATUS_PARTIAL => Self::Partial,
            REGION_STATUS_FULL if finished => Self::Full { current },
            REGION_STATUS_FULL => Self::Unfinished,
            _ => Self::Unknown,
        }
    }
}

/// Only the rescan skips current, fully saved terrain. Keep unknown
/// slots distinct so the worker retries them before stopping safely.
pub(super) fn rescan_status(byte: u8) -> u8 {
    match Terrain::decode(byte) {
        Terrain::Unknown => REGION_STATUS_UNKNOWN,
        Terrain::Missing => REGION_STATUS_EMPTY,
        Terrain::Full { current: true } => REGION_STATUS_FULL,
        Terrain::Full { current: false } | Terrain::Unfinished | Terrain::Partial => {
            REGION_STATUS_PARTIAL
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_nbt_requires_both_save_tags_and_a_current_version_to_skip() {
        for tags in 0_u8..8 {
            let byte = REGION_STATUS_FULL | (tags << 2);
            let expected = if tags == 7 {
                REGION_STATUS_FULL
            } else {
                REGION_STATUS_PARTIAL
            };
            assert_eq!(rescan_status(byte), expected, "flags {tags:03b}");
            assert_eq!(
                rescan_status(REGION_STATUS_PARTIAL | (tags << 2)),
                REGION_STATUS_PARTIAL
            );
        }
        assert_eq!(rescan_status(REGION_STATUS_EMPTY), REGION_STATUS_EMPTY);
    }

    #[test]
    fn native_and_live_chunks_do_not_require_java_tags() {
        let native = REGION_STATUS_FULL | REGION_PUMP;
        assert_eq!(rescan_status(native), REGION_STATUS_PARTIAL);
        assert_eq!(
            rescan_status(native | REGION_CURRENT_VERSION),
            REGION_STATUS_FULL
        );
        assert_eq!(
            rescan_status(REGION_STATUS_FULL | REGION_IN_MEMORY),
            REGION_STATUS_FULL
        );
        assert_eq!(
            rescan_status(REGION_STATUS_PARTIAL | REGION_IN_MEMORY),
            REGION_STATUS_PARTIAL
        );
    }

    #[test]
    fn unreadable_and_contradictory_metadata_cannot_authorize_generation() {
        for byte in [
            REGION_STATUS_UNKNOWN,
            REGION_STATUS_EMPTY | REGION_LIGHT_TAG,
            REGION_STATUS_UNKNOWN | REGION_CURRENT_VERSION,
            REGION_STATUS_FULL | REGION_PUMP | REGION_LIGHT_TAG,
            REGION_STATUS_FULL | REGION_IN_MEMORY | REGION_PUMP,
            REGION_STATUS_FULL | REGION_IN_MEMORY | REGION_CURRENT_VERSION,
            REGION_STATUS_PARTIAL | REGION_IN_MEMORY | REGION_POSITIVE_UPDATE,
            REGION_STATUS_FULL | 0x80,
        ] {
            assert_eq!(rescan_status(byte), REGION_STATUS_UNKNOWN, "byte {byte:#x}");
        }
    }
}
