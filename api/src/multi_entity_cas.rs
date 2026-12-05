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

/// An exact preimage from `World::entity_snapshot` and its full replacement.
pub struct Participant<'a> {
    pub position: abi::Pos,
    pub expected: &'a EntitySnapshot,
    pub replacement: &'a [u8],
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
