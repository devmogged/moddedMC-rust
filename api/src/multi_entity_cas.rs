//! Durable exact comparison of multiple loaded content block entities.

use crate::{
    InterfaceUnavailable, abi,
    content::{EntitySnapshot, World},
    require_interface,
};

#[derive(Clone, Copy)]
pub struct MultiEntityCas(&'static abi::MultiEntityCasV1);

#[derive(Clone, Copy)]
pub struct MultiEntityArchiveCas(&'static abi::MultiEntityCasV1Archive);

#[derive(Clone, Copy)]
pub struct MultiEntityPlayerCas(&'static abi::MultiEntityCasV2);

#[derive(Clone, Copy)]
pub struct MultiCellPlayerPlacement(&'static abi::MultiEntityCasV2Placement);

#[derive(Clone, Copy)]
pub struct MultiCellPlayerReplacement(&'static abi::MultiEntityCasV2Replacement);

pub fn require_player() -> Result<MultiEntityPlayerCas, InterfaceUnavailable> {
    // SAFETY: this is the complete published v2 table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 2) }.map(MultiEntityPlayerCas)
}

pub fn require_player_placement() -> Result<MultiCellPlayerPlacement, InterfaceUnavailable> {
    // SAFETY: request the complete append-only placement table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 2) }.map(MultiCellPlayerPlacement)
}

pub fn require_player_replacement() -> Result<MultiCellPlayerReplacement, InterfaceUnavailable> {
    // SAFETY: request the complete append-only replacement table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 2) }.map(MultiCellPlayerReplacement)
}

impl MultiCellPlayerPlacement {
    /// Place a complete plan into loaded replaceable cells and commit exact slot and archive changes.
    /// The caller chooses the target cells and owns all gameplay checks and item accounting.
    pub fn place(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        if cells
            .iter()
            .any(|cell| cell.incarnation != 0 || cell.expected.is_some())
        {
            return false;
        }
        compare_player_states(self.0.place_player, world, player, slots, cells, archive)
    }
}

impl MultiCellPlayerReplacement {
    /// Replace existing custom blocks and their block entities with one exact journal decision.
    /// The caller supplies complete block-entity preimages and owns the item accounting.
    pub fn replace(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        if cells.iter().any(|cell| {
            cell.incarnation == 0 || cell.expected.is_none() || cell.state == cell.replacement_state
        }) {
            return false;
        }
        compare_player_states(self.0.replace_player, world, player, slots, cells, archive)
    }
}

fn compare_player_states(
    compare: abi::PlayerCellStateCompare,
    world: World<'_>,
    player: crate::entities::Entity<'_>,
    slots: &[crate::player_transactions::SlotEdit<'_>],
    cells: &[crate::block_output::CellEdit<'_>],
    archive: Option<crate::block_output::ArchiveEdit<'_>>,
) -> bool {
    if !(1..=41).contains(&slots.len())
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
    {
        return false;
    }
    let slots = slots
        .iter()
        .map(|slot| abi::PlayerSlotEdit {
            slot: slot.slot,
            expected: abi::Str::new(slot.expected),
            replacement: abi::Str::new(slot.replacement),
        })
        .collect::<Vec<_>>();
    let cells = cells
        .iter()
        .map(|cell| abi::OutputCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
        })
        .collect::<Vec<_>>();
    let archive = archive.map(|archive| abi::OutputArchiveEdit {
        key: archive.key.0,
        expected_present: archive.expected.is_some(),
        expected: abi::Str::new(archive.expected.unwrap_or_default()),
        replacement: abi::Str::new(archive.replacement),
    });
    // SAFETY: the world, player and all descriptors are borrowed for the synchronous call.
    unsafe {
        compare(
            world.raw(),
            player.raw(),
            slots.as_ptr(),
            slots.len(),
            cells.as_ptr(),
            cells.len(),
            archive
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
        )
    }
}

impl MultiEntityPlayerCas {
    /// Journal exact physical player slots (including equipment), loaded cells
    /// and an optional persisted archive. The cursor and selection are unchanged.
    pub fn compare_player(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        participants: &[Participant<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        if !(1..=41).contains(&slots.len()) {
            return false;
        }
        let Some(edits) = encode_participants(participants) else {
            return false;
        };
        let slots = slots
            .iter()
            .map(|slot| abi::PlayerSlotEdit {
                slot: slot.slot,
                expected: abi::Str::new(slot.expected),
                replacement: abi::Str::new(slot.replacement),
            })
            .collect::<Vec<_>>();
        let archive = archive.map(|archive| abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        });
        // SAFETY: all handles, arrays and bytes are borrowed for this call.
        unsafe {
            (self.0.compare_player)(
                world.raw(),
                player.raw(),
                slots.as_ptr(),
                slots.len(),
                edits.as_ptr(),
                edits.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

/// An exact preimage from `World::entity_snapshot` and its full replacement.
pub struct Participant<'a> {
    pub position: abi::Pos,
    pub expected: &'a EntitySnapshot,
    pub replacement: &'a [u8],
}

/// An exact cell snapshot from the named dimension, with its full replacement.
pub struct DimensionParticipant<'a> {
    pub expected: &'a crate::content::loaded_worlds::ScopedEntitySnapshot,
    pub replacement: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct DimensionCas(&'static abi::DimensionEntityCasV1);

pub fn require_dimensions() -> Result<DimensionCas, InterfaceUnavailable> {
    // SAFETY: the complete v1 table is required.
    unsafe { require_interface(abi::DIMENSION_ENTITY_CAS, 1) }.map(DimensionCas)
}

impl DimensionCas {
    /// Commit content cell edits across loaded dimensions of one save.
    pub fn compare(self, anchor: World<'_>, participants: &[DimensionParticipant<'_>]) -> bool {
        self.compare_inner(anchor, std::ptr::null(), &[], participants)
    }

    /// Also commit exact local player slots in that same decision.
    pub fn compare_player(
        self,
        anchor: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        participants: &[DimensionParticipant<'_>],
    ) -> bool {
        if !(1..=41).contains(&slots.len()) {
            return false;
        }
        self.compare_inner(anchor, player.raw(), slots, participants)
    }

    fn compare_inner(
        self,
        anchor: World<'_>,
        player: abi::EntityRef,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        participants: &[DimensionParticipant<'_>],
    ) -> bool {
        if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants.len()) {
            return false;
        }
        let cells = participants
            .iter()
            .map(|p| abi::DimensionEntityEdit {
                dimension: abi::Str::from(p.expected.dimension()),
                cell: abi::ContentEntityEdit {
                    position: p.expected.position(),
                    state: p.expected.entity().state,
                    incarnation: p.expected.entity().incarnation,
                    expected: abi::Str::new(&p.expected.entity().nbt),
                    replacement: abi::Str::new(p.replacement),
                },
            })
            .collect::<Vec<_>>();
        let slots = slots
            .iter()
            .map(|slot| abi::PlayerSlotEdit {
                slot: slot.slot,
                expected: abi::Str::new(slot.expected),
                replacement: abi::Str::new(slot.replacement),
            })
            .collect::<Vec<_>>();
        // SAFETY: all descriptors, handles and slices are borrowed inline.
        unsafe {
            (self.0.compare)(
                anchor.raw(),
                player,
                slots.as_ptr(),
                slots.len(),
                cells.as_ptr(),
                cells.len(),
            )
        }
    }
}

pub fn require() -> Result<MultiEntityCas, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:multi_entity_cas v1.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 1) }.map(MultiEntityCas)
}

impl MultiEntityCas {
    /// Compare every participant and commit all replacements together.
    /// The caller owns resource accounting inside the opaque NBT.
    pub fn compare(self, world: World<'_>, participants: &[Participant<'_>]) -> bool {
        let Some(edits) = encode_participants(participants) else {
            return false;
        };
        // SAFETY: the world, edits and their NBT borrows live for this synchronous call.
        unsafe { (self.0.compare)(world.raw(), edits.as_ptr(), edits.len()) }
    }
}

pub fn require_archive() -> Result<MultiEntityArchiveCas, InterfaceUnavailable> {
    // SAFETY: the full appended table is required, including compare_archive.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 1) }.map(MultiEntityArchiveCas)
}

impl MultiEntityArchiveCas {
    /// Atomically settle loaded cells and a registered archive. Unchanged cells
    /// are read-only guards; the archive replacement must differ.
    pub fn compare_archive(
        self,
        world: World<'_>,
        participants: &[Participant<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Some(edits) = encode_participants(participants) else {
            return false;
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: all descriptors and their borrows live for the synchronous call.
        unsafe {
            (self.0.compare_archive)(world.raw(), edits.as_ptr(), edits.len(), &raw const archive)
        }
    }
}

fn encode_participants(participants: &[Participant<'_>]) -> Option<Vec<abi::ContentEntityEdit>> {
    if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants.len()) {
        return None;
    }
    Some(
        participants
            .iter()
            .map(|participant| abi::ContentEntityEdit {
                position: participant.position,
                state: participant.expected.state,
                incarnation: participant.expected.incarnation,
                expected: abi::Str::new(&participant.expected.nbt),
                replacement: abi::Str::new(participant.replacement),
            })
            .collect(),
    )
}
