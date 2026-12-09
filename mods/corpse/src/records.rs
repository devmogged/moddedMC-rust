use std::{collections::hash_map::RandomState, hash::BuildHasher};

use fastnbt::ByteArray;
use moddedmc_api::{Player, abi::MAX_BLOCK_BREAK_DROPS};
use serde::{Deserialize, Serialize};

use crate::settings::{now_millis, settings};

pub fn blob(bytes: &[u8]) -> ByteArray {
    ByteArray::new(bytes.iter().copied().map(u8::cast_signed).collect())
}

pub fn unblob(bytes: &ByteArray) -> Vec<u8> {
    bytes.iter().copied().map(i8::cast_unsigned).collect()
}

fn new_actor_uuid() -> [u8; 16] {
    let salt = RandomState::new();
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&salt.hash_one(0_u8).to_be_bytes());
    bytes[8..].copy_from_slice(&salt.hash_one(1_u8).to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedStack {
    pub slot: i32,
    bytes: ByteArray,
}

impl SavedStack {
    pub fn new(slot: i32, bytes: &[u8]) -> Self {
        Self {
            slot,
            bytes: blob(bytes),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        unblob(&self.bytes)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Grave {
    pub id: i64,
    actor_uuid: ByteArray,
    player_uuid: ByteArray,
    pub owner: String,
    pub dimension: String,
    pub position: [f64; 3],
    pub body_position: [f64; 3],
    pub yaw: f32,
    pub created_at: i64,
    #[serde(
        default = "history_default",
        skip_serializing_if = "history_is_default"
    )]
    recorded: bool,
    profile: ByteArray,
    pub pending: bool,
    pub present: bool,
    pub items: Vec<SavedStack>,
    pub original: Vec<SavedStack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_equipment: Vec<SavedStack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    overflow: Vec<ByteArray>,
    #[serde(default, skip_serializing_if = "is_zero")]
    next_page: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<OverflowPage>,
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

const fn history_default() -> bool {
    true
}

const fn history_is_default(recorded: &bool) -> bool {
    *recorded
}

pub const PAGE_SLOTS: usize = 45;

#[derive(Clone, Serialize, Deserialize)]
pub struct OverflowPage {
    pub id: i32,
    pub slots: Vec<ByteArray>,
}

impl Grave {
    #[allow(clippy::too_many_arguments)]
    pub fn mob(
        id: i64,
        dimension: &str,
        uuid: [u8; 16],
        name: String,
        position: [f64; 3],
        yaw: f32,
        items: Vec<SavedStack>,
        overflow: Vec<ByteArray>,
    ) -> Option<Self> {
        let profile = fastnbt::to_bytes(&std::collections::HashMap::from([
            (
                "id",
                fastnbt::Value::IntArray(fastnbt::IntArray::new(
                    uuid.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|part| i32::from_be_bytes(*part))
                        .collect(),
                )),
            ),
            ("name", fastnbt::Value::String("Recruit".into())),
        ]))
        .ok()?;
        let mut grave = Self {
            id,
            actor_uuid: blob(&new_actor_uuid()),
            player_uuid: blob(&uuid),
            owner: name,
            dimension: dimension.to_owned(),
            position,
            body_position: position,
            yaw,
            created_at: now_millis(),
            recorded: false,
            profile: blob(&profile),
            pending: true,
            present: true,
            original: items.clone(),
            items,
            kept_equipment: Vec::new(),
            overflow: Vec::new(),
            next_page: 0,
            pages: Vec::new(),
        };
        grave.append_overflow(overflow)?;
        Some(grave)
    }

    pub fn player(
        id: i64,
        dimension: &str,
        player: &Player<'_>,
        uuid: [u8; 16],
        position: [f64; 3],
        profile: Vec<u8>,
        items: Vec<SavedStack>,
    ) -> Self {
        Self {
            id,
            actor_uuid: blob(&new_actor_uuid()),
            player_uuid: blob(&uuid),
            owner: player.name().to_owned(),
            dimension: dimension.to_owned(),
            position,
            body_position: position,
            yaw: player.position().yaw,
            created_at: now_millis(),
            recorded: settings().history_days != 0,
            profile: blob(&profile),
            pending: true,
            present: true,
            original: items.clone(),
            items,
            kept_equipment: Vec::new(),
            overflow: Vec::new(),
            next_page: 0,
            pages: Vec::new(),
        }
    }

    pub fn uuid(&self) -> Option<[u8; 16]> {
        unblob(&self.actor_uuid).try_into().ok()
    }

    pub fn owner_uuid(&self) -> Option<[u8; 16]> {
        Some(
            <[i8; 16]>::try_from(&self.player_uuid[..])
                .ok()?
                .map(i8::cast_unsigned),
        )
    }

    pub fn owns(&self, uuid: &[u8; 16]) -> bool {
        self.owner_uuid().as_ref() == Some(uuid)
    }

    pub fn profile(&self) -> Vec<u8> {
        unblob(&self.profile)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.pages.is_empty() && self.overflow.is_empty()
    }

    pub fn is_recorded(&self, now: i64) -> bool {
        self.recorded && settings().keeps_history_at(self.created_at, now)
    }

    pub fn prune_history(&mut self, now: i64) {
        if !self.is_recorded(now) {
            self.recorded = false;
            if !self.present {
                // The carrier still needs its immutable equipment while the body exists.
                self.original.clear();
                self.kept_equipment.clear();
                self.profile = ByteArray::new(Vec::new());
            }
        }
    }

    /// Debit one host-sized batch, keeping overflow page slot numbers stable.
    pub fn take_expiry_drops(&mut self) -> Vec<Vec<u8>> {
        let mut stacks = Vec::new();
        self.items.retain(|stack| {
            if stacks.len() == MAX_BLOCK_BREAK_DROPS {
                return true;
            }
            stacks.push(stack.bytes());
            false
        });
        self.overflow.retain(|stack| {
            if stacks.len() == MAX_BLOCK_BREAK_DROPS {
                return true;
            }
            if !stack.is_empty() {
                stacks.push(unblob(stack));
            }
            false
        });
        for stack in self.pages.iter_mut().flat_map(|page| &mut page.slots) {
            if stacks.len() == MAX_BLOCK_BREAK_DROPS {
                break;
            }
            if !stack.is_empty() {
                stacks.push(unblob(stack));
                *stack = blob(&[]);
            }
        }
        self.pages
            .retain(|page| page.slots.iter().any(|slot| !slot.is_empty()));
        stacks
    }

    pub fn finish_spill(&mut self, position: [f64; 3]) {
        self.items.clear();
        self.pages.clear();
        self.overflow.clear();
        self.present = false;
        self.pending = false;
        self.body_position = position;
    }

    pub fn migrate_overflow(&mut self) -> Option<()> {
        if self.overflow.is_empty() {
            return Some(());
        }
        let old = std::mem::take(&mut self.overflow);
        self.append_overflow(old)
    }

    /// Reserve enough page ids to put every failed drop back without overflowing.
    pub fn can_restore_spill(&self) -> bool {
        let count = self
            .pages
            .iter()
            .map(|page| page.slots.len())
            .sum::<usize>();
        i32::try_from(count.div_ceil(PAGE_SLOTS))
            .ok()
            .and_then(|pages| self.next_page.checked_add(pages))
            .is_some()
    }

    pub fn append_overflow(&mut self, stacks: Vec<ByteArray>) -> Option<()> {
        // Existing pages can be open elsewhere. Only new pages receive new stacks.
        for slots in stacks.chunks(PAGE_SLOTS) {
            self.next_page = self.next_page.checked_add(1)?;
            self.pages.push(OverflowPage {
                id: self.next_page,
                slots: slots.to_vec(),
            });
        }
        Some(())
    }

    pub fn save_page(&mut self, page: i32, mut slots: Vec<ByteArray>) -> Option<()> {
        let index = self.pages.iter().position(|current| current.id == page)?;
        slots.truncate(
            slots
                .iter()
                .rposition(|stack| !stack.is_empty())
                .map_or(0, |index| index + 1),
        );
        if slots.is_empty() {
            self.pages.remove(index);
        } else {
            self.pages[index].slots = slots;
        }
        Some(())
    }
}

fn encoded_len(value: &impl Serialize) -> usize {
    fastnbt::to_bytes(value).map_or(0, |bytes| bytes.len())
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Archive {
    pub next_id: i64,
    pub deaths: Vec<Grave>,
}

impl Archive {
    /// Publish a tombstone before spawning anything. A restarted server cannot recover
    /// a claimed grave, even if its old carrier still exists on disk.
    /// Chunk saves are independent: a crash before the spawned entities persist can
    /// lose the claimed items. Older hosts return None and retain the legacy spill path.
    pub fn claim_spill(
        &mut self,
        id: i64,
        position: [f64; 3],
        commit: impl FnOnce(&Self) -> Option<bool>,
    ) -> bool {
        let Some(grave) = self.get_mut(id).filter(|grave| grave.present) else {
            return false;
        };
        grave.finish_spill(position);
        commit(self).unwrap_or(true)
    }

    /// Forgets finished records that left the history, then the oldest finished history while
    /// the archive is over `budget` bytes. Records with items to recover always stay. Returns
    /// how many history records were dropped for space.
    // shortcut: one saved key holds every death, where Java keeps a file per death, so the
    // oldest history goes once the key fills up.
    pub fn compact(&mut self, now: i64, budget: usize) -> usize {
        let finished = |grave: &Grave| !grave.present && grave.is_empty();
        self.deaths
            .retain(|grave| !finished(grave) || grave.is_recorded(now));
        let mut total = encoded_len(self);
        let mut dropped = 0;
        // Oldest first: ids only grow.
        self.deaths.retain(|grave| {
            if total <= budget || !finished(grave) {
                return true;
            }
            total = total.saturating_sub(encoded_len(grave));
            dropped += 1;
            false
        });
        dropped
    }

    pub fn get(&self, id: i64) -> Option<&Grave> {
        let index = self
            .deaths
            .binary_search_by_key(&id, |grave| grave.id)
            .ok()?;
        Some(&self.deaths[index])
    }

    pub fn get_mut(&mut self, id: i64) -> Option<&mut Grave> {
        let index = self
            .deaths
            .binary_search_by_key(&id, |grave| grave.id)
            .ok()?;
        Some(&mut self.deaths[index])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Archive {
        let item = SavedStack::new(0, &[1, 2]);
        Archive {
            next_id: 1,
            deaths: vec![Grave {
                id: 1,
                actor_uuid: blob(&[1; 16]),
                player_uuid: blob(&[2; 16]),
                owner: "player".into(),
                dimension: "minecraft:overworld".into(),
                position: [0.0; 3],
                body_position: [0.0; 3],
                yaw: 0.0,
                created_at: 0,
                recorded: true,
                profile: blob(&[]),
                pending: true,
                present: true,
                items: vec![item.clone()],
                original: vec![item],
                kept_equipment: Vec::new(),
                overflow: vec![blob(&[3])],
                next_page: 1,
                pages: vec![OverflowPage {
                    id: 1,
                    slots: vec![blob(&[4])],
                }],
            }],
        }
    }

    #[test]
    fn spill_claim_persists_an_unrecoverable_record_before_drops() {
        let mut archive = fixture();
        let mut persisted = None;
        assert!(archive.claim_spill(1, [1.0; 3], |claimed| {
            persisted = Some(fastnbt::to_bytes(claimed).unwrap());
            Some(true)
        }));
        let mut saved: Archive = fastnbt::from_bytes(&persisted.unwrap()).unwrap();
        let grave = saved.get(1).unwrap();
        assert!(grave.is_empty());
        assert!(!grave.present);
        assert!(!grave.pending);
        assert_eq!(grave.body_position, [1.0; 3]);
        assert_eq!(grave.original[0].bytes(), vec![1, 2]);
        assert!(!saved.claim_spill(1, [1.0; 3], |_| panic!("must not replay a claim")));
    }

    #[test]
    fn expiry_preserves_unpublished_page_slots_and_history() {
        let mut current = fixture();
        let grave = current.get_mut(1).unwrap();
        // Consume one ordinary stack and one legacy stack, then 62 slots
        // over two valid pages. The last page has a surviving side slot.
        grave.pages[0].slots = vec![blob(&[4]); PAGE_SLOTS];
        let mut slots = vec![blob(&[5]); 17];
        slots.push(blob(&[]));
        slots.push(blob(&[6]));
        grave.pages.push(OverflowPage { id: 2, slots });

        let batch = grave.take_expiry_drops();
        assert_eq!(batch.len(), MAX_BLOCK_BREAK_DROPS);
        assert_eq!(batch[0], [1, 2]);
        assert_eq!(batch[1], [3]);
        assert_eq!(batch[2..47], vec![vec![4]; PAGE_SLOTS]);
        assert_eq!(batch[47..], vec![vec![5]; 17]);
        assert!(grave.present);
        assert_eq!(grave.pages.len(), 1);
        assert_eq!(grave.pages[0].id, 2);
        assert_eq!(grave.pages[0].slots.len(), 19);
        assert_eq!(unblob(&grave.pages[0].slots[18]), [6]);

        assert_eq!(grave.take_expiry_drops(), [vec![6]]);
        assert!(grave.is_empty());
        grave.finish_spill([1.0; 3]);
        assert!(!grave.present);
        assert!(!grave.pending);
        assert_eq!(grave.original[0].bytes(), [1, 2]);
    }

    #[test]
    fn compaction_keeps_recoverable_records_and_drops_oldest_history_first() {
        let mut archive = fixture();
        let template = archive.deaths[0].clone();
        archive.deaths.clear();
        for id in 1..=4 {
            let mut grave = template.clone();
            grave.id = id;
            // 1 and 3 are spent history, 2 still holds items, 4 left the history.
            if id != 2 {
                grave.present = false;
                grave.items.clear();
                grave.pages.clear();
                grave.overflow.clear();
            }
            grave.recorded = id != 4;
            archive.deaths.push(grave);
        }
        let ids = |archive: &Archive| {
            archive
                .deaths
                .iter()
                .map(|grave| grave.id)
                .collect::<Vec<_>>()
        };

        assert_eq!(archive.compact(0, usize::MAX), 0);
        assert_eq!(ids(&archive), [1, 2, 3]);

        let full = encoded_len(&archive);
        assert_eq!(archive.compact(0, full - 1), 1);
        assert_eq!(ids(&archive), [2, 3]);

        assert_eq!(archive.compact(0, 0), 1);
        assert_eq!(ids(&archive), [2]);
    }

    #[test]
    fn failed_claim_blocks_drops_but_old_host_allows_legacy_spill() {
        let mut archive = fixture();
        let durable = fastnbt::to_bytes(&archive).unwrap();
        assert!(!archive.claim_spill(1, [1.0; 3], |_| Some(false)));
        // The caller discards the attempted replacement on failure.
        let mut reloaded: Archive = fastnbt::from_bytes(&durable).unwrap();
        assert!(reloaded.get(1).unwrap().present);
        assert!(!reloaded.get(1).unwrap().is_empty());
        assert!(reloaded.claim_spill(1, [1.0; 3], |_| None));
    }
}
