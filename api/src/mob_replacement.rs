//! Durable replacement of a loaded native mob by a registered mob.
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

impl Spawn<'_> {
    fn raw(&self) -> abi::JournaledMobSpawn {
        abi::JournaledMobSpawn {
            uuid: self.uuid,
            kind: crate::s(self.kind),
            position: abi::Vec3(self.position),
            state: abi::Str::new(self.state),
            name: crate::s(self.name.unwrap_or_default()),
        }
    }
}

fn raw_archive(edit: ArchiveEdit<'_>) -> abi::OutputArchiveEdit {
    abi::OutputArchiveEdit {
        key: edit.key.0,
        expected_present: edit.expected.is_some(),
        expected: abi::Str::new(edit.expected.unwrap_or_default()),
        replacement: abi::Str::new(edit.replacement),
    }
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
        payment: Option<(Entity<'_>, &mut Stack<'_>, StackEdit<'_>, u32)>,
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        self.replace_root(
            world,
            source,
            source_snapshot,
            spawn,
            release_job_site,
            payment,
            archive,
        )
    }

    /// Compare and replace an unmounted vanilla villager or iron golem.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_root(
        self,
        world: World<'_>,
        source: Entity<'_>,
        source_snapshot: &[u8],
        spawn: Spawn<'_>,
        release_job_site: bool,
        payment: Option<(Entity<'_>, &mut Stack<'_>, StackEdit<'_>, u32)>,
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        let spawn = spawn.raw();
        let (player, hand, expected, replacement, additional_debit) = payment.map_or(
            (
                std::ptr::null(),
                std::ptr::null_mut(),
                abi::Str::EMPTY,
                abi::Str::EMPTY,
                0,
            ),
            |(player, hand, edit, additional_debit)| {
                (
                    player.raw(),
                    hand.raw(),
                    abi::Str::new(edit.expected),
                    abi::Str::new(edit.replacement),
                    additional_debit,
                )
            },
        );
        let archive = archive.map(raw_archive);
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
                additional_debit,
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
        let archive = archive.map(raw_archive);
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
    /// Journal payment, merchant stock and publication. When a source is
    /// supplied it is retired with its exact snapshot in the same decision.
    #[allow(clippy::too_many_arguments)]
    pub fn purchase(
        self,
        ctx: &crate::interaction::UseMob<'_>,
        stock: crate::native_entity::PayloadEdit<'_>,
        payment: StackEdit<'_>,
        additional_debit: u32,
        source: Option<(Entity<'_>, &[u8])>,
        spawn: Spawn<'_>,
        release_job_site: bool,
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        let spawn = spawn.raw();
        let archive = archive.map(raw_archive);
        let (player, hand, merchant) = ctx.transaction_handles();
        let (source, snapshot) = source
            .map_or((std::ptr::null(), abi::Str::EMPTY), |(source, bytes)| {
                (source.raw(), abi::Str::new(bytes))
            });
        let stock = abi::ActorPayloadEdit {
            expected: abi::Str::new(stock.expected),
            replacement: abi::Str::new(stock.replacement),
        };
        let payment = abi::ActorPayloadEdit {
            expected: abi::Str::new(payment.expected),
            replacement: abi::Str::new(payment.replacement),
        };
        // SAFETY: the entity callback and every descriptor remain borrowed here.
        unsafe {
            (self.0.purchase)(
                player,
                hand,
                merchant,
                &raw const stock,
                &raw const payment,
                additional_debit,
                source,
                snapshot,
                &raw const spawn,
                release_job_site,
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}
