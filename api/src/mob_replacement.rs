//! Durable replacement of a loaded villager by a registered mob.
use crate::{
    InterfaceUnavailable, abi, block_output::ArchiveEdit, content::World, entities::Entity,
    interaction::Stack, player_transactions::StackEdit,
};

#[derive(Clone, Copy)]
pub struct MobReplacement(&'static abi::MobReplacementV1);

pub struct Spawn<'a> {
    pub uuid: [u8; 16],
    pub kind: &'a str,
    pub position: [f64; 3],
    pub state: &'a [u8],
    pub name: Option<&'a str>,
}

pub fn require() -> Result<MobReplacement, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { crate::require_interface(abi::MOB_REPLACEMENT, 1) }.map(MobReplacement)
}

impl MobReplacement {
    /// Commit the exact root snapshot, private output mob, optional block-use
    /// payment and optional save archive in one journal decision. The host
    /// publishes the new mob asynchronously with the supplied UUID.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_villager(
        self,
        world: World<'_>,
        source: Entity<'_>,
        source_snapshot: &[u8],
        spawn: Spawn<'_>,
        release_job_site: bool,
        payment: Option<(Entity<'_>, &mut Stack<'_>, StackEdit<'_>)>,
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        let spawn = abi::JournaledMobSpawn {
            uuid: spawn.uuid,
            kind: crate::s(spawn.kind),
            position: abi::Vec3(spawn.position),
            state: abi::Str::new(spawn.state),
            name: crate::s(spawn.name.unwrap_or_default()),
        };
        let (player, hand, expected, replacement) = payment.map_or(
            (
                std::ptr::null(),
                std::ptr::null_mut(),
                abi::Str::EMPTY,
                abi::Str::EMPTY,
            ),
            |(player, hand, edit)| {
                (
                    player.raw(),
                    hand.raw(),
                    abi::Str::new(edit.expected),
                    abi::Str::new(edit.replacement),
                )
            },
        );
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: the handles, descriptors and byte slices live through the call.
        unsafe {
            (self.0.replace)(
                world.raw(),
                source.raw(),
                abi::Str::new(source_snapshot),
                &raw const spawn,
                release_job_site,
                player,
                hand,
                expected,
                replacement,
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
    /// Replace a registered root with its saved native villager and publish its
    /// other belongings as drops. The old UUID must currently be absent.
    pub fn restore_villager(
        self,
        world: World<'_>,
        source: Entity<'_>,
        expected: &[u8],
        saved_villager: &[u8],
        drops: &[&[u8]],
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        if drops.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        let drops: Vec<_> = drops.iter().map(|stack| abi::Str::new(stack)).collect();
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: all handles, descriptors and byte slices live through this call.
        unsafe {
            (self.0.restore)(
                world.raw(),
                source.raw(),
                abi::Str::new(expected),
                abi::Str::new(saved_villager),
                drops.as_ptr(),
                drops.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}
