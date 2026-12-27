//! Using a mod's items on blocks: the use context, the held stack and item cooldowns.

use std::marker::PhantomData;
use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
    entities::Entity, guard,
};

pub use abi::MAX_STACK_DATA;

/// Require the maximum opaque bytes and serialized NBT needed by a mod's stacks.
pub fn require_stack_data_capacity(
    mod_bytes: usize,
    saved_stack_bytes: usize,
) -> Result<(), InterfaceUnavailable> {
    // SAFETY: this is the complete named capacity table.
    let limits: &abi::StackDataCapacityV1 =
        unsafe { crate::require_interface(abi::STACK_DATA_CAPACITY, 1) }?;
    if limits.mod_bytes < mod_bytes || limits.saved_stack_bytes < saved_stack_bytes {
        return Err(InterfaceUnavailable {
            name: abi::STACK_DATA_CAPACITY,
            version: 1,
        });
    }
    Ok(())
}

/// Synchronous native food consumption (without consuming a held item).
#[derive(Clone, Copy)]
pub struct PlayerFood(&'static abi::PlayerFoodV1);

pub fn require_player_food() -> Result<PlayerFood, InterfaceUnavailable> {
    // SAFETY: require the whole published table.
    unsafe { crate::require_interface(abi::PLAYER_FOOD, 1) }.map(PlayerFood)
}

#[derive(Clone, Copy)]
pub struct ConsumableFinish(&'static abi::PlayerFoodV2);

pub fn require_consumable_finish() -> Result<ConsumableFinish, InterfaceUnavailable> {
    // SAFETY: the extended table preserves the PlayerFoodV1 prefix.
    unsafe { crate::require_interface(abi::PLAYER_FOOD, 1) }.map(ConsumableFinish)
}

impl ConsumableFinish {
    /// Apply native consumable effects to a living entity without touching its hands.
    /// The caller owns the supplied item, its debit, and the returned remainder.
    pub fn finish(self, entity: Entity<'_>, stack: &[u8]) -> Option<Vec<u8>> {
        let mut remainder = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut remainder).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the entity, stack and sink are borrowed during this call.
        unsafe { (self.0.finish_consumable)(entity.raw(), abi::Str::new(stack), sink) }
            .then_some(remainder)
    }
}

#[derive(Clone, Copy)]
pub struct DurablePotion(&'static abi::PlayerFoodV4);

pub fn require_durable_potion() -> Result<DurablePotion, InterfaceUnavailable> {
    // SAFETY: this is the published player food v4 table.
    unsafe { crate::require_interface(abi::PLAYER_FOOD, 4) }.map(DurablePotion)
}

impl DurablePotion {
    /// Commit a vanilla potion's health and effect state with the caller's inventory replacement.
    pub fn finish(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        potion: &[u8],
        creative: bool,
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the handles, stack and archive are borrowed for the call.
        unsafe {
            (self.0.finish_potion_archive)(
                world.raw(),
                entity.raw(),
                abi::Str::new(potion),
                creative,
                &raw const archive,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct FoodArchive(&'static abi::PlayerFoodV3);

pub fn require_food_archive() -> Result<FoodArchive, InterfaceUnavailable> {
    // SAFETY: this is the complete named food V3 table.
    unsafe { crate::require_interface(abi::PLAYER_FOOD, 1) }.map(FoodArchive)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoodArchiveResult {
    Applied,
    Rejected,
    Unsupported,
    SaveFailed,
}

impl FoodArchive {
    /// The planner receives the exact native remainder. It returns the new
    /// archive and true to route the remainder to the player's inventory
    /// with overflow. The planner must leave live state and the archive untouched.
    pub fn finish<F: FnMut(&[u8]) -> Option<(Vec<u8>, bool)>>(
        self,
        world: World<'_>,
        player: Entity<'_>,
        food: &[u8],
        key: crate::saved_data::Key,
        expected: &[u8],
        mut plan: F,
    ) -> FoodArchiveResult {
        unsafe extern "C" fn call<F: FnMut(&[u8]) -> Option<(Vec<u8>, bool)>>(
            ctx: *mut std::ffi::c_void,
            remainder: abi::Str,
            out: abi::Sink,
        ) -> i32 {
            guard("food archive planner", 0, || {
                // SAFETY: ctx is the planner, and remainder is valid for this call.
                let (plan, remainder) = unsafe { (&mut *ctx.cast::<F>(), remainder.bytes()) };
                let Some((archive, give)) = plan(remainder) else {
                    return 0;
                };
                // SAFETY: the new archive is live through this synchronous put.
                unsafe { (out.put)(out.ctx, 0, abi::Str::new(&archive)) };
                if give { 2 } else { 1 }
            })
        }
        // SAFETY: all handles, byte slices and the plan live for this call.
        let result = unsafe {
            (self.0.finish_archive)(
                world.raw(),
                player.raw(),
                abi::Str::new(food),
                key.0,
                abi::Str::new(expected),
                (&raw mut plan).cast(),
                call::<F>,
            )
        };
        match result {
            1 => FoodArchiveResult::Applied,
            0 => FoodArchiveResult::Rejected,
            -1 => FoodArchiveResult::Unsupported,
            _ => FoodArchiveResult::SaveFailed,
        }
    }
}

#[derive(Clone, Copy)]
pub struct DurableConsumable(&'static abi::PlayerFoodV5);

pub struct ConsumableUse {
    pub ticks: u32,
    pub remainder: Vec<u8>,
}

pub fn require_durable_consumable() -> Result<DurableConsumable, InterfaceUnavailable> {
    // SAFETY: require the complete player food v5 table.
    unsafe { crate::require_interface(abi::PLAYER_FOOD, 5) }.map(DurableConsumable)
}

impl DurableConsumable {
    pub fn describe(self, stack: &[u8]) -> Option<ConsumableUse> {
        let mut ticks = 0;
        let mut remainder = Vec::new();
        let out = abi::Sink {
            ctx: (&raw mut remainder).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the stack, duration output and sink are borrowed for the call.
        unsafe { (self.0.describe_consumable)(abi::Str::new(stack), &raw mut ticks, out) }
            .then_some(ConsumableUse { ticks, remainder })
    }

    /// Commit a detached consumable with the caller's exact archive debit and remainder.
    pub fn finish(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        stack: &[u8],
        creative: bool,
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: all handles and buffers are borrowed for this call.
        unsafe {
            (self.0.finish_consumable_archive)(
                world.raw(),
                entity.raw(),
                abi::Str::new(stack),
                creative,
                &raw const archive,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct PlacedConsumable(&'static abi::PlacedConsumableV1);

#[derive(Clone, Copy)]
pub struct PlacedConsumableCells(&'static abi::PlacedConsumableV2);

#[derive(Clone, Copy)]
pub struct PlacedConsumableArchiveCells(&'static abi::PlacedConsumableV3);

pub fn require_placed_consumable_archive_cells()
-> Result<PlacedConsumableArchiveCells, InterfaceUnavailable> {
    // SAFETY: this is the complete v3 table.
    unsafe { crate::require_interface(abi::PLACED_CONSUMABLE, 3) }.map(PlacedConsumableArchiveCells)
}

impl PlacedConsumableArchiveCells {
    /// In the owning mod's world tick, consume a single detached item from an
    /// existing owned archive. Supply all loaded source cells with their full
    /// native preimages; the replacements must match those preimages exactly.
    /// The archive accounts for the debit and any native remainder, except
    /// when the food fallback returns a remainder to a real player.
    pub fn finish(
        self,
        world: World<'_>,
        target: Entity<'_>,
        stack: &[u8],
        cells: &[crate::multi_entity_cas::Participant<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
        return_food_container: bool,
    ) -> bool {
        let Some(cells) = crate::multi_entity_cas::encode_participants(cells) else {
            return false;
        };
        let Some(expected) = archive.expected else {
            return false;
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: true,
            expected: abi::Str::new(expected),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: all handles, descriptors and their buffers are borrowed through return.
        unsafe {
            (self.0.finish_archive_cells)(
                world.raw(),
                target.raw(),
                abi::Str::new(stack),
                cells.as_ptr(),
                cells.len(),
                &raw const archive,
                return_food_container,
            )
        }
    }
}

pub fn require_placed_consumable_cells() -> Result<PlacedConsumableCells, InterfaceUnavailable> {
    // SAFETY: this is the complete v2 table.
    unsafe { crate::require_interface(abi::PLACED_CONSUMABLE, 2) }.map(PlacedConsumableCells)
}

impl PlacedConsumableCells {
    /// Consume a single detached item for a live target in this world's tick.
    /// Debit the source and account for its remainder in the replacements.
    /// The food fallback gives a remainder to a player only.
    pub fn finish(
        self,
        world: World<'_>,
        target: Entity<'_>,
        stack: &[u8],
        cells: &[crate::multi_entity_cas::Participant<'_>],
        return_food_container: bool,
    ) -> bool {
        let Some(cells) = crate::multi_entity_cas::encode_participants(cells) else {
            return false;
        };
        // SAFETY: all handles, descriptors and their buffers are borrowed through return.
        unsafe {
            (self.0.finish_cells)(
                world.raw(),
                target.raw(),
                abi::Str::new(stack),
                cells.as_ptr(),
                cells.len(),
                return_food_container,
            )
        }
    }
}

pub fn require_placed_consumable() -> Result<PlacedConsumable, InterfaceUnavailable> {
    // SAFETY: this is the complete placed consumable v1 table.
    unsafe { crate::require_interface(abi::PLACED_CONSUMABLE, 1) }.map(PlacedConsumable)
}

impl PlacedConsumable {
    /// Finish one detached consumable in the current world tick.
    /// The replacement must account for the debit and native remainder.
    pub fn finish(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &[u8],
        source: crate::multi_entity_cas::Participant<'_>,
    ) -> bool {
        let edit = abi::ContentEntityEdit {
            position: source.position,
            state: source.expected.state,
            incarnation: source.expected.incarnation,
            expected: abi::Str::new(&source.expected.nbt),
            replacement: abi::Str::new(source.replacement),
        };
        // SAFETY: the world, player, stack and exact cell edit are borrowed for the call.
        unsafe {
            (self.0.finish)(
                world.raw(),
                player.raw(),
                abi::Str::new(stack),
                &raw const edit,
            )
        }
    }
}

impl PlayerFood {
    /// False leaves hunger, saturation and statistics unchanged. Native creative
    /// food acceptance applies. The caller owns block state and game-event policy.
    pub fn eat(
        self,
        player: Entity<'_>,
        nutrition: u8,
        saturation_modifier: f32,
        always_edible: bool,
        custom_stat: Option<&str>,
    ) -> bool {
        // SAFETY: player and stat are borrowed during this synchronous call.
        unsafe {
            (self.0.eat)(
                player.raw(),
                nutrition,
                saturation_modifier,
                always_edible,
                abi::Str::new(custom_stat.unwrap_or("").as_bytes()),
            )
        }
    }
}

/// Direct point exchange with the player's live experience balance.
#[derive(Clone, Copy)]
pub struct PlayerExperience(&'static abi::PlayerExperienceV1);

pub fn require_player_experience() -> Result<PlayerExperience, InterfaceUnavailable> {
    // SAFETY: require the entire published v1 table.
    unsafe { crate::require_interface(abi::PLAYER_EXPERIENCE, 1) }.map(PlayerExperience)
}

/// Optional append-only point transaction extension.
#[derive(Clone, Copy)]
pub struct PlayerExperienceTransaction(&'static abi::PlayerExperienceV2);

pub fn require_player_experience_transaction()
-> Result<PlayerExperienceTransaction, InterfaceUnavailable> {
    // SAFETY: require the full extended table, whose v1 prefix is unchanged.
    unsafe { crate::require_interface(abi::PLAYER_EXPERIENCE, 1) }.map(PlayerExperienceTransaction)
}

impl PlayerExperienceTransaction {
    /// Apply an exact point change only if the supplied second participant
    /// commits. Live atomicity only; independent files still need a journal.
    /// The callback must not call player experience operations or block on
    /// locks that another experience writer may hold.
    pub fn compare_with<F: FnOnce() -> bool>(
        self,
        player: &crate::Player<'_>,
        expected: i32,
        delta: i32,
        commit: F,
    ) -> bool {
        if expected < 0 || delta == 0 {
            return false;
        }
        unsafe extern "C" fn run<F: FnOnce() -> bool>(ctx: *mut std::ffi::c_void) -> bool {
            guard("experience transaction", false, || {
                // SAFETY: the host invokes the borrowed callback synchronously.
                unsafe { &mut *ctx.cast::<Option<F>>() }
                    .take()
                    .is_some_and(|f| f())
            })
        }
        let mut callback = Some(commit);
        // SAFETY: player and callback are valid for this synchronous call.
        unsafe {
            (self.0.compare_with)(
                player.raw,
                expected,
                delta,
                (&raw mut callback).cast(),
                run::<F>,
            )
        }
    }
}

impl PlayerExperience {
    pub fn balance(self, player: &crate::Player<'_>) -> Option<i32> {
        // SAFETY: the player is borrowed for the synchronous call.
        let balance = unsafe { (self.0.balance)(player.raw) };
        (balance >= 0).then_some(balance)
    }

    /// Exact signed point change; no automatic Mending or creative exemption.
    /// This is a live player-only CAS, not a durable multi-participant transaction.
    pub fn compare(self, player: &crate::Player<'_>, expected: i32, delta: i32) -> bool {
        if expected < 0 {
            return false;
        }
        // SAFETY: the player is borrowed for the synchronous call.
        unsafe { (self.0.compare)(player.raw, expected, delta) }
    }
}

/// A synchronous award with repeated equipped-item Mending before point credit.
#[derive(Clone, Copy)]
pub struct PlayerExperienceAward(&'static abi::PlayerExperienceV4);

pub fn require_player_experience_award() -> Result<PlayerExperienceAward, InterfaceUnavailable> {
    // SAFETY: the complete appended table is required before accessing award.
    unsafe { crate::require_interface(abi::PLAYER_EXPERIENCE, 1) }.map(PlayerExperienceAward)
}

impl PlayerExperienceAward {
    /// Repair randomly selected damaged Mending equipment at two durability
    /// per point (floor rounding, at least one point per repair), then credit
    /// any remainder directly. Zero is a no-op. False leaves live state and
    /// any staged block-use hand replacement unchanged.
    pub fn award(self, player: &crate::Player<'_>, points: i32) -> bool {
        if points < 0 {
            return false;
        }
        // SAFETY: the player is borrowed for this synchronous call.
        unsafe { (self.0.award)(player.raw, points) }
    }
}

#[derive(Clone, Copy)]
pub struct PlayerStackData(&'static abi::PlayerStackDataV1);

pub fn require_player_stack_data() -> Result<PlayerStackData, InterfaceUnavailable> {
    // SAFETY: this is the published table for player_stack_data v1.
    unsafe { crate::require_interface(abi::PLAYER_STACK_DATA, 1) }.map(PlayerStackData)
}

/// `PlayerStackData` plus a level cost taken in the same step.
#[derive(Clone, Copy)]
pub struct PlayerStackDataDebit(&'static abi::PlayerStackDataV2);

/// Fails on hosts without the debit, so a mod never gives a paid action away.
pub fn require_player_stack_data_debit() -> Result<PlayerStackDataDebit, InterfaceUnavailable> {
    // SAFETY: v2 starts with the v1 table, and the whole v2 table is required.
    unsafe { crate::require_interface(abi::PLAYER_STACK_DATA, 1) }.map(PlayerStackDataDebit)
}

impl PlayerStackDataDebit {
    /// `PlayerStackData::replace_lodestone` that also takes `levels` once. False means the
    /// stack and the player's levels are both unchanged.
    pub fn replace_lodestone_debit(
        self,
        player: &crate::Player<'_>,
        item: &str,
        expected: &[u8],
        new: &[u8],
        target: Option<(&str, Pos)>,
        levels: u8,
    ) -> bool {
        if expected.is_empty() || expected.len() > MAX_STACK_DATA || new.len() > MAX_STACK_DATA {
            return false;
        }
        let (dimension, pos) = target.unwrap_or(("", Pos::default()));
        // SAFETY: player and slices are borrowed during the call.
        unsafe {
            (self.0.compare_lodestone_debit)(
                player.raw,
                crate::s(item),
                abi::Str::new(expected),
                abi::Str::new(new),
                crate::s(dimension),
                pos,
                levels,
            )
        }
    }
}

impl PlayerStackData {
    /// Update a persistent compass target alongside its state, or clear the target with None.
    pub fn replace_lodestone(
        self,
        player: &crate::Player<'_>,
        item: &str,
        expected: &[u8],
        new: &[u8],
        target: Option<(&str, Pos)>,
    ) -> bool {
        if expected.is_empty() || expected.len() > MAX_STACK_DATA || new.len() > MAX_STACK_DATA {
            return false;
        }
        let (dimension, pos) = target.unwrap_or(("", Pos::default()));
        // SAFETY: player and slices are borrowed during the call.
        unsafe {
            (self.0.compare_lodestone)(
                player.raw,
                crate::s(item),
                abi::Str::new(expected),
                abi::Str::new(new),
                crate::s(dimension),
                pos,
            )
        }
    }

    pub fn contains(self, player: &crate::Player<'_>, item: &str, expected: &[u8]) -> bool {
        self.compare(player, item, expected, None)
    }

    pub fn replace(
        self,
        player: &crate::Player<'_>,
        item: &str,
        expected: &[u8],
        new: &[u8],
    ) -> bool {
        self.compare(player, item, expected, Some(new))
    }

    fn compare(
        self,
        player: &crate::Player<'_>,
        item: &str,
        expected: &[u8],
        new: Option<&[u8]>,
    ) -> bool {
        if expected.is_empty()
            || expected.len() > MAX_STACK_DATA
            || new.is_some_and(|v| v.len() > MAX_STACK_DATA)
        {
            return false;
        }
        // SAFETY: player and slices are borrowed during the call.
        unsafe {
            (self.0.compare)(
                player.raw,
                crate::s(item),
                abi::Str::new(expected),
                abi::Str::new(new.unwrap_or_default()),
                new.is_some(),
            )
        }
    }
}

/// An opt-in stock-client held-use pose. This does not change native gameplay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimedUsePose {
    Eat,
    Bow,
}

#[derive(Clone, Copy)]
pub struct TimedUseAnimations(&'static abi::TimedUseAnimationV1);

pub fn require_timed_use_animation() -> Result<TimedUseAnimations, InterfaceUnavailable> {
    // SAFETY: the full independently named table is validated before use.
    unsafe { crate::require_interface(abi::TIMED_USE_ANIMATION, 1) }.map(TimedUseAnimations)
}

impl TimedUseAnimations {
    /// Set the client presentation only for a staged item owned by this mod.
    /// The existing server use callback controls timing, custody and results.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        ticks: u16,
        pose: TimedUsePose,
    ) -> Result<(), RegistrationError> {
        let kind = match pose {
            TimedUsePose::Eat => abi::TIMED_USE_EAT,
            TimedUsePose::Bow => abi::TIMED_USE_BOW,
        };
        // SAFETY: the complete table is checked; registration and ID are borrowed.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, crate::s(item), ticks, kind)
        })
    }
}

#[derive(Clone, Copy)]
pub struct Interaction(InterfacePrefix<abi::InteractionV1>);

/// Vanilla `InteractionResult` for a use on a block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UseResult {
    /// Not handled: the server places the item's block, if it has one.
    Pass,
    Success,
    Consume,
    Fail,
    /// In a pre-use-on-block callback, skip block interaction and continue item use.
    /// In other callbacks this behaves as Pass.
    SkipBlockUse,
}

/// Vanilla `UseOnContext`, valid only during the callback.
pub struct UseOnBlock<'a> {
    pub world: World<'a>,
    /// The player, when the mod also required `moddedmc:entities`.
    pub player: Option<Entity<'a>>,
    pub stack: Stack<'a>,
    pub item: &'a str,
    pub position: Pos,
    /// Vanilla directions in order down, up, north, south, west, east.
    pub face: u8,
    pub hit: [f32; 3],
    pub sneaking: bool,
    pub creative: bool,
    raw_player: abi::EntityRef,
    api: InterfacePrefix<abi::InteractionV1>,
}

/// The player's held stack, valid only during the callback.
pub struct Stack<'a> {
    raw: abi::StackRef,
    api: InterfacePrefix<abi::InteractionV1>,
    scope: PhantomData<&'a mut ()>,
}

impl UseOnBlock<'_> {
    /// Place a hotbar block using this click and journal the accompanying hand edit.
    pub(crate) fn place_hotbar_item(
        &self,
        table: &abi::HotbarPlacementV1,
        input: &abi::HotbarPlacementEdit,
    ) -> bool {
        // SAFETY: the handles and descriptor are borrowed for this call.
        unsafe { (table.place)(self.raw_player, self.stack.raw, std::ptr::from_ref(input)) }
    }

    pub(crate) fn place_stored_item(
        &self,
        table: &abi::StoredItemPlacementV1,
        input: &abi::StoredItemPlacement,
    ) -> usize {
        // SAFETY: the hand, descriptor and slices are live for this call.
        unsafe { (table.place)(self.raw_player, self.stack.raw, std::ptr::from_ref(input)) }
    }

    pub(crate) fn insert_stored_item(
        &self,
        table: &abi::StoredItemPlacementV1,
        face: u8,
        expected: &[u8],
        edits: &[abi::StoredItemInsert],
    ) -> usize {
        // SAFETY: the click and all hand and slot images remain borrowed for this call.
        unsafe {
            (table.insert)(
                self.raw_player,
                self.stack.raw,
                face,
                abi::Str::new(expected),
                edits.as_ptr(),
                edits.len(),
            )
        }
    }
}

pub type Use = fn(&mut UseOnBlock<'_>) -> UseResult;

static TABLE: OnceLock<InterfacePrefix<abi::InteractionV1>> = OnceLock::new();
static USE: OnceLock<Use> = OnceLock::new();
static VANILLA_USE: OnceLock<Use> = OnceLock::new();
static PRE_USE: OnceLock<Use> = OnceLock::new();

pub fn require() -> Result<Interaction, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:interaction v1; appended fields are
    // read only after require_extension checks the size.
    let table =
        unsafe { InterfacePrefix::require(abi::INTERACTION, 1, abi::INTERACTION_V1_BASE_SIZE) }?;
    let _ = TABLE.set(table);
    Ok(Interaction(table))
}

/// Interaction functions added after the first ABI 1 release. Require the ones a mod uses in
/// `Mod::start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionExtension {
    /// Using content blocks, reading and writing the held stack, and giving players items.
    BlockUse,
    /// `Interaction::on_player_will_destroy`.
    PlayerWillDestroy,
    /// `Interaction::on_redstone`.
    Redstone,
    /// `Interaction::on_vanilla_use_on_block`.
    VanillaItemUse,
    /// `UseBlock::place_held_block`.
    PlaceHeldBlock,
    /// Normal item use, including completion and release for timed actions.
    ItemUse,
    /// `Interaction::on_use_mob`.
    MobUse,
    /// `Interaction::on_melee_damage`.
    MeleeDamage,
    ImmediateItemUse,
    PlayerPlaced,
    Exhaustion,
    HeldTracker,
    BrewedPotion,
    PreBlockUse,
    /// `Interaction::on_player_destroyed`.
    PlayerDestroyed,
    /// `Interaction::on_use_actor`.
    ActorUse,
    /// `Interaction::on_player_block_permission`.
    PlayerBlockPermission,
    /// `Interaction::on_bonemeal`.
    Bonemeal,
    /// Global player start-dig and direct attack observers.
    PreActions,
    HandBlockTransaction,
    HandBlockStateTransaction,
    HandEntityTransaction,
    HandArchiveTransaction,
    /// `Interaction::on_use_living`.
    LivingItemUse,
    BlockItemPlaced,
    /// Timed item use with elapsed ticks and per-tick callbacks.
    ItemUseStages,
    /// `Interaction::on_block_attack_start`.
    BlockAttackStart,
    /// `Interaction::on_pre_use_living`.
    PreLivingUse,
    PreUseRay,
    UseRayExchange,
    GlobalBlockPermission,
    ExplosionBlocks,
    ItemUseControl,
    RecipeTaken,
    ExplosionResistance,
    RecipePermission,
    RecipeDropped,
    CaptureMob,
    HeldBlockUse,
    HeldBlockUseTicks,
    EntityBlockPlacement,
    PlayerMinedLoot,
    CaptureTargetMob,
    RestoreHeldMob,
    BlockUseAllowed,
    /// `Interaction::on_player_melee_action`.
    PlayerMeleeAdmission,
}

pub type RecipeDroppedCallback = fn(World<'_>, Entity<'_>, Entity<'_>, &[u8]);
static RECIPE_DROPPED: OnceLock<RecipeDroppedCallback> = OnceLock::new();

unsafe extern "C" fn recipe_dropped(
    world: abi::WorldRef,
    player: abi::EntityRef,
    item: abi::EntityRef,
    result: abi::Str,
) {
    guard("recipe dropped", (), || {
        if let (Some(callback), Some(world), Some(player), Some(item)) = (
            RECIPE_DROPPED.get(),
            World::borrowed(world),
            Entity::borrowed(player),
            Entity::borrowed(item),
        ) {
            // SAFETY: the host borrows the exact result for this callback.
            callback(world, player, item, unsafe { result.bytes() });
        }
    });
}

pub type RecipePermissionCallback = fn(World<'_>, Entity<'_>, &[u8], &[u8]) -> bool;
static RECIPE_PERMISSION: OnceLock<RecipePermissionCallback> = OnceLock::new();

unsafe extern "C" fn recipe_permission(
    world: abi::WorldRef,
    player: abi::EntityRef,
    input: abi::Str,
    result: abi::Str,
) -> bool {
    guard("recipe permission", false, || {
        let (Some(callback), Some(world), Some(player)) = (
            RECIPE_PERMISSION.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) else {
            return false;
        };
        // SAFETY: the host borrows both saved stacks for this callback.
        callback(world, player, unsafe { input.bytes() }, unsafe {
            result.bytes()
        })
    })
}

pub type RecipeTakenCallback = fn(World<'_>, Entity<'_>, &[u8]);
static RECIPE_TAKEN: OnceLock<RecipeTakenCallback> = OnceLock::new();

unsafe extern "C" fn recipe_taken(world: abi::WorldRef, player: abi::EntityRef, stack: abi::Str) {
    guard("recipe taken", (), || {
        if let (Some(callback), Some(world), Some(player)) = (
            RECIPE_TAKEN.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) {
            // SAFETY: the host borrows the saved result for this callback.
            callback(world, player, unsafe { stack.bytes() });
        }
    });
}

pub type ExplosionResistanceCallback = fn(World<'_>) -> Vec<(Pos, f32)>;
static EXPLOSION_RESISTANCE: OnceLock<ExplosionResistanceCallback> = OnceLock::new();

unsafe extern "C" fn explosion_resistance(
    world: abi::WorldRef,
    ctx: *mut std::ffi::c_void,
    put: unsafe extern "C" fn(*mut std::ffi::c_void, Pos, f32),
) {
    guard("explosion resistance", (), || {
        if let (Some(callback), Some(world)) = (EXPLOSION_RESISTANCE.get(), World::borrowed(world))
        {
            for (position, resistance) in callback(world) {
                // SAFETY: the host's sink and context are borrowed for this call.
                unsafe { put(ctx, position, resistance) };
            }
        }
    });
}

/// Exact tool preimage and generated drops from a successful player break.
pub struct PlayerMinedLoot<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub position: Pos,
    pub state: u32,
    pub tool: &'a [u8],
    pub drops: &'a [&'a [u8]],
}

pub type PlayerMinedLootCallback = fn(&PlayerMinedLoot<'_>, &mut [u8]) -> bool;
static PLAYER_MINED_LOOT: OnceLock<PlayerMinedLootCallback> = OnceLock::new();

unsafe extern "C" fn player_mined_loot(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
    tool: abi::Str,
    drops: *const abi::Str,
    consumed: *mut u8,
    count: usize,
) -> bool {
    guard("player mined loot", false, || {
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            PLAYER_MINED_LOOT.get(),
        ) else {
            return false;
        };
        if count == 0 || drops.is_null() || consumed.is_null() {
            return false;
        }
        // SAFETY: all inputs are borrowed for this call and consumed is a disjoint output.
        let (tool, drops, consumed) = unsafe {
            (
                tool.bytes(),
                std::slice::from_raw_parts(drops, count),
                std::slice::from_raw_parts_mut(consumed, count),
            )
        };
        let saved: Vec<_> = drops
            .iter()
            .map(|drop| {
                // SAFETY: each saved stack is borrowed for the same call.
                unsafe { drop.bytes() }
            })
            .collect();
        callback(
            &PlayerMinedLoot {
                world,
                player,
                position,
                state,
                tool,
                drops: &saved,
            },
            consumed,
        )
    })
}

/// Read-only admission of a proposed non-player block placement.
pub type EntityBlockPlacementCallback = fn(World<'_>, Option<Entity<'_>>, Pos, u32) -> bool;
static ENTITY_BLOCK_PLACEMENT: OnceLock<EntityBlockPlacementCallback> = OnceLock::new();

unsafe extern "C" fn entity_block_placement(
    world: abi::WorldRef,
    source: abi::EntityRef,
    position: Pos,
    state: u32,
) -> bool {
    guard("entity block placement", false, || {
        World::borrowed(world)
            .zip(ENTITY_BLOCK_PLACEMENT.get())
            .is_some_and(|(world, callback)| {
                callback(world, Entity::borrowed(source), position, state)
            })
    })
}

/// Global player block permission, including creative operator status.
pub type GlobalBlockPermissionCallback = fn(&PlayerBlockPermission<'_>, bool) -> bool;
static GLOBAL_BLOCK_PERMISSION: OnceLock<GlobalBlockPermissionCallback> = OnceLock::new();

/// Read-only world and direct source, with a removal-only view of affected positions.
pub struct ExplosionBlocks<'a> {
    pub world: World<'a>,
    pub source: Option<Entity<'a>>,
    pub creative_operator: bool,
    positions: &'a [Pos],
    allowed: &'a mut [u8],
}

impl ExplosionBlocks<'_> {
    /// Remove positions for which the predicate returns false.
    pub fn retain(&mut self, mut predicate: impl FnMut(Pos) -> bool) {
        for (&position, allowed) in self.positions.iter().zip(self.allowed.iter_mut()) {
            if *allowed != 0 && !predicate(position) {
                *allowed = 0;
            }
        }
    }
}

pub type ExplosionBlocksCallback = fn(&mut ExplosionBlocks<'_>);
static EXPLOSION_BLOCKS: OnceLock<ExplosionBlocksCallback> = OnceLock::new();

unsafe extern "C" fn global_block_permission(
    context: *const abi::GlobalBlockPermissionContext,
) -> bool {
    guard("global block permission", false, || {
        // SAFETY: the host supplies the context for the duration of the callback.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        let (Some(callback), Some(world), Some(player)) = (
            GLOBAL_BLOCK_PERMISSION.get(),
            World::borrowed(context.world),
            Entity::borrowed(context.player),
        ) else {
            return false;
        };
        callback(
            &PlayerBlockPermission {
                world,
                player,
                position: context.position,
                state: context.state,
                action: if context.placing {
                    PlayerBlockAction::Place
                } else {
                    PlayerBlockAction::Destroy
                },
                creative: context.creative,
                sneaking: context.sneaking,
            },
            context.creative_operator,
        )
    })
}

unsafe extern "C" fn explosion_blocks(
    world: abi::WorldRef,
    source: abi::EntityRef,
    creative_operator: bool,
    positions: *const Pos,
    allowed: *mut u8,
    count: usize,
) -> bool {
    guard("explosion blocks", false, || {
        let (Some(callback), Some(world)) = (EXPLOSION_BLOCKS.get(), World::borrowed(world)) else {
            return false;
        };
        if count == 0 {
            return true;
        }
        if positions.is_null()
            || allowed.is_null()
            || count > isize::MAX as usize / size_of::<Pos>()
        {
            return false;
        }
        // SAFETY: the host supplies disjoint, valid arrays of count elements for this call.
        let (positions, allowed) = unsafe {
            (
                std::slice::from_raw_parts(positions, count),
                std::slice::from_raw_parts_mut(allowed, count),
            )
        };
        callback(&mut ExplosionBlocks {
            world,
            source: Entity::borrowed(source),
            creative_operator,
            positions,
            allowed,
        });
        true
    })
}

/// A synchronous, server-clipped use ray. End is the first outline hit or
/// the native reach endpoint. Block and face are meaningful only on a hit.
pub struct PreUseRay<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub stack_nbt: &'a [u8],
    pub eye: [f64; 3],
    pub end: [f64; 3],
    pub reach: f64,
    pub block: Option<(Pos, u8)>,
    pub main_hand: bool,
    pub sneaking: bool,
    pub may_build: bool,
}

#[derive(Clone, Copy)]
pub struct SecondaryBlockUse(&'static abi::SecondaryBlockUseV1);

pub fn require_secondary_block_use() -> Result<SecondaryBlockUse, InterfaceUnavailable> {
    // SAFETY: require the complete published table.
    unsafe { crate::require_interface(abi::SECONDARY_BLOCK_USE, 1) }.map(SecondaryBlockUse)
}

impl SecondaryBlockUse {
    /// Use the live hand at the center of an admitted nearby block, facing up.
    /// Returns true only when native dispatch consumed the action.
    pub fn use_at(self, ray: &PreUseRay<'_>, pos: Pos, expected: u32) -> bool {
        // SAFETY: the ray lends both handles for the duration of this callback.
        unsafe {
            (self.0.use_at)(
                ray.world.raw(),
                ray.player.raw(),
                pos,
                expected,
                ray.main_hand,
            )
        }
    }
}

/// Require authenticated growth and positioned drops before adopting this callback.
pub fn require_use_ray_growth() -> Result<(), InterfaceUnavailable> {
    if require()?
        .0
        .upto(std::mem::offset_of!(
            abi::InteractionV1,
            settle_growth_at_use_ray
        ))
        .is_none()
    {
        return Err(InterfaceUnavailable {
            name: abi::INTERACTION,
            version: 1,
        });
    }
    Ok(())
}

impl PreUseRay<'_> {
    /// Grow or duplicate the outline's exact cell. Survival pays one physical
    /// item, Creative retains it, and an optional output lands at the native
    /// contact point. The growth cue follows only a successful settlement.
    pub fn settle_growth(&self, state: u32, replacement_state: u32, output: Option<&[u8]>) -> bool {
        let Ok(interaction) = require() else {
            return false;
        };
        let Some(api) = interaction.0.upto(std::mem::offset_of!(
            abi::InteractionV1,
            settle_growth_at_use_ray
        )) else {
            return false;
        };
        let edit = abi::UseRayGrowth {
            state,
            replacement_state,
            expected_hand: abi::Str::new(self.stack_nbt),
            output: abi::Str::new(output.unwrap_or_default()),
        };
        // SAFETY: the native use callback lends both handles and exact expected bytes.
        unsafe {
            ((&raw const (*api).settle_growth_at_use_ray).read())(
                self.world.raw(),
                self.player.raw(),
                &raw const edit,
            )
        }
    }

    /// Exchange a single noncreative item for the result. Creative keeps the
    /// input. The target's state and access are checked before inventory edits.
    /// Overflow from a survival exchange is journaled with the hand debit.
    pub fn exchange(&self, target: Pos, expected_state: u32, output: &[u8]) -> bool {
        let Ok(interaction) = require() else {
            return false;
        };
        let Some(api) = interaction.0.upto(std::mem::offset_of!(
            abi::InteractionV1,
            exchange_at_use_ray
        )) else {
            return false;
        };
        // SAFETY: the handles and stack bytes are borrowed during this callback.
        unsafe {
            ((&raw const (*api).exchange_at_use_ray).read())(
                self.world.raw(),
                self.player.raw(),
                target,
                expected_state,
                self.main_hand,
                abi::Str::new(self.stack_nbt),
                abi::Str::new(output),
            )
        }
    }
}

pub type PreUseRayCallback = fn(&PreUseRay<'_>) -> bool;
static PRE_USE_RAY: OnceLock<PreUseRayCallback> = OnceLock::new();

unsafe extern "C" fn pre_use_ray(context: *const abi::PreUseRayContext) -> bool {
    guard("pre-use ray", false, || {
        // SAFETY: context and its borrowed fields live through this call.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        let (Some(callback), Some(world), Some(player)) = (
            PRE_USE_RAY.get(),
            World::borrowed(context.world),
            Entity::borrowed(context.player),
        ) else {
            return false;
        };
        callback(&PreUseRay {
            world,
            player,
            // SAFETY: borrowed canonical stack bytes are valid during dispatch.
            stack_nbt: unsafe { context.stack.bytes() },
            eye: context.eye,
            end: context.end,
            reach: context.reach,
            block: context.block_hit.then_some((context.block, context.face)),
            main_hand: context.main_hand,
            sneaking: context.sneaking,
            may_build: context.may_build,
        })
    })
}

/// The server-side start of a block attack, before native mining begins.
pub struct BlockAttackStart<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub position: Pos,
    pub state: u32,
    /// Vanilla directions: down, up, north, south, west, east.
    pub face: u8,
    /// Canonical saved main-hand stack NBT; empty for an empty hand.
    pub stack_nbt: &'a [u8],
    pub sneaking: bool,
}

pub type BlockAttackStartCallback = fn(&BlockAttackStart<'_>) -> bool;
static BLOCK_ATTACK_START: OnceLock<BlockAttackStartCallback> = OnceLock::new();

unsafe extern "C" fn block_attack_start(context: *const abi::BlockAttackStartContext) -> bool {
    guard("block attack start", false, || {
        // SAFETY: the host supplies a live context for the synchronous callback.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        let (Some(callback), Some(world), Some(player)) = (
            BLOCK_ATTACK_START.get(),
            World::borrowed(context.world),
            Entity::borrowed(context.player),
        ) else {
            return false;
        };
        // SAFETY: the host borrows the stack bytes for this synchronous callback.
        let stack_nbt = unsafe { context.stack.bytes() };
        callback(&BlockAttackStart {
            world,
            player,
            position: context.position,
            state: context.state,
            face: context.face,
            stack_nbt,
            sneaking: context.sneaking,
        })
    })
}

/// Called before vanilla block growth; a true result handles the application.
pub type BonemealCallback = fn(World<'_>, Option<Entity<'_>>, Pos, u32) -> bool;
static BONEMEAL: OnceLock<BonemealCallback> = OnceLock::new();

unsafe extern "C" fn bonemeal(
    world: abi::WorldRef,
    actor: abi::EntityRef,
    position: Pos,
    state: u32,
) -> bool {
    guard("bonemeal", false, || {
        let (Some(callback), Some(world)) = (BONEMEAL.get(), World::borrowed(world)) else {
            return false;
        };
        callback(world, Entity::borrowed(actor), position, state)
    })
}

/// Vanilla Item.use, with the held stack and the look reported by this action.
pub struct UseItem<'a> {
    pub world: World<'a>,
    pub player: Option<Entity<'a>>,
    pub stack: Stack<'a>,
    pub item: &'a str,
    pub yaw: f32,
    pub pitch: f32,
}

impl UseItem<'_> {
    /// Read the player's sneaking state during this item callback.
    pub fn sneaking(&self) -> bool {
        let Some(player) = self.player else {
            return false;
        };
        if self.stack.api.size
            < std::mem::offset_of!(abi::InteractionV1, player_sneaking) + size_of::<usize>()
        {
            return false;
        }
        // SAFETY: the checked callback borrows the player for this call.
        unsafe { ((&raw const (*self.stack.api.ptr).player_sneaking).read())(player.raw()) }
    }

    /// Start the cooldown for the held item.
    pub fn cooldown(&self, ticks: u32) {
        if let Some(player) = self.player {
            // SAFETY: both the player and item identifier are live for the call.
            unsafe {
                ((&raw const (*self.stack.api.ptr).cooldown).read())(
                    player.raw(),
                    crate::s(self.item),
                    ticks,
                );
            }
        }
    }
}

/// Called after a player successfully places a block owned by this mod.
pub type PlayerPlaced = fn(World<'_>, Entity<'_>, Pos, u32);
static PLAYER_PLACED: OnceLock<PlayerPlaced> = OnceLock::new();

/// A successfully placed content block item. The remaining stack is synced after this callback.
pub struct BlockItemPlaced<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub position: Pos,
    pub state: u32,
    pub stack: Stack<'a>,
    /// Saved NBT of the exact placing stack before decrement, including the last item.
    pub original: &'a [u8],
    pub main_hand: bool,
}

pub type BlockItemPlacedCallback = fn(&mut BlockItemPlaced<'_>);
static BLOCK_ITEM_PLACED: OnceLock<BlockItemPlacedCallback> = OnceLock::new();

/// The player action being authorized before any block or inventory mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerBlockAction {
    Place,
    Destroy,
}

/// A live, read-only permission decision for one of the mod's native blocks.
pub struct PlayerBlockPermission<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub position: Pos,
    pub state: u32,
    pub action: PlayerBlockAction,
    pub creative: bool,
    pub sneaking: bool,
}

pub type PlayerBlockPermissionCallback = fn(&PlayerBlockPermission<'_>) -> bool;
static PLAYER_BLOCK_PERMISSION: OnceLock<PlayerBlockPermissionCallback> = OnceLock::new();

/// Called before the server evaluates the player's mining tool.
pub type PreMine = fn(World<'_>, Entity<'_>, Pos, u32);
/// Called before the server evaluates the player's attack weapon.
pub type PreAttack = fn(World<'_>, Entity<'_>, Entity<'_>);

#[derive(Clone, Copy)]
pub enum PlayerMeleeKind<'a> {
    Attack { target: Entity<'a> },
    Swing { main_hand: bool },
}

/// Borrowed, read-only state just before a player's native attack or swing.
pub struct PlayerMeleeAction<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub kind: PlayerMeleeKind<'a>,
    pub attack_strength: f64,
    pub swing_progress: f32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum PlayerMeleeDecision {
    Vanilla = abi::player_melee_action::VANILLA,
    Suppress = abi::player_melee_action::SUPPRESS,
    RestartSwing = abi::player_melee_action::RESTART,
}

pub type PlayerMeleeCallback = fn(PlayerMeleeAction<'_>) -> PlayerMeleeDecision;
static PLAYER_MELEE: OnceLock<PlayerMeleeCallback> = OnceLock::new();

unsafe extern "C" fn player_melee_action(raw: *const abi::PlayerMeleeAction) -> u8 {
    let vanilla = PlayerMeleeDecision::Vanilla as u8;
    guard("player melee admission", vanilla, || {
        // SAFETY: the host lends this context for the synchronous callback.
        let Some(raw) = (unsafe { raw.as_ref() }) else {
            return vanilla;
        };
        let (Some(callback), Some(world), Some(player)) = (
            PLAYER_MELEE.get(),
            World::borrowed(raw.world),
            Entity::borrowed(raw.player),
        ) else {
            return vanilla;
        };
        let kind = if let Some(target) = Entity::borrowed(raw.target) {
            PlayerMeleeKind::Attack { target }
        } else {
            PlayerMeleeKind::Swing {
                main_hand: raw.main_hand,
            }
        };
        callback(PlayerMeleeAction {
            world,
            player,
            kind,
            attack_strength: raw.attack_strength,
            swing_progress: raw.swing_progress,
        }) as u8
    })
}
static PRE_MINE: OnceLock<PreMine> = OnceLock::new();
static PRE_ATTACK: OnceLock<PreAttack> = OnceLock::new();

unsafe extern "C" fn pre_mine(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
) {
    guard("pre mine", (), || {
        if let (Some(callback), Some(world), Some(player)) = (
            PRE_MINE.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) {
            callback(world, player, position, state);
        }
    });
}

unsafe extern "C" fn pre_attack(
    world: abi::WorldRef,
    player: abi::EntityRef,
    target: abi::EntityRef,
) {
    guard("pre attack", (), || {
        if let (Some(callback), Some(world), Some(player), Some(target)) = (
            PRE_ATTACK.get(),
            World::borrowed(world),
            Entity::borrowed(player),
            Entity::borrowed(target),
        ) {
            callback(world, player, target);
        }
    });
}

unsafe extern "C" fn player_block_permission(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
    placing: bool,
    creative: bool,
    sneaking: bool,
) -> bool {
    guard("player block permission", false, || {
        let (Some(callback), Some(world), Some(player)) = (
            PLAYER_BLOCK_PERMISSION.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) else {
            return false;
        };
        callback(&PlayerBlockPermission {
            world,
            player,
            position,
            state,
            action: if placing {
                PlayerBlockAction::Place
            } else {
                PlayerBlockAction::Destroy
            },
            creative,
            sneaking,
        })
    })
}

/// Observe a player taking a brewing stand bottle, with its item id and saved stack NBT.
pub type BrewedPotion = fn(World<'_>, Entity<'_>, &str, &[u8]);
static BREWED_POTION: OnceLock<BrewedPotion> = OnceLock::new();

unsafe extern "C" fn brewed_potion(
    world: abi::WorldRef,
    player: abi::EntityRef,
    item: abi::Str,
    stack: abi::Str,
) {
    guard("brewed potion", (), || {
        if let (Some(callback), Some(world), Some(player)) = (
            BREWED_POTION.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) {
            // SAFETY: both slices are borrowed from the host for this callback.
            callback(world, player, unsafe { item.str() }, unsafe {
                stack.bytes()
            });
        }
    });
}

unsafe extern "C" fn player_placed(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
) {
    guard("player placed block", (), || {
        if let (Some(callback), Some(world), Some(player)) = (
            PLAYER_PLACED.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) {
            callback(world, player, position, state);
        }
    });
}

unsafe extern "C" fn block_item_placed(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
    stack: abi::StackRef,
    original: abi::Str,
    main_hand: bool,
) {
    guard("block item placed", (), || {
        let (Some(&api), Some(callback), Some(world), Some(player)) = (
            TABLE.get(),
            BLOCK_ITEM_PLACED.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) else {
            return;
        };
        callback(&mut BlockItemPlaced {
            world,
            player,
            position,
            state,
            stack: Stack {
                raw: stack,
                api,
                scope: PhantomData,
            },
            // SAFETY: the original stack bytes are borrowed for this callback.
            original: unsafe { original.bytes() },
            main_hand,
        });
    });
}

pub type ItemUseCallback = fn(&mut UseItem<'_>) -> UseResult;
static ITEM_USE: OnceLock<ItemUseCallback> = OnceLock::new();

unsafe extern "C" fn use_item(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseItem,
) -> i32 {
    guard("item use", abi::USE_PASS, || {
        // SAFETY: the host borrows the context, player, world and stack for the call.
        let (Some(&api), Some(callback), Some(world), Some(context)) = (
            TABLE.get(),
            ITEM_USE.get(),
            World::borrowed(world),
            unsafe { context.as_ref() },
        ) else {
            return abi::USE_PASS;
        };
        let mut use_item = UseItem {
            world,
            player: Entity::borrowed(player),
            stack: Stack {
                raw: stack,
                api,
                scope: PhantomData,
            },
            // SAFETY: the item ID belongs to the borrowed context.
            item: unsafe { context.item.str() },
            yaw: context.yaw,
            pitch: context.pitch,
        };
        match callback(&mut use_item) {
            UseResult::Pass | UseResult::SkipBlockUse => abi::USE_PASS,
            UseResult::Success => abi::USE_SUCCESS,
            UseResult::Consume => abi::USE_CONSUME,
            UseResult::Fail => abi::USE_FAIL,
        }
    })
}

/// A player right-clicking an entity, valid only during the callback.
pub struct UseMob<'a> {
    pub world: World<'a>,
    pub player: Option<Entity<'a>>,
    /// The stack in the hand used, possibly empty.
    pub stack: Stack<'a>,
    pub mob: Option<Entity<'a>>,
    pub sneaking: bool,
    pub creative: bool,
    pub main_hand: bool,
    raw_player: abi::EntityRef,
    raw_mob: abi::EntityRef,
    api: InterfacePrefix<abi::InteractionV1>,
}

impl UseMob<'_> {
    /// The exact entity-relative hit and native torso yaw (where available) for this click.
    pub fn hit(&self) -> Option<abi::EntityUseHit> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::InteractionV1, entity_use_hit))?;
        let mut result = abi::EntityUseHit::default();
        // SAFETY: the target, hand and output are borrowed for this callback.
        unsafe {
            ((&raw const (*api).entity_use_hit).read())(
                self.raw_mob,
                self.stack.raw,
                &raw mut result,
            )
        }
        .then_some(result)
    }
}

/// Vanilla `Mob.mobInteract`; anything but `Pass` ends the click there.
pub type UseMobCallback = fn(&mut UseMob<'_>) -> UseResult;
static USE_MOB: OnceLock<UseMobCallback> = OnceLock::new();
static USE_ACTOR: OnceLock<UseMobCallback> = OnceLock::new();
static USE_LIVING: OnceLock<UseMobCallback> = OnceLock::new();
static PRE_USE_LIVING: OnceLock<UseMobCallback> = OnceLock::new();

unsafe extern "C" fn use_mob(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    mob: abi::EntityRef,
    context: *const abi::UseMob,
) -> i32 {
    dispatch_entity_use(&USE_MOB, world, player, stack, mob, context)
}

unsafe extern "C" fn use_actor(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    actor: abi::EntityRef,
    context: *const abi::UseMob,
) -> i32 {
    dispatch_entity_use(&USE_ACTOR, world, player, stack, actor, context)
}

unsafe extern "C" fn use_living(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    context: *const abi::UseMob,
) -> i32 {
    dispatch_entity_use(&USE_LIVING, world, player, stack, target, context)
}

unsafe extern "C" fn pre_use_living(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    context: *const abi::UseMob,
) -> i32 {
    dispatch_entity_use(&PRE_USE_LIVING, world, player, stack, target, context)
}

fn dispatch_entity_use(
    handler: &OnceLock<UseMobCallback>,
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    mob: abi::EntityRef,
    context: *const abi::UseMob,
) -> i32 {
    guard("use_mob", abi::USE_PASS, || {
        // SAFETY: the host passes a context that is live for this call.
        let (Some(&api), Some(callback), Some(world), Some(context)) =
            (TABLE.get(), handler.get(), World::borrowed(world), unsafe {
                context.as_ref()
            })
        else {
            return abi::USE_PASS;
        };
        let mut use_mob = UseMob {
            world,
            player: Entity::borrowed(player),
            stack: Stack {
                raw: stack,
                api,
                scope: PhantomData,
            },
            mob: Entity::borrowed(mob),
            sneaking: context.sneaking,
            creative: context.creative,
            main_hand: context.main_hand,
            raw_player: player,
            raw_mob: mob,
            api,
        };
        match callback(&mut use_mob) {
            UseResult::Pass | UseResult::SkipBlockUse => abi::USE_PASS,
            UseResult::Success => abi::USE_SUCCESS,
            UseResult::Consume => abi::USE_CONSUME,
            UseResult::Fail => abi::USE_FAIL,
        }
    })
}

unsafe extern "C" fn encode_capture(
    ctx: *mut std::ffi::c_void,
    record: abi::Str,
    out: abi::Sink,
) -> bool {
    guard("mob capture encoder", false, || {
        // SAFETY: the encoder and entity record are borrowed for this synchronous call.
        let encode = unsafe { &*ctx.cast::<fn(&[u8]) -> Option<Vec<u8>>>() };
        let Some(stack) = encode(unsafe { record.bytes() }) else {
            return false;
        };
        // SAFETY: the sink copies the stack synchronously.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&stack)) };
        true
    })
}

impl Interaction {
    /// Capture a mob reached by a server-validated targeting action.
    pub fn capture_target_mob(
        self,
        player: Entity<'_>,
        target: Entity<'_>,
        encode: fn(&[u8]) -> Option<Vec<u8>>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::InteractionV1, capture_target_mob))
        else {
            return false;
        };
        // SAFETY: both handles and the synchronous encoder are borrowed for this call.
        unsafe {
            ((&raw const (*api).capture_target_mob).read())(
                player.raw(),
                target.raw(),
                std::ptr::from_ref(&encode).cast_mut().cast(),
                encode_capture,
            )
        }
    }
}

fn with_capture_encoder<F: FnOnce(&[u8]) -> Option<Vec<u8>>>(
    encode: F,
    call: impl FnOnce(*mut std::ffi::c_void, abi::CaptureMobFn) -> bool,
) -> bool {
    unsafe extern "C" fn run<F: FnOnce(&[u8]) -> Option<Vec<u8>>>(
        ctx: *mut std::ffi::c_void,
        record: abi::Str,
        out: abi::Sink,
    ) -> bool {
        guard("mob capture encoder", false, || {
            // SAFETY: the callback slot and record are borrowed for this synchronous call.
            let (slot, record) = unsafe { (&mut *ctx.cast::<Option<F>>(), record.bytes()) };
            let Some(stack) = slot.take().and_then(|encode| encode(record)) else {
                return false;
            };
            // SAFETY: the sink copies the stack synchronously.
            unsafe { (out.put)(out.ctx, 0, abi::Str::new(&stack)) };
            true
        })
    }
    let mut slot = Some(encode);
    call((&raw mut slot).cast(), run::<F>)
}

#[test]
fn capture_encoder_uses_click_context_once_and_can_decline() {
    fn check(plan: impl FnOnce(&[u8]) -> Option<Vec<u8>>, expected: Option<&[u8]>) {
        let mut bytes = Vec::<u8>::new();
        let ok = with_capture_encoder(plan, |ctx, encode| {
            let mut sink = || abi::Sink {
                ctx: (&raw mut bytes).cast(),
                put: crate::content::bytes,
            };
            // SAFETY: the encoder, record and output buffer outlive both synchronous calls.
            unsafe {
                let accepted = encode(ctx, abi::Str::new(b"mob"), sink());
                assert!(!encode(ctx, abi::Str::new(b"mob"), sink()));
                accepted
            }
        });
        assert_eq!(ok, expected.is_some());
        assert_eq!(bytes, expected.unwrap_or_default());
    }
    let mut item = b"named:".to_vec();
    check(
        |record| {
            item.extend_from_slice(record);
            Some(item)
        },
        Some(b"named:mob"),
    );
    check(|_| None, None);
}

#[derive(Clone, Copy)]
pub struct MobContainers {
    base: &'static abi::MobContainersV1,
    release: abi::MobContainerReleaseFn,
}

/// The hand that released the mob, for effects after the transaction.
pub struct MobRelease {
    pub main_hand: bool,
}

pub fn require_mob_containers() -> Result<MobContainers, InterfaceUnavailable> {
    // SAFETY: request the complete v1 table.
    let base = unsafe { crate::require_interface::<abi::MobContainersV1>(abi::MOB_CONTAINERS, 1) }?;
    Ok(MobContainers {
        base,
        release: base.release,
    })
}

/// Same interface, but uses a journaled single-use release in all game modes:
/// one existing saved actor, its original UUID, and exactly one cleared container.
/// Older hosts without the optional tail report an unavailable interface.
pub fn require_single_use_mob_containers() -> Result<MobContainers, InterfaceUnavailable> {
    // SAFETY: require_interface checks the full extended size before exposing the tail.
    let extended = unsafe {
        crate::require_interface::<abi::MobContainersV1SingleUse>(abi::MOB_CONTAINERS, 1)
    }?;
    Ok(MobContainers {
        base: &extended.base,
        release: extended.release_single_use,
    })
}

impl MobContainers {
    /// Consume one container in the clicked hand, including in Creative.
    /// Only transform the checkpointed root and click-local data into one filled
    /// stack. Do not call the host from inside the encoder. Returning None declines
    /// capture without touching the mob or inventory.
    pub fn capture(
        self,
        ctx: &mut UseMob<'_>,
        encode: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
    ) -> bool {
        with_capture_encoder(encode, |data, callback| {
            // SAFETY: the callback and all handles remain live until capture returns.
            unsafe {
                (self.base.capture)(ctx.raw_player, ctx.stack.raw, ctx.raw_mob, data, callback)
            }
        })
    }

    /// Publish a mob using the release policy selected at interface acquisition.
    /// The default permits empty data for fresh vanilla mobs and renewable Creative copies.
    /// The single-use policy requires a saved mob and transforms the held item in every mode.
    pub fn release(
        self,
        ctx: &mut UseOnBlock<'_>,
        kind: &str,
        saved: &[u8],
        at: [f64; 3],
        empty_container: &[u8],
    ) -> Option<MobRelease> {
        self.release_hand(ctx.raw_player, &ctx.stack, kind, saved, at, empty_container)
    }

    /// Same transaction as release, from ordinary item use (no clicked block).
    /// The host still checks the physical hand and destination, including collisions.
    pub fn release_in_air(
        self,
        ctx: &mut UseItem<'_>,
        kind: &str,
        saved: &[u8],
        at: [f64; 3],
        empty_container: &[u8],
    ) -> Option<MobRelease> {
        self.release_hand(
            ctx.player?.raw(),
            &ctx.stack,
            kind,
            saved,
            at,
            empty_container,
        )
    }

    fn release_hand(
        self,
        player: abi::EntityRef,
        stack: &Stack<'_>,
        kind: &str,
        saved: &[u8],
        at: [f64; 3],
        empty_container: &[u8],
    ) -> Option<MobRelease> {
        // SAFETY: both entry points borrow the player and the matching live hand
        // for the call. The host copies the mob record and empty stack synchronously.
        let hand = unsafe {
            (self.release)(
                player,
                stack.raw,
                crate::s(kind),
                abi::Str::new(saved),
                abi::Vec3(at),
                abi::Str::new(empty_container),
            )
        };
        matches!(hand, 0 | 1).then_some(MobRelease {
            main_hand: hand == 1,
        })
    }
}

#[derive(Clone, Copy)]
pub struct ArmorStandChestSwap(InterfacePrefix<abi::ArmorStandChestSwapV1>);

pub fn require_armor_stand_chest_swap() -> Result<ArmorStandChestSwap, InterfaceUnavailable> {
    // SAFETY: the fixed v1 interface has a size word and one function.
    unsafe {
        InterfacePrefix::require(
            abi::ARMOR_STAND_CHEST_SWAP,
            1,
            size_of::<abi::ArmorStandChestSwapV1>(),
        )
    }
    .map(ArmorStandChestSwap)
}

impl ArmorStandChestSwap {
    /// Exchange the exact physical chest stacks without reconstructing either.
    /// Empty bytes mean the empty slot. The actual clicked native stand, both
    /// empty live hands, non-crouching player, owner scope and durable record
    /// must still match. This released opt-in interaction does not remove
    /// enchantments or use ordinary Binding removal rules.
    pub fn swap(self, ctx: &UseMob<'_>, expected_player: &[u8], expected_stand: &[u8]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ArmorStandChestSwapV1, swap))
        else {
            return false;
        };
        // SAFETY: these handles and exact borrowed NBT images belong to this callback.
        unsafe {
            ((&raw const (*api).swap).read())(
                ctx.raw_player,
                ctx.stack.raw,
                ctx.raw_mob,
                abi::Str::new(expected_player),
                abi::Str::new(expected_stand),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct MobHandTransaction(InterfacePrefix<abi::MobHandTransactionV1>);

/// Exact native equipment to settle with a clicked mob's saved state.
pub struct MobHandEquipmentEdit<'a> {
    pub main_hand: bool,
    pub suppress_drop: bool,
    pub stack: crate::player_transactions::StackEdit<'a>,
}

pub fn require_mob_hand_transaction() -> Result<MobHandTransaction, InterfaceUnavailable> {
    // SAFETY: the original v1 table ends immediately before compare_entity.
    unsafe {
        InterfacePrefix::require(
            abi::MOB_HAND_TRANSACTION,
            1,
            std::mem::offset_of!(abi::MobHandTransactionV1, compare_entity),
        )
    }
    .map(MobHandTransaction)
}

impl MobHandTransaction {
    /// Require the appended actor and native equipment operation at startup.
    pub fn require_entity_edits(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::MobHandTransactionV1,
                compare_entity
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::MOB_HAND_TRANSACTION,
                version: 1,
            })
    }

    /// Checkpoint the physical player hand and target payload. For registered
    /// mobs, optionally change native equipment and return one stack to the
    /// player. For native actors, both the hand and payload must change.
    pub fn compare_entity(
        self,
        ctx: &UseMob<'_>,
        hand: crate::player_transactions::StackEdit<'_>,
        payload: crate::native_entity::PayloadEdit<'_>,
        credit: Option<&[u8]>,
        equipment: Option<MobHandEquipmentEdit<'_>>,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::MobHandTransactionV1,
            compare_entity
        )) else {
            return false;
        };
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(payload.expected),
            replacement: abi::Str::new(payload.replacement),
        };
        let equipment = equipment.map(|edit| abi::MobHandEquipmentEdit {
            hand: u8::from(!edit.main_hand),
            suppress_drop: edit.suppress_drop,
            expected: abi::Str::new(edit.stack.expected),
            replacement: abi::Str::new(edit.stack.replacement),
        });
        // SAFETY: the field is size checked and all inputs are callback scoped.
        unsafe {
            ((&raw const (*api).compare_entity).read())(
                ctx.raw_player,
                ctx.stack.raw,
                ctx.raw_mob,
                abi::Str::new(hand.expected),
                abi::Str::new(hand.replacement),
                &raw const payload,
                abi::Str::new(credit.unwrap_or_default()),
                equipment
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }

    /// Commit the clicked mob's exact state and held stack. Return an optional
    /// saved stack to the player's inventory, dropping any overflow durably.
    /// The hand may be an unchanged guard. The caller accounts for all items.
    pub fn compare(
        self,
        ctx: &UseMob<'_>,
        hand: crate::player_transactions::StackEdit<'_>,
        payload: crate::native_entity::PayloadEdit<'_>,
        credit: Option<&[u8]>,
        additional_debit: u32,
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(payload.expected),
            replacement: abi::Str::new(payload.replacement),
        };
        // SAFETY: all handles, descriptors and bytes are borrowed for the callback.
        unsafe {
            ((&raw const (*self.0.ptr).compare).read())(
                ctx.raw_player,
                ctx.stack.raw,
                ctx.raw_mob,
                abi::Str::new(hand.expected),
                abi::Str::new(hand.replacement),
                abi::Str::new(credit.unwrap_or_default()),
                &raw const payload,
                additional_debit,
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

impl UseMob<'_> {
    /// Atomically replace the clicked root mob with one item made from its checkpointed record.
    /// Uses the empty clicked main hand first, then the first empty main inventory slot.
    /// The encoder must only transform the borrowed bytes. False leaves both participants intact.
    pub fn capture_to_inventory(&mut self, encode: fn(&[u8]) -> Option<Vec<u8>>) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::InteractionV1, capture_mob))
        else {
            return false;
        };
        // SAFETY: the active callback owns the handles and the encoder lives until return.
        unsafe {
            ((&raw const (*api).capture_mob).read())(
                self.raw_player,
                self.stack.raw,
                self.raw_mob,
                std::ptr::from_ref(&encode).cast_mut().cast(),
                encode_capture,
            )
        }
    }

    /// Atomically exchange the actual held stack and clicked actor payload or mod mob state.
    /// Both replacements must change. Empty stack bytes represent an empty hand.
    /// The mod plans item conservation; do not separately write either participant.
    pub fn compare_hand_entity(
        &self,
        expected_hand: &[u8],
        replacement_hand: &[u8],
        expected_payload: &[u8],
        replacement_payload: &[u8],
    ) -> bool {
        if self.api.size
            < std::mem::offset_of!(abi::InteractionV1, compare_hand_entity) + size_of::<usize>()
        {
            return false;
        }
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(expected_payload),
            replacement: abi::Str::new(replacement_payload),
        };
        // SAFETY: the appended field is size checked and the handles and bytes are borrowed.
        unsafe {
            ((&raw const (*self.api.ptr).compare_hand_entity).read())(
                self.raw_player,
                self.stack.raw,
                self.raw_mob,
                abi::Str::new(expected_hand),
                abi::Str::new(replacement_hand),
                &raw const payload,
            )
        }
    }

    pub(crate) const fn transaction_handles(
        &self,
    ) -> (abi::EntityRef, abi::StackRef, abi::EntityRef) {
        (self.raw_player, self.stack.raw, self.raw_mob)
    }

    /// Add a cooldown to the held item, using its registered ID.
    pub fn cooldown(&self, item: &str, ticks: u32) {
        // SAFETY: the player is live and the ID is borrowed for this call.
        unsafe {
            ((&raw const (*self.api.ptr).cooldown).read())(self.raw_player, crate::s(item), ticks)
        }
    }

    /// Vanilla `Inventory.placeItemBackInInventory` with a saved stack; what doesn't fit drops.
    pub fn give(&self, stack: &[u8]) -> bool {
        // SAFETY: the player is live for this callback and the bytes are borrowed for the call.
        unsafe { ((&raw const (*self.api.ptr).give).read())(self.raw_player, abi::Str::new(stack)) }
    }
}

/// Vanilla `getSignal` (or `getDirectSignal` when `direct`) for one of the mod's blocks.
pub struct RedstoneQuery<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    /// Vanilla's direction argument, in order down, up, north, south, west, east.
    pub direction: u8,
    pub direct: bool,
}

pub type RedstoneSignalCallback = fn(&RedstoneQuery<'_>) -> u8;
/// `isSignalSource() && canConnectRedstone(direction)` for a state of the mod's blocks.
pub type RedstoneConnectsCallback = fn(state: u32, direction: u8) -> bool;
static REDSTONE: OnceLock<(RedstoneSignalCallback, RedstoneConnectsCallback)> = OnceLock::new();

unsafe extern "C" fn redstone_signal(
    world: abi::WorldRef,
    position: Pos,
    state: u32,
    direction: u8,
    direct: bool,
) -> u8 {
    guard("redstone signal", 0, || {
        let (Some((signal, _)), Some(world)) = (REDSTONE.get(), World::borrowed(world)) else {
            return 0;
        };
        signal(&RedstoneQuery {
            world,
            position,
            state,
            direction,
            direct,
        })
        .min(15)
    })
}

unsafe extern "C" fn redstone_connects(state: u32, direction: u8) -> bool {
    guard("redstone connects", false, || {
        REDSTONE
            .get()
            .is_some_and(|(_, connects)| connects(state, direction))
    })
}

/// The result of using a content block. `TryEmptyHand` from `useItemOn` runs `useWithoutItem`
/// next for the main hand, as vanilla `TRY_WITH_EMPTY_HAND` does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockUseResult {
    Pass,
    Success,
    Consume,
    Fail,
    TryEmptyHand,
}

/// Vanilla `useItemOn` (`with_item`) or `useWithoutItem` on one of the mod's blocks, valid only
/// during the callback.
pub struct UseBlock<'a> {
    pub world: World<'a>,
    pub player: Option<Entity<'a>>,
    /// The held stack for `useItemOn`, an empty one for `useWithoutItem`.
    pub stack: Stack<'a>,
    pub position: Pos,
    pub state: u32,
    /// Vanilla directions in order down, up, north, south, west, east.
    pub face: u8,
    pub hit: [f32; 3],
    pub sneaking: bool,
    pub creative: bool,
    pub main_hand: bool,
    pub with_item: bool,
    raw_player: abi::EntityRef,
    api: InterfacePrefix<abi::InteractionV1>,
}

pub type UseBlockCallback = fn(&mut UseBlock<'_>) -> BlockUseResult;

#[derive(Clone, Copy)]
pub struct HeldFacePattern(&'static abi::HeldFacePatternV1);

pub fn require_held_face_pattern() -> Result<HeldFacePattern, InterfaceUnavailable> {
    // SAFETY: v1 publishes this entire table.
    unsafe { crate::require_interface(abi::HELD_FACE_PATTERN, 1) }.map(HeldFacePattern)
}

impl HeldFacePattern {
    /// Replace a full face-aligned 3 by 3 plane centered on this real block use. Order is
    /// irrelevant: each position names its resulting state. All nine source states must be
    /// the same actual entityless clicked state and all destinations must belong to its owner.
    /// Success spends one unit of the original held stack unless the actor is in Creative.
    /// Refusal leaves both hand and world alone; it does not authorize a second operation.
    pub fn replace(self, event: &UseBlock<'_>, cells: [(Pos, u32); 9]) -> bool {
        if !event.with_item || event.player.is_none() {
            return false;
        }
        let cells = cells.map(|(position, state)| abi::FacePatternCell { position, state });
        // SAFETY: the active event and fixed-size array outlive the synchronous call.
        unsafe { (self.0.replace)(event.raw_player, event.stack.raw, &raw const cells) }
    }
}

#[derive(Clone, Copy)]
pub struct HeldMapWaypoint(&'static abi::HeldMapWaypointV1);

pub fn require_held_map_waypoint() -> Result<HeldMapWaypoint, InterfaceUnavailable> {
    // SAFETY: v1 publishes the complete typed waypoint table.
    unsafe { crate::require_interface(abi::HELD_MAP_WAYPOINT, 1) }.map(HeldMapWaypoint)
}

impl HeldMapWaypoint {
    /// Toggle the native map's shared marker keyed by the actual hit block.
    /// Draw on the map at an independent anchor, with the mod's own sprite.
    /// Never changes or consumes the map stack.
    pub fn toggle(self, event: &UseBlock<'_>, anchor: Pos, sprite: &str, caption: &str) -> bool {
        if !event.with_item || event.player.is_none() || event.sneaking {
            return false;
        }
        // SAFETY: the UseBlock callback owns the borrowed hand and both text views remain valid.
        unsafe {
            (self.0.toggle)(
                event.raw_player,
                event.stack.raw,
                anchor,
                abi::Str::new(sprite.as_bytes()),
                abi::Str::new(caption.as_bytes()),
            )
        }
    }
}

/// Current state of an existing marker's source when its target is sampled.
pub enum MapWaypointSourceView {
    Unavailable,
    Missing,
    Present { anchor: Pos, caption: String },
}

/// A read-only lookup of a mod's own loaded block used by a real map repaint.
pub trait MapWaypointSource {
    fn resolve(world: World<'_>, source: Pos) -> MapWaypointSourceView;
}

/// Opt the owner-local sprite into native source refresh. Older hosts can
/// still toggle markers; they leave existing captions and anchors untouched.
pub fn register_map_waypoint_source<S: MapWaypointSource>(
    registry: &mut crate::Registry<'_>,
    sprite: &str,
) -> Result<bool, crate::RegistrationError> {
    unsafe extern "C" fn dispatch<S: MapWaypointSource>(
        raw: abi::WorldRef,
        source: Pos,
        anchor_out: *mut Pos,
        caption_out: abi::Sink,
    ) -> u8 {
        use abi::map_waypoint_source::{MISSING, PRESENT, UNAVAILABLE};

        let Some(world) = World::borrowed(raw) else {
            return UNAVAILABLE;
        };
        let Ok(view) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| S::resolve(world, source)))
        else {
            return UNAVAILABLE;
        };
        match view {
            MapWaypointSourceView::Unavailable => UNAVAILABLE,
            MapWaypointSourceView::Missing => MISSING,
            MapWaypointSourceView::Present { anchor, caption } => {
                if caption.len() > 256 || anchor_out.is_null() {
                    return UNAVAILABLE;
                }
                // SAFETY: the host lends one output position and copies the caption now.
                unsafe {
                    *anchor_out = anchor;
                    (caption_out.put)(caption_out.ctx, 0, abi::Str::from(caption.as_str()));
                }
                PRESENT
            }
        }
    }

    // SAFETY: require_interface checks this complete optional suffix size.
    let Ok(table) = (unsafe {
        crate::require_interface::<abi::HeldMapWaypointV1SourceRefresh>(abi::HELD_MAP_WAYPOINT, 1)
    }) else {
        return Ok(false);
    };

    // SAFETY: the registry stages this callback for the owner of this module.
    crate::RegistrationError::from_code(unsafe {
        (table.register_source)(registry.reg, abi::Str::from(sprite), dispatch::<S>)
    })
    .map(|()| true)
}

#[derive(Clone, Copy)]
pub struct BlockReplacementSelection(&'static abi::BlockReplacementSelectionV1);

pub struct SelectedBlockReplacement {
    pub state: u32,
    pub entity: Option<Vec<u8>>,
    pub place_sound: String,
}

pub fn require_block_replacement_selection()
-> Result<BlockReplacementSelection, InterfaceUnavailable> {
    // SAFETY: this is the complete published selection table.
    unsafe { crate::require_interface(abi::BLOCK_REPLACEMENT_SELECTION, 1) }
        .map(BlockReplacementSelection)
}

impl BlockReplacementSelection {
    /// Select against the clicked cell or its face-adjacent cell while checking
    /// survival at the original click. Does not mutate blocks or inventory.
    pub fn select(
        self,
        event: &UseBlock<'_>,
        selector: Pos,
        absolute_hit: [f64; 3],
    ) -> Option<SelectedBlockReplacement> {
        if !event.with_item {
            return None;
        }
        let mut state = 0;
        let mut entity = Vec::new();
        let mut sound = Vec::new();
        // SAFETY: this callback owns the borrowed hand and both output sinks.
        let ok = unsafe {
            (self.0.select)(
                event.raw_player,
                event.stack.raw,
                selector,
                event.face,
                abi::Vec3(absolute_hit),
                &raw mut state,
                crate::content::sink(&mut entity),
                crate::content::sink(&mut sound),
            )
        };
        if !ok {
            return None;
        }
        Some(SelectedBlockReplacement {
            state,
            entity: (!entity.is_empty()).then_some(entity),
            place_sound: String::from_utf8(sound).ok()?,
        })
    }
}

/// State selection at a loaded explicit destination of a paid block use.
#[derive(Clone, Copy)]
pub struct BlockReplacementDestination(&'static abi::BlockReplacementSelectionV1Destination);

pub fn require_block_replacement_destination()
-> Result<BlockReplacementDestination, InterfaceUnavailable> {
    // SAFETY: lookup checks the complete append-only destination table.
    unsafe { crate::require_interface(abi::BLOCK_REPLACEMENT_SELECTION, 1) }
        .map(BlockReplacementDestination)
}

impl BlockReplacementDestination {
    /// Select a plain block for the exact use hand, clicked face, and
    /// destination preimage. Unlike the legacy selector, both placement
    /// selection and survival run at the destination. The caller still must
    /// compare the destination/inventory together through a native transaction.
    pub fn select_plain_at(
        self,
        ray: &PreUseRay<'_>,
        clicked_state: u32,
        destination: Pos,
        expected: u32,
        absolute_hit: [f64; 3],
    ) -> Option<SelectedBlockReplacement> {
        let mut state = 0;
        let mut sound = Vec::new();
        let selector = abi::PlainBlockReplacement {
            position: destination,
            clicked_state,
            expected,
            absolute_hit: abi::Vec3(absolute_hit),
            held_stack: abi::Str::new(ray.stack_nbt),
        };
        // SAFETY: the active ray lends both handles, the exact hand bytes, and outputs.
        let ok = unsafe {
            (self.0.select_plain_at)(
                ray.world.raw(),
                ray.player.raw(),
                &raw const selector,
                &raw mut state,
                crate::content::sink(&mut sound),
            )
        };
        ok.then_some(SelectedBlockReplacement {
            state,
            entity: None,
            place_sound: String::from_utf8(sound).ok()?,
        })
    }
}

/// A player about to break one of the mod's blocks, valid only during the callback.
pub struct PlayerWillDestroy<'a> {
    pub world: World<'a>,
    pub player: Option<Entity<'a>>,
    pub position: Pos,
    pub state: u32,
    pub creative: bool,
}

pub type PlayerWillDestroyCallback = fn(&PlayerWillDestroy<'_>);
static PLAYER_WILL_DESTROY: OnceLock<PlayerWillDestroyCallback> = OnceLock::new();

unsafe extern "C" fn player_will_destroy(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
    creative: bool,
) {
    guard("player_will_destroy", (), || {
        let (Some(callback), Some(world)) = (PLAYER_WILL_DESTROY.get(), World::borrowed(world))
        else {
            return;
        };
        callback(&PlayerWillDestroy {
            world,
            player: Entity::borrowed(player),
            position,
            state,
            creative,
        });
    });
}
/// A successful player break, after removal, with the original block state.
pub struct PlayerDestroyed<'a> {
    pub world: World<'a>,
    pub player: Option<Entity<'a>>,
    pub position: Pos,
    pub state: u32,
    pub creative: bool,
}

pub type PlayerDestroyedCallback = fn(&PlayerDestroyed<'_>);
static PLAYER_DESTROYED: OnceLock<PlayerDestroyedCallback> = OnceLock::new();

unsafe extern "C" fn player_destroyed(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
    creative: bool,
) {
    guard("player_destroyed", (), || {
        let (Some(callback), Some(world)) = (PLAYER_DESTROYED.get(), World::borrowed(world)) else {
            return;
        };
        callback(&PlayerDestroyed {
            world,
            player: Entity::borrowed(player),
            position,
            state,
            creative,
        });
    });
}

static USE_BLOCK: OnceLock<UseBlockCallback> = OnceLock::new();

unsafe extern "C" fn use_block(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseBlock,
) -> i32 {
    let Some(&callback) = USE_BLOCK.get() else {
        return abi::USE_PASS;
    };
    // SAFETY: the host supplies live handles and a live context for this callback.
    unsafe { dispatch_block_use(world, player, stack, context, callback) }
}

/// Dispatch a borrowed block use through the normal SDK callback.
///
/// # Safety
/// The handles and context must come from the same live block use.
pub unsafe fn dispatch_block_use(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseBlock,
    callback: UseBlockCallback,
) -> i32 {
    guard("use_block", abi::USE_PASS, || {
        // SAFETY: the host passes a context that is live for this call.
        let (Some(&api), Some(world), Some(context)) =
            (TABLE.get(), World::borrowed(world), unsafe {
                context.as_ref()
            })
        else {
            return abi::USE_PASS;
        };
        let mut use_block = UseBlock {
            world,
            player: Entity::borrowed(player),
            stack: Stack {
                raw: stack,
                api,
                scope: PhantomData,
            },
            position: context.position,
            state: context.state,
            face: context.face,
            hit: context.hit,
            sneaking: context.sneaking,
            creative: context.creative,
            main_hand: context.main_hand,
            with_item: context.with_item,
            raw_player: player,
            api,
        };
        match callback(&mut use_block) {
            BlockUseResult::Pass => abi::USE_PASS,
            BlockUseResult::Success => abi::USE_SUCCESS,
            BlockUseResult::Consume => abi::USE_CONSUME,
            BlockUseResult::Fail => abi::USE_FAIL,
            BlockUseResult::TryEmptyHand => abi::USE_TRY_EMPTY_HAND,
        }
    })
}

impl UseBlock<'_> {
    /// Elapsed, one-based ticks on a host-driven held-use callback.
    /// None for a direct click or on an older host.
    pub fn held_block_use_ticks(&self) -> Option<u32> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::InteractionV1,
            held_block_use_ticks
        ))?;
        // SAFETY: the field is size checked and the stack is callback scoped.
        let ticks = unsafe { ((&raw const (*api).held_block_use_ticks).read())(self.stack.raw) };
        (ticks != 0).then_some(ticks)
    }

    /// Check the host's world border and spawn-protection rule for this use.
    /// Bypassing spawn protection still requires the position to be within the border.
    pub fn block_use_allowed(&self, bypass_spawn_protection: bool) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::InteractionV1, block_use_allowed))
        else {
            return false;
        };
        // SAFETY: the checked field borrows the world and current callback player.
        unsafe {
            ((&raw const (*api).block_use_allowed).read())(
                self.world.raw(),
                self.raw_player,
                self.position,
                bypass_spawn_protection,
            )
        }
    }

    /// Whether the physical hand used to interact is the right hand.
    pub fn right_hand(&self) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::InteractionV1,
            block_use_hand_side
        ))?;
        // SAFETY: the appended field is size checked and the stack is callback scoped.
        match unsafe { ((&raw const (*api).block_use_hand_side).read())(self.stack.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Begin the item's native held-use animation and repeat this block's use callback
    /// while the same hand remains active and the player still targets the block.
    pub fn start_held_block_use(&self) -> bool {
        if !self.with_item
            || self.api.size
                < std::mem::offset_of!(abi::InteractionV1, start_held_block_use)
                    + size_of::<usize>()
        {
            return false;
        }
        // SAFETY: the extension is size checked and both references are callback scoped.
        unsafe {
            ((&raw const (*self.api.ptr).start_held_block_use).read())(
                self.raw_player,
                self.stack.raw,
            )
        }
    }

    /// Forward the current block use to a compatible service synchronously.
    ///
    /// # Safety
    /// The callback must honor the borrowed block-use ABI.
    pub unsafe fn forward(&mut self, callback: abi::UseBlockFn) -> i32 {
        let context = abi::UseBlock {
            position: self.position,
            state: self.state,
            face: self.face,
            hit: self.hit,
            sneaking: self.sneaking,
            creative: self.creative,
            main_hand: self.main_hand,
            with_item: self.with_item,
        };
        // SAFETY: the same live host handles and a copy of the original context are passed through.
        unsafe {
            callback(
                self.world.raw(),
                self.raw_player,
                self.stack.raw(),
                &raw const context,
            )
        }
    }

    /// Atomically exchange the actual held stack and the clicked custom block entity.
    /// Both complete preimages must match and both replacements must change.
    /// Empty stack bytes mean an empty hand. The mod owns item accounting in entity NBT.
    /// On success the host mirrors the committed hand; do not separately write either participant.
    /// Returns false for an older host, stale inputs or a callback without a physical hand.
    pub fn compare_hand_block(
        &self,
        expected_hand: &[u8],
        replacement_hand: &[u8],
        expected_entity: &crate::content::EntitySnapshot,
        replacement_entity: &[u8],
    ) -> bool {
        if !self.with_item
            || self.api.size
                < std::mem::offset_of!(abi::InteractionV1, compare_hand_block) + size_of::<usize>()
        {
            return false;
        }
        let cell = self.block_edit(expected_entity, replacement_entity);
        // SAFETY: the appended field is size checked and all arguments are borrowed for this call.
        unsafe {
            ((&raw const (*self.api.ptr).compare_hand_block).read())(
                self.raw_player,
                self.stack.raw,
                abi::Str::new(expected_hand),
                abi::Str::new(replacement_hand),
                &cell,
            )
        }
    }

    /// Journal a held-stack change and replace the clicked custom block and entity together.
    /// Pass the full destination entity NBT, including its ID and coordinates.
    pub fn compare_hand_block_state(
        &self,
        expected_hand: &[u8],
        replacement_hand: &[u8],
        expected_entity: &crate::content::EntitySnapshot,
        destination: u32,
        replacement_entity: &[u8],
    ) -> bool {
        if !self.with_item
            || destination == expected_entity.state
            || self.api.size
                < std::mem::offset_of!(abi::InteractionV1, compare_hand_block_state)
                    + size_of::<usize>()
        {
            return false;
        }
        let cell = self.block_edit(expected_entity, replacement_entity);
        // SAFETY: the appended field is size checked and all arguments are borrowed for this call.
        unsafe {
            ((&raw const (*self.api.ptr).compare_hand_block_state).read())(
                self.raw_player,
                self.stack.raw,
                abi::Str::new(expected_hand),
                abi::Str::new(replacement_hand),
                &cell,
                destination,
            )
        }
    }

    fn block_edit(
        &self,
        expected_entity: &crate::content::EntitySnapshot,
        replacement_entity: &[u8],
    ) -> abi::ContentEntityEdit {
        abi::ContentEntityEdit {
            position: self.position,
            state: expected_entity.state,
            incarnation: expected_entity.incarnation,
            expected: abi::Str::new(&expected_entity.nbt),
            replacement: abi::Str::new(replacement_entity),
        }
    }

    /// Add food exhaustion to the player who clicked the block.
    pub fn add_exhaustion(&self, amount: f32) {
        if self.api.size
            >= std::mem::offset_of!(abi::InteractionV1, add_exhaustion) + size_of::<usize>()
        {
            // SAFETY: the function is present and the player is borrowed for the call.
            unsafe {
                ((&raw const (*self.api.ptr).add_exhaustion).read())(self.raw_player, amount)
            };
        }
    }

    /// Show a status message to this player. Older hosts omit the message.
    pub fn action_bar(&self, text: &str) {
        action_bar(self.api, self.raw_player, text);
    }

    /// Vanilla `Inventory.placeItemBackInInventory` with a saved stack; what doesn't fit drops.
    pub fn give(&self, stack: &[u8]) -> bool {
        // SAFETY: the player is live for this callback and the bytes are borrowed for the call.
        unsafe { ((&raw const (*self.api.ptr).give).read())(self.raw_player, abi::Str::new(stack)) }
    }

    /// Place the held block at the center of a clicked face. The caller spends the item on success.
    pub fn place_held_block(&self, clicked: Pos, face: u8) -> bool {
        // SAFETY: the size check covers the appended function and the player is borrowed.
        self.api.size
            >= std::mem::offset_of!(abi::InteractionV1, place_held_block) + size_of::<usize>()
            && unsafe {
                ((&raw const (*self.api.ptr).place_held_block).read())(
                    self.raw_player,
                    clicked,
                    face,
                )
            }
    }
}

/// The normal item-use lifecycle. Completion and release refer to the original hand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemUsePhase {
    Start,
    Finish,
    Release,
}

/// Opt-in timed-use stages, including the per-tick callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemUseStagePhase {
    Start,
    Tick,
    Finish,
    Release,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemUseResult {
    Pass,
    Handled,
    Start(u16),
}

/// The result of a full staged-use callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemUseControl {
    Pass,
    Handled,
    /// Start the original hand with a duration in ticks.
    Start(std::num::NonZeroU32),
    /// Commit staged stack edits and end the current use without release.
    Stop,
}

impl From<ItemUseResult> for ItemUseControl {
    fn from(result: ItemUseResult) -> Self {
        match result {
            ItemUseResult::Pass => Self::Pass,
            ItemUseResult::Handled => Self::Handled,
            ItemUseResult::Start(ticks) => {
                std::num::NonZeroU32::new(u32::from(ticks)).map_or(Self::Pass, Self::Start)
            }
        }
    }
}

pub struct ItemUse<'a, P = ItemUsePhase> {
    pub world: World<'a>,
    pub player: Option<Entity<'a>>,
    pub stack: Stack<'a>,
    pub other_hand: Stack<'a>,
    pub item: &'a str,
    pub hit: [f64; 3],
    pub creative: bool,
    pub main_hand: bool,
    pub phase: P,
    raw_player: abi::EntityRef,
    api: InterfacePrefix<abi::InteractionV1>,
}

impl ItemUse<'_> {
    /// Forward the current borrowed context to a synchronous C service.
    /// The service must not retain any handles beyond this call.
    /// # Safety
    /// The callback must obey the host's timed item-use ABI.
    pub unsafe fn forward(&mut self, callback: abi::ItemUseFn) -> ItemUseResult {
        let context = abi::ItemUseContext {
            item: crate::s(self.item),
            hit: self.hit,
            phase: match self.phase {
                ItemUsePhase::Start => abi::ITEM_USE_START,
                ItemUsePhase::Finish => abi::ITEM_USE_FINISH,
                ItemUsePhase::Release => abi::ITEM_USE_RELEASE,
            },
            main_hand: self.main_hand,
            creative: self.creative,
        };
        // SAFETY: the current callback owns all borrows for this synchronous call.
        match unsafe {
            callback(
                self.world.raw(),
                self.raw_player,
                self.stack.raw,
                self.other_hand.raw,
                &context,
            )
        } {
            -1 => ItemUseResult::Handled,
            n if n > 0 && n <= i32::from(u16::MAX) => ItemUseResult::Start(n as u16),
            _ => ItemUseResult::Pass,
        }
    }
}

impl<P> ItemUse<'_, P> {
    /// Show a status message to this player. Older hosts omit the message.
    pub fn action_bar(&self, text: &str) {
        action_bar(self.api, self.raw_player, text);
    }

    pub fn give(&self, stack: &[u8]) -> bool {
        // SAFETY: requiring ItemUse covers the earlier give field. The player and bytes are live.
        unsafe { ((&raw const (*self.api.ptr).give).read())(self.raw_player, abi::Str::new(stack)) }
    }
}

fn action_bar(api: InterfacePrefix<abi::InteractionV1>, player: abi::EntityRef, text: &str) {
    if api.size >= std::mem::offset_of!(abi::InteractionV1, action_bar) + size_of::<usize>() {
        // SAFETY: the function is present and both arguments are borrowed for this call.
        unsafe { ((&raw const (*api.ptr).action_bar).read())(player, abi::Str::from(text)) };
    }
}

type TimedItemUseCallback = fn(&mut ItemUse<'_>) -> ItemUseResult;
static TIMED_ITEM_USE: OnceLock<TimedItemUseCallback> = OnceLock::new();
type ItemUseStagesCallback = fn(&mut ItemUse<'_, ItemUseStagePhase>, u16) -> ItemUseResult;
static ITEM_USE_STAGES: OnceLock<ItemUseStagesCallback> = OnceLock::new();

unsafe extern "C" fn item_use_stages(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other_hand: abi::StackRef,
    context: *const abi::ItemUseContext,
    elapsed_ticks: u16,
) -> i32 {
    let Some(callback) = ITEM_USE_STAGES.get().copied() else {
        return 0;
    };
    // SAFETY: the host supplies live handles for this synchronous callback.
    unsafe {
        dispatch_item_use_phase(
            world,
            player,
            stack,
            other_hand,
            context,
            staged_use_phase,
            |item| callback(item, elapsed_ticks).into(),
        )
    }
}

fn staged_use_phase(phase: u8) -> Option<ItemUseStagePhase> {
    match phase {
        abi::ITEM_USE_START => Some(ItemUseStagePhase::Start),
        abi::ITEM_USE_TICK => Some(ItemUseStagePhase::Tick),
        abi::ITEM_USE_FINISH => Some(ItemUseStagePhase::Finish),
        abi::ITEM_USE_RELEASE => Some(ItemUseStagePhase::Release),
        _ => None,
    }
}

type ItemUseControlCallback = fn(&mut ItemUse<'_, ItemUseStagePhase>, u32) -> ItemUseControl;
static ITEM_USE_CONTROL: OnceLock<ItemUseControlCallback> = OnceLock::new();

unsafe extern "C" fn item_use_control(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other_hand: abi::StackRef,
    context: *const abi::ItemUseContext,
    elapsed_ticks: u32,
) -> i32 {
    let Some(callback) = ITEM_USE_CONTROL.get().copied() else {
        return 0;
    };
    // SAFETY: the host supplies live handles for this synchronous callback.
    unsafe {
        dispatch_item_use_phase(
            world,
            player,
            stack,
            other_hand,
            context,
            staged_use_phase,
            |item| callback(item, elapsed_ticks),
        )
    }
}

unsafe extern "C" fn item_use(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other_hand: abi::StackRef,
    context: *const abi::ItemUseContext,
) -> i32 {
    let Some(callback) = TIMED_ITEM_USE.get().copied() else {
        return 0;
    };
    // SAFETY: the host supplies live handles for this synchronous callback.
    unsafe { dispatch_item_use(world, player, stack, other_hand, context, callback) }
}

/// Dispatch a timed item use across a versioned service using the host's borrowed handles.
/// # Safety
/// All handles and context must be live for the duration of the call.
pub unsafe fn dispatch_item_use(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other_hand: abi::StackRef,
    context: *const abi::ItemUseContext,
    callback: fn(&mut ItemUse<'_>) -> ItemUseResult,
) -> i32 {
    // SAFETY: all handles and the context are live for this call.
    unsafe {
        dispatch_item_use_phase(
            world,
            player,
            stack,
            other_hand,
            context,
            |phase| match phase {
                abi::ITEM_USE_START => Some(ItemUsePhase::Start),
                abi::ITEM_USE_FINISH => Some(ItemUsePhase::Finish),
                abi::ITEM_USE_RELEASE => Some(ItemUsePhase::Release),
                _ => None,
            },
            |item| callback(item).into(),
        )
    }
}

unsafe fn dispatch_item_use_phase<P>(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other_hand: abi::StackRef,
    context: *const abi::ItemUseContext,
    phase: impl FnOnce(u8) -> Option<P>,
    callback: impl FnOnce(&mut ItemUse<'_, P>) -> ItemUseControl,
) -> i32 {
    guard("item use", 0, || {
        // SAFETY: the host borrows the context for this callback.
        let (Some(&api), Some(world), Some(context)) =
            (TABLE.get(), World::borrowed(world), unsafe {
                context.as_ref()
            })
        else {
            return 0;
        };
        let Some(phase) = phase(context.phase) else {
            return 0;
        };
        let borrow = |raw| Stack {
            raw,
            api,
            scope: PhantomData,
        };
        let result = callback(&mut ItemUse {
            world,
            player: Entity::borrowed(player),
            stack: borrow(stack),
            other_hand: borrow(other_hand),
            // SAFETY: the item name is borrowed for this callback.
            item: unsafe { context.item.str() },
            hit: context.hit,
            creative: context.creative,
            main_hand: context.main_hand,
            phase,
            raw_player: player,
            api,
        });
        match result {
            ItemUseControl::Pass => 0,
            ItemUseControl::Handled => -1,
            ItemUseControl::Start(ticks) => i32::try_from(ticks.get()).unwrap_or(i32::MAX),
            ItemUseControl::Stop => abi::ITEM_USE_STOP,
        }
    })
}

/// Item ID, registered mod mob ID (empty for vanilla), and damage before defenses.
pub type MeleeDamage = fn(&str, &str, f32) -> f32;
static MELEE_DAMAGE: OnceLock<MeleeDamage> = OnceLock::new();

unsafe extern "C" fn melee_damage(item: abi::Str, target_kind: abi::Str, damage: f32) -> f32 {
    guard("melee damage", damage, || {
        MELEE_DAMAGE.get().map_or(damage, |callback| {
            // SAFETY: both strings are borrowed for this callback.
            unsafe { callback(item.str(), target_kind.str(), damage) }
        })
    })
}

impl Interaction {
    /// Apply ordinary food exhaustion to a live player.
    pub fn add_player_exhaustion(self, player: Entity<'_>, amount: f32) {
        if let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::InteractionV1, add_exhaustion))
        {
            // SAFETY: the checked function borrows this entity for the call.
            unsafe { ((&raw const (*api).add_exhaustion).read())(player.raw(), amount) };
        }
    }

    /// Add a saved stack to a live player, dropping any remainder.
    pub fn give(self, player: Entity<'_>, stack: &[u8]) -> bool {
        if self
            .require_extension(InteractionExtension::BlockUse)
            .is_err()
            || player.as_player().is_none()
        {
            return false;
        }
        // SAFETY: the extension is size checked and both arguments are borrowed.
        unsafe { ((&raw const (*self.0.ptr).give).read())(player.raw(), abi::Str::new(stack)) }
    }

    /// Modify direct player melee damage from this mod's items, before target defenses.
    /// Needs `InteractionExtension::MeleeDamage`.
    pub fn on_melee_damage(
        self,
        reg: &mut Registry<'_>,
        callback: MeleeDamage,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::MeleeDamage)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if MELEE_DAMAGE.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required; registration is live and the trampoline static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_melee_damage).read())(reg.reg, melee_damage)
        })
    }

    pub fn require_extension(
        self,
        extension: InteractionExtension,
    ) -> Result<(), InterfaceUnavailable> {
        let (end, name) = match extension {
            InteractionExtension::BlockUse => (
                std::mem::offset_of!(abi::InteractionV1, give),
                "moddedmc:interaction.block_use",
            ),
            InteractionExtension::PlayerWillDestroy => (
                std::mem::offset_of!(abi::InteractionV1, on_player_will_destroy),
                "moddedmc:interaction.player_will_destroy",
            ),
            InteractionExtension::Redstone => (
                std::mem::offset_of!(abi::InteractionV1, on_redstone),
                "moddedmc:interaction.redstone",
            ),
            InteractionExtension::VanillaItemUse => (
                std::mem::offset_of!(abi::InteractionV1, on_vanilla_use_on_block),
                "moddedmc:interaction.vanilla_item_use",
            ),
            InteractionExtension::PlaceHeldBlock => (
                std::mem::offset_of!(abi::InteractionV1, place_held_block),
                "moddedmc:interaction.place_held_block",
            ),
            InteractionExtension::ItemUse => (
                std::mem::offset_of!(abi::InteractionV1, item_use_animation),
                "moddedmc:interaction.item_use",
            ),
            InteractionExtension::MeleeDamage => (
                std::mem::offset_of!(abi::InteractionV1, on_melee_damage),
                "moddedmc:interaction.melee_damage",
            ),
            InteractionExtension::PlayerPlaced => (
                std::mem::offset_of!(abi::InteractionV1, on_player_placed),
                "moddedmc:interaction.player_placed",
            ),
            InteractionExtension::Exhaustion => (
                std::mem::offset_of!(abi::InteractionV1, add_exhaustion),
                "moddedmc:interaction.add_exhaustion",
            ),
            InteractionExtension::HeldTracker => (
                std::mem::offset_of!(abi::InteractionV1, stack_set_lodestone),
                "moddedmc:interaction.stack_set_lodestone",
            ),
            InteractionExtension::BrewedPotion => (
                std::mem::offset_of!(abi::InteractionV1, on_brewed_potion),
                "moddedmc:interaction.brewed_potion",
            ),
            InteractionExtension::PreBlockUse => (
                std::mem::offset_of!(abi::InteractionV1, on_pre_use_on_block),
                "moddedmc:interaction.pre_block_use",
            ),
            InteractionExtension::PlayerDestroyed => (
                std::mem::offset_of!(abi::InteractionV1, on_player_destroyed),
                "moddedmc:interaction.player_destroyed",
            ),
            InteractionExtension::ImmediateItemUse => (
                std::mem::offset_of!(abi::InteractionV1, on_use_item),
                "moddedmc:interaction.use_item",
            ),
            InteractionExtension::MobUse => (
                std::mem::offset_of!(abi::InteractionV1, on_use_mob),
                "moddedmc:interaction.mob_use",
            ),
            InteractionExtension::ActorUse => (
                std::mem::offset_of!(abi::InteractionV1, on_use_actor),
                "moddedmc:interaction.actor_use",
            ),
            InteractionExtension::PlayerBlockPermission => (
                std::mem::offset_of!(abi::InteractionV1, on_player_block_permission),
                "moddedmc:interaction.player_block_permission",
            ),
            InteractionExtension::Bonemeal => (
                std::mem::offset_of!(abi::InteractionV1, on_bonemeal),
                "moddedmc:interaction.bonemeal",
            ),
            InteractionExtension::PreActions => (
                std::mem::offset_of!(abi::InteractionV1, on_pre_attack),
                "moddedmc:interaction.pre_actions",
            ),
            InteractionExtension::HandBlockTransaction => (
                std::mem::offset_of!(abi::InteractionV1, compare_hand_block),
                "moddedmc:interaction.compare_hand_block",
            ),
            InteractionExtension::HandBlockStateTransaction => (
                std::mem::offset_of!(abi::InteractionV1, compare_hand_block_state),
                "moddedmc:interaction.compare_hand_block_state",
            ),
            InteractionExtension::HandEntityTransaction => (
                std::mem::offset_of!(abi::InteractionV1, compare_hand_entity),
                "moddedmc:interaction.compare_hand_entity",
            ),
            InteractionExtension::HandArchiveTransaction => (
                std::mem::offset_of!(abi::InteractionV1, stack_write_journaled),
                "moddedmc:interaction.stack_write_journaled",
            ),
            InteractionExtension::LivingItemUse => (
                std::mem::offset_of!(abi::InteractionV1, on_use_living),
                "moddedmc:interaction.living_item_use",
            ),
            InteractionExtension::BlockItemPlaced => (
                std::mem::offset_of!(abi::InteractionV1, on_block_item_placed),
                "moddedmc:interaction.block_item_placed",
            ),
            InteractionExtension::ItemUseStages => (
                std::mem::offset_of!(abi::InteractionV1, on_item_use_stages),
                "moddedmc:interaction.item_use_stages",
            ),
            InteractionExtension::BlockAttackStart => (
                std::mem::offset_of!(abi::InteractionV1, on_block_attack_start),
                "moddedmc:interaction.block_attack_start",
            ),
            InteractionExtension::PreLivingUse => (
                std::mem::offset_of!(abi::InteractionV1, on_pre_use_living),
                "moddedmc:interaction.pre_living_use",
            ),
            InteractionExtension::PreUseRay => (
                std::mem::offset_of!(abi::InteractionV1, on_pre_use_ray),
                "moddedmc:interaction.pre_use_ray",
            ),
            InteractionExtension::UseRayExchange => (
                std::mem::offset_of!(abi::InteractionV1, exchange_at_use_ray),
                "moddedmc:interaction.exchange_at_use_ray",
            ),
            InteractionExtension::GlobalBlockPermission => (
                std::mem::offset_of!(abi::InteractionV1, on_global_block_permission),
                "moddedmc:interaction.global_block_permission",
            ),
            InteractionExtension::ItemUseControl => (
                std::mem::offset_of!(abi::InteractionV1, on_item_use_control),
                "moddedmc:interaction.item_use_control",
            ),
            InteractionExtension::HeldBlockUse => (
                std::mem::offset_of!(abi::InteractionV1, start_held_block_use),
                "moddedmc:interaction.start_held_block_use",
            ),
            InteractionExtension::HeldBlockUseTicks => (
                std::mem::offset_of!(abi::InteractionV1, held_block_use_ticks),
                "moddedmc:interaction.held_block_use_ticks",
            ),
            InteractionExtension::BlockUseAllowed => (
                std::mem::offset_of!(abi::InteractionV1, block_use_allowed),
                "moddedmc:interaction.block_use_allowed",
            ),
            InteractionExtension::PlayerMeleeAdmission => (
                std::mem::offset_of!(abi::InteractionV1, on_player_melee_action),
                "moddedmc:interaction.player_melee_admission",
            ),
            InteractionExtension::ExplosionBlocks => (
                std::mem::offset_of!(abi::InteractionV1, on_explosion_blocks),
                "moddedmc:interaction.explosion_blocks",
            ),
            InteractionExtension::RecipeTaken => (
                std::mem::offset_of!(abi::InteractionV1, on_recipe_taken),
                "moddedmc:interaction.recipe_taken",
            ),
            InteractionExtension::ExplosionResistance => (
                std::mem::offset_of!(abi::InteractionV1, on_explosion_resistance),
                "moddedmc:interaction.explosion_resistance",
            ),
            InteractionExtension::RecipePermission => (
                std::mem::offset_of!(abi::InteractionV1, on_recipe_permission),
                "moddedmc:interaction.recipe_permission",
            ),
            InteractionExtension::RestoreHeldMob => (
                std::mem::offset_of!(abi::InteractionV1, restore_held_mob),
                "moddedmc:interaction.restore_held_mob",
            ),
            InteractionExtension::CaptureTargetMob => (
                std::mem::offset_of!(abi::InteractionV1, capture_target_mob),
                "moddedmc:interaction.capture_target_mob",
            ),
            InteractionExtension::CaptureMob => (
                std::mem::offset_of!(abi::InteractionV1, capture_mob),
                "moddedmc:interaction.capture_mob",
            ),
            InteractionExtension::RecipeDropped => (
                std::mem::offset_of!(abi::InteractionV1, on_recipe_dropped),
                "moddedmc:interaction.recipe_dropped",
            ),
            InteractionExtension::EntityBlockPlacement => (
                std::mem::offset_of!(abi::InteractionV1, on_entity_block_placement),
                "moddedmc:interaction.entity_block_placement",
            ),
            InteractionExtension::PlayerMinedLoot => (
                std::mem::offset_of!(abi::InteractionV1, on_player_mined_loot),
                "moddedmc:interaction.player_mined_loot",
            ),
        };
        if self.0.size >= end + size_of::<usize>() {
            Ok(())
        } else {
            Err(InterfaceUnavailable { name, version: 1 })
        }
    }

    /// Vanilla `useItemOn` and `useWithoutItem` for every content block this mod registers.
    /// Needs `InteractionExtension::BlockUse`.
    pub fn on_use_block(
        self,
        reg: &mut Registry<'_>,
        callback: UseBlockCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::BlockUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if USE_BLOCK.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required; registration is live and the trampoline static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_use_block).read())(reg.reg, use_block)
        })
    }

    /// Set or refresh a player's cooldown group, also when that group is already cooling down.
    pub fn refresh_cooldown(self, player: Entity<'_>, group: &str, ticks: u32) {
        // SAFETY: the v1 callback borrows the player and group synchronously.
        unsafe {
            ((&raw const (*self.0.ptr).cooldown).read())(player.raw(), crate::s(group), ticks)
        }
    }

    /// Vanilla `Block.playerWillDestroy` for every content block this mod registers: after the
    /// break is accepted, before drops and removal. Needs
    /// `InteractionExtension::PlayerWillDestroy`.
    pub fn on_player_will_destroy(
        self,
        reg: &mut Registry<'_>,
        callback: PlayerWillDestroyCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PlayerWillDestroy)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if PLAYER_WILL_DESTROY.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required; registration is live and the trampoline static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_player_will_destroy).read())(reg.reg, player_will_destroy)
        })
    }

    /// Authorize placement or destruction of this mod's native blocks. Return false to deny
    /// without changing the world, drops or held stack. Inspect the live world but do not
    /// mutate it or the player in this callback. A panic denies the action.
    pub fn on_player_block_permission(
        self,
        reg: &mut Registry<'_>,
        callback: PlayerBlockPermissionCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PlayerBlockPermission)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if PLAYER_BLOCK_PERMISSION.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required; registration is live and the trampoline static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_player_block_permission).read())(
                reg.reg,
                player_block_permission,
            )
        })
    }

    /// Register a bone meal callback for vanilla blocks and this mod's own content. True handles the
    /// application; the server consumes one item and emits the normal growth feedback.
    /// The actor is absent for dispensers (and when the entities interface is unavailable).
    pub fn on_bonemeal(
        self,
        reg: &mut Registry<'_>,
        callback: BonemealCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::Bonemeal)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if BONEMEAL.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required; registration is live and the trampoline static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_bonemeal).read())(reg.reg, bonemeal)
        })
    }

    /// Vanilla `Block.destroy` after a successful player break, with the old state.
    /// Does not run for ordinary replacement or explosions.
    pub fn on_player_destroyed(
        self,
        reg: &mut Registry<'_>,
        callback: PlayerDestroyedCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PlayerDestroyed)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if PLAYER_DESTROYED.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required; registration is live and the trampoline static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_player_destroyed).read())(reg.reg, player_destroyed)
        })
    }

    /// Redstone output for every content block this mod registers: `connects` says on which
    /// sides a state is a signal source, `signal` gives its strength there. The host already
    /// notifies neighbours when a block write changes a state. Needs
    /// `InteractionExtension::Redstone`.
    pub fn on_redstone(
        self,
        reg: &mut Registry<'_>,
        signal: RedstoneSignalCallback,
        connects: RedstoneConnectsCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::Redstone)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if REDSTONE.set((signal, connects)).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required; registration is live and the trampolines static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_redstone).read())(
                reg.reg,
                redstone_signal,
                redstone_connects,
            )
        })
    }

    /// Right-clicks on mobs of the mod mob type `kind`. A mod has one callback: the first one
    /// passed serves every kind. Needs `InteractionExtension::MobUse`.
    pub fn on_use_mob(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: UseMobCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::MobUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let _ = USE_MOB.set(callback);
        // SAFETY: the extension was required; registration is live and the trampoline static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_use_mob).read())(reg.reg, crate::s(kind), use_mob)
        })
    }

    /// Right-clicks on this mod's native actor; register its actor kind first.
    /// The `UseMob::mob` handle is the actor. Pass leaves its legacy Used event intact.
    pub fn on_use_actor(
        self,
        reg: &mut Registry<'_>,
        callback: UseMobCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ActorUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        USE_ACTOR
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: extension size was checked and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_use_actor).read())(reg.reg, use_actor)
        })
    }

    /// Use this mod's content items on living entities, including vanilla mobs.
    /// Call [crate::content::require] and [crate::entities::require] in the mod's startup
    /// to make the world and entity handles available.
    /// The target is in `UseMob::mob`. Return Pass without side effects to allow
    /// the target's interaction. Success and Consume publish the changed hand.
    pub fn on_use_living(
        self,
        reg: &mut Registry<'_>,
        callback: UseMobCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::LivingItemUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        USE_LIVING
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: extension size was checked and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_use_living).read())(reg.reg, use_living)
        })
    }

    /// Observe right-clicks on any living target, including with an empty hand.
    /// Runs before item and target owner callbacks. Pass without side effects to
    /// continue ordinary interaction; Success, Consume and Fail end the click.
    pub fn on_pre_use_living(
        self,
        reg: &mut Registry<'_>,
        callback: UseMobCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PreLivingUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        PRE_USE_LIVING
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: extension size was checked and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_pre_use_living).read())(reg.reg, pre_use_living)
        })
    }

    /// Handle normal use of this mod's items.
    pub fn on_item_use(
        self,
        reg: &mut Registry<'_>,
        callback: TimedItemUseCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ItemUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        TIMED_ITEM_USE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the registrar is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_item_use).read())(reg.reg, item_use)
        })
    }

    /// Handle all timed-use stages instead of registering on_item_use.
    /// The second callback argument is elapsed server ticks (zero on start).
    pub fn on_item_use_stages(
        self,
        reg: &mut Registry<'_>,
        callback: ItemUseStagesCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ItemUseStages)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        ITEM_USE_STAGES
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the registrar is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_item_use_stages).read())(reg.reg, item_use_stages)
        })
    }

    /// Register for staged use with full elapsed ticks and explicit cancellation.
    pub fn on_item_use_control(
        self,
        reg: &mut Registry<'_>,
        callback: ItemUseControlCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ItemUseControl)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        ITEM_USE_CONTROL
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the registrar is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_item_use_control).read())(reg.reg, item_use_control)
        })
    }

    /// Present a timed hand-use animation to the stock client for a registered item.
    /// The use callback still controls the server's item and the timer.
    pub fn item_use_animation(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        ticks: u16,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ItemUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the table size was checked and the registrar and name are live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).item_use_animation).read())(reg.reg, crate::s(item), ticks)
        })
    }

    /// Vanilla `Item.useOn` for every content item this mod registers.
    /// Observe successful player placement of this mod's registered blocks.
    pub fn on_player_placed(
        self,
        reg: &mut Registry<'_>,
        callback: PlayerPlaced,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PlayerPlaced)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let _ = PLAYER_PLACED.set(callback);
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_player_placed).read())(reg.reg, player_placed)
        })
    }

    /// Observe placement of this mod's content block items and edit the remaining hand stack.
    pub fn on_block_item_placed(
        self,
        reg: &mut Registry<'_>,
        callback: BlockItemPlacedCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::BlockItemPlaced)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let _ = BLOCK_ITEM_PLACED.set(callback);
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_block_item_placed).read())(reg.reg, block_item_placed)
        })
    }

    /// Register one global start-dig observer. A synchronous inventory edit can
    /// change the tool used for this action.
    pub fn on_pre_mine(
        self,
        reg: &mut Registry<'_>,
        callback: PreMine,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PreActions)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        PRE_MINE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_pre_mine).read())(reg.reg, pre_mine)
        })
    }

    /// Register one global direct attack observer before weapon damage is calculated.
    pub fn on_pre_attack(
        self,
        reg: &mut Registry<'_>,
        callback: PreAttack,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PreActions)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        PRE_ATTACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_pre_attack).read())(reg.reg, pre_attack)
        })
    }

    /// Register one global right-click ray handler. True handles the action;
    /// false must have no side effects and continues native use.
    /// Require `content` and `entities` in `Mod::start` for the borrowed handles.
    pub fn on_pre_use_ray(
        self,
        reg: &mut Registry<'_>,
        callback: PreUseRayCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PreUseRay)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        PRE_USE_RAY
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_pre_use_ray).read())(reg.reg, pre_use_ray)
        })
    }

    /// Register one read-only veto for final player placement and destruction, including vanilla.
    pub fn on_global_block_permission(
        self,
        reg: &mut Registry<'_>,
        callback: GlobalBlockPermissionCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::GlobalBlockPermission)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        GLOBAL_BLOCK_PERMISSION
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_global_block_permission).read())(
                reg.reg,
                global_block_permission,
            )
        })
    }

    /// Require the optional, owned-item block-range fallback for ordinary Java entity packets.
    pub fn require_entity_reach_from_blocks(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::InteractionV1,
                register_entity_reach_from_blocks
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:interaction.entity_reach_from_blocks",
                version: 1,
            })
    }

    /// During content registration, associate one actually registered owned item with the
    /// held block-range fallback. The host, not the mod, checks current hand and target.
    pub fn register_entity_reach_from_blocks(
        self,
        reg: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::InteractionV1,
                register_entity_reach_from_blocks
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the optional table member and borrowed registration were checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_entity_reach_from_blocks).read())(reg.reg, crate::s(item))
        })
    }

    /// Register a read-only controller of direct attacks or native swings. Suppression precedes
    /// native hit effects and cooldown resets. Restart is meaningful only for a swing.
    pub fn on_player_melee_action(
        self,
        reg: &mut Registry<'_>,
        callback: PlayerMeleeCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PlayerMeleeAdmission)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        PLAYER_MELEE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the extension is present and the registration is borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_player_melee_action).read())(reg.reg, player_melee_action)
        })
    }

    /// Register one removal-only blast filter. A panic prevents block effects and fire.
    /// After a successful break, consume exact counts from its rolled drops
    /// by committing the receive and returning true. Unconsumed items use
    /// native spawning. Register for one exact tool item ID.
    pub fn on_player_mined_loot(
        self,
        reg: &mut Registry<'_>,
        tool: &str,
        callback: PlayerMinedLootCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PlayerMinedLoot)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        PLAYER_MINED_LOOT
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the extension is present and registration and tool ID are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_player_mined_loot).read())(
                reg.reg,
                abi::Str::new(tool.as_bytes()),
                player_mined_loot,
            )
        })
    }

    pub fn on_entity_block_placement(
        self,
        reg: &mut Registry<'_>,
        callback: EntityBlockPlacementCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::EntityBlockPlacement)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        ENTITY_BLOCK_PLACEMENT
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the appended field and registration are valid for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_entity_block_placement).read())(
                reg.reg,
                entity_block_placement,
            )
        })
    }

    pub fn on_explosion_blocks(
        self,
        reg: &mut Registry<'_>,
        callback: ExplosionBlocksCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ExplosionBlocks)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        EXPLOSION_BLOCKS
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_explosion_blocks).read())(reg.reg, explosion_blocks)
        })
    }

    /// Observe a taken recipe result after the Java inventory screen is unlocked.
    pub fn on_recipe_taken(
        self,
        reg: &mut Registry<'_>,
        callback: RecipeTakenCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::RecipeTaken)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        RECIPE_TAKEN
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_recipe_taken).read())(reg.reg, recipe_taken)
        })
    }

    /// Observe a thrown crafting or smithing result and its exact spawned item entity.
    /// Called after the native screen is unlocked.
    pub fn on_recipe_dropped(
        self,
        reg: &mut Registry<'_>,
        callback: RecipeDroppedCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::RecipeDropped)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        RECIPE_DROPPED
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_recipe_dropped).read())(reg.reg, recipe_dropped)
        })
    }

    /// Register a read-only admission callback for every nonempty recipe input.
    /// False denies taking a crafting or smithing result.
    pub fn on_recipe_permission(
        self,
        reg: &mut Registry<'_>,
        callback: RecipePermissionCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::RecipePermission)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        RECIPE_PERMISSION
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_recipe_permission).read())(reg.reg, recipe_permission)
        })
    }

    /// Supply additional finite, nonnegative resistance before each explosion.
    pub fn on_explosion_resistance(
        self,
        reg: &mut Registry<'_>,
        callback: ExplosionResistanceCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ExplosionResistance)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        EXPLOSION_RESISTANCE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_explosion_resistance).read())(
                reg.reg,
                explosion_resistance,
            )
        })
    }

    /// Register one global start-dig handler. True prevents native mining.
    pub fn on_block_attack_start(
        self,
        reg: &mut Registry<'_>,
        callback: BlockAttackStartCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::BlockAttackStart)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        BLOCK_ATTACK_START
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_block_attack_start).read())(reg.reg, block_attack_start)
        })
    }

    /// Register one observer for player takes from brewing stand bottle slots.
    pub fn on_brewed_potion(
        self,
        reg: &mut Registry<'_>,
        callback: BrewedPotion,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::InteractionV1, on_brewed_potion))
            .ok_or(RegistrationError::InvalidDefinition)?;
        BREWED_POTION
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table size was checked and the registration and trampoline are live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_brewed_potion).read())(reg.reg, brewed_potion)
        })
    }

    pub fn on_use_item(
        self,
        reg: &mut Registry<'_>,
        callback: ItemUseCallback,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::ImmediateItemUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        ITEM_USE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the checked field, live registration and static trampoline are valid.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_use_item).read())(reg.reg, use_item)
        })
    }

    pub fn on_use_on_block(
        self,
        reg: &mut Registry<'_>,
        callback: Use,
    ) -> Result<(), RegistrationError> {
        if USE.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: registration is live and the trampoline is a static function.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_use_on_block).read())(reg.reg, use_on_block)
        })
    }

    /// Intercept a content item's click before the block handles it.
    /// Pass proceeds through ordinary block and item dispatch. SkipBlockUse bypasses
    /// the clicked block's interaction but continues ordinary item use and placement.
    /// A handled result ends dispatch.
    pub fn on_pre_use_on_block(
        self,
        reg: &mut Registry<'_>,
        callback: Use,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::PreBlockUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if PRE_USE.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required, registration is live and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_pre_use_on_block).read())(reg.reg, pre_use_on_block)
        })
    }

    /// Intercept vanilla `Item.useOn`. Needs `InteractionExtension::VanillaItemUse`.
    pub fn on_vanilla_use_on_block(
        self,
        reg: &mut Registry<'_>,
        callback: Use,
    ) -> Result<(), RegistrationError> {
        self.require_extension(InteractionExtension::VanillaItemUse)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if VANILLA_USE.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the extension was required, registration is live and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_vanilla_use_on_block).read())(
                reg.reg,
                vanilla_use_on_block,
            )
        })
    }
}

unsafe extern "C" fn use_on_block(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseOnBlock,
) -> i32 {
    // SAFETY: this trampoline forwards unmodified values from the host.
    unsafe { dispatch_use(USE.get(), world, player, stack, context) }
}

unsafe extern "C" fn vanilla_use_on_block(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseOnBlock,
) -> i32 {
    // SAFETY: this trampoline forwards unmodified values from the host.
    unsafe { dispatch_use(VANILLA_USE.get(), world, player, stack, context) }
}

unsafe extern "C" fn pre_use_on_block(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseOnBlock,
) -> i32 {
    // SAFETY: this trampoline forwards unmodified values from the host.
    unsafe { dispatch_use(PRE_USE.get(), world, player, stack, context) }
}

/// Dispatch an unchanged interaction borrowed from another mod's synchronous callback.
///
/// # Safety
/// All handles and the context must come from the current host item use callback.
pub unsafe fn dispatch_borrowed_use(
    callback: Use,
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseOnBlock,
) -> i32 {
    // SAFETY: the caller supplies live host handles and a borrowed context.
    unsafe { dispatch_use(Some(&callback), world, player, stack, context) }
}

unsafe fn dispatch_use(
    callback: Option<&Use>,
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseOnBlock,
) -> i32 {
    guard("use_on_block", abi::USE_PASS, || {
        // SAFETY: the host passes a context that is live for this call.
        let (Some(&api), Some(callback), Some(world), Some(context)) =
            (TABLE.get(), callback, World::borrowed(world), unsafe {
                context.as_ref()
            })
        else {
            return abi::USE_PASS;
        };
        let mut use_on = UseOnBlock {
            world,
            player: Entity::borrowed(player),
            stack: Stack {
                raw: stack,
                api,
                scope: PhantomData,
            },
            // SAFETY: the host's item id is live for this call.
            item: unsafe { context.item.str() },
            position: context.position,
            face: context.face,
            hit: context.hit,
            sneaking: context.sneaking,
            creative: context.creative,
            raw_player: player,
            api,
        };
        match callback(&mut use_on) {
            UseResult::Pass => abi::USE_PASS,
            UseResult::Success => abi::USE_SUCCESS,
            UseResult::Consume => abi::USE_CONSUME,
            UseResult::Fail => abi::USE_FAIL,
            UseResult::SkipBlockUse => abi::USE_SKIP_BLOCK_USE,
        }
    })
}

impl UseOnBlock<'_> {
    /// Journal the release of one mob from the exact physical hand's saved stack.
    /// Return Consume after success and leave hand writeback to the host.
    pub fn restore_held_mob(&mut self, kind: &str, saved: &[u8], at: [f64; 3]) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::InteractionV1, restore_held_mob))
        else {
            return false;
        };
        // SAFETY: the staged hand and all arguments live through the synchronous call.
        unsafe {
            ((&raw const (*api).restore_held_mob).read())(
                self.raw_player,
                self.stack.raw,
                crate::s(kind),
                abi::Str::new(saved),
                abi::Vec3(at),
            )
        }
    }

    pub(crate) fn forward(&mut self, callback: abi::UseOnBlockFn) -> UseResult {
        let context = abi::UseOnBlock {
            item: self.item.into(),
            position: self.position,
            face: self.face,
            hit: self.hit,
            sneaking: self.sneaking,
            creative: self.creative,
        };
        // SAFETY: the service borrows this live context and its handles for the call.
        match unsafe {
            callback(
                self.world.as_raw(),
                self.raw_player,
                self.stack.raw(),
                &raw const context,
            )
        } {
            abi::USE_PASS => UseResult::Pass,
            abi::USE_SUCCESS => UseResult::Success,
            abi::USE_CONSUME => UseResult::Consume,
            abi::USE_SKIP_BLOCK_USE => UseResult::SkipBlockUse,
            _ => UseResult::Fail,
        }
    }

    /// Show a status message to this player. Older hosts omit the message.
    pub fn action_bar(&self, text: &str) {
        action_bar(self.api, self.raw_player, text);
    }

    /// Add a saved stack to the player's inventory, dropping any remainder.
    pub fn give(&self, stack: &[u8]) -> bool {
        if self.api.size < std::mem::offset_of!(abi::InteractionV1, give) + size_of::<usize>() {
            return false;
        }
        // SAFETY: the player and saved stack are borrowed for this synchronous call.
        unsafe { ((&raw const (*self.api.ptr).give).read())(self.raw_player, abi::Str::new(stack)) }
    }

    /// Vanilla `ItemCooldowns.addCooldown` for the held item.
    pub fn cooldown(&self, ticks: u32) {
        // SAFETY: the player is live for this callback and the id is borrowed for the call.
        unsafe {
            ((&raw const (*self.api.ptr).cooldown).read())(
                self.raw_player,
                abi::Str::new(self.item.as_bytes()),
                ticks,
            )
        }
    }
}

impl Stack<'_> {
    pub(crate) const fn raw(&mut self) -> abi::StackRef {
        self.raw
    }

    /// Replace the callback stack's mod data and lodestone target in one operation.
    pub fn set_lodestone(&mut self, data: &[u8], tracker: Option<(&str, Pos)>) -> bool {
        if self.api.size
            < std::mem::offset_of!(abi::InteractionV1, stack_set_lodestone) + size_of::<usize>()
        {
            return false;
        }
        let (dimension, pos) = tracker.unwrap_or_default();
        // SAFETY: the checked callback borrows the stack, data and dimension for this call.
        unsafe {
            ((&raw const (*self.api.ptr).stack_set_lodestone).read())(
                self.raw,
                abi::Str::new(data),
                crate::s(dimension),
                pos,
            )
        }
    }

    pub fn count(&self) -> u32 {
        // SAFETY: the stack is live for this callback.
        unsafe { ((&raw const (*self.api.ptr).stack_count).read())(self.raw) }
    }

    pub fn shrink(&mut self, count: u32) {
        // SAFETY: the stack is live for this callback.
        unsafe { ((&raw const (*self.api.ptr).stack_shrink).read())(self.raw, count) }
    }

    /// The mod data stored on this stack, if any.
    pub fn data(&self) -> Option<Vec<u8>> {
        // SAFETY: a null output queries the length of the borrowed stack data.
        let read = unsafe { (&raw const (*self.api.ptr).stack_data).read() };
        // SAFETY: the stack remains borrowed for both calls.
        let len = unsafe { read(self.raw, std::ptr::null_mut(), 0) };
        if len > MAX_STACK_DATA {
            return None;
        }
        let mut out = vec![0; len];
        // SAFETY: the stack and exactly len writable output bytes are borrowed.
        (unsafe { read(self.raw, out.as_mut_ptr(), len) } == len).then_some(out)
    }

    /// Replace the stack's mod data; empty removes it.
    pub fn set_data(&mut self, data: &[u8]) -> bool {
        // SAFETY: the stack is live and the slice is borrowed for the call.
        unsafe {
            ((&raw const (*self.api.ptr).set_stack_data).read())(
                self.raw,
                data.as_ptr(),
                data.len(),
            )
        }
    }

    /// The stack as saved NBT, `None` when empty. Needs `InteractionExtension::BlockUse`.
    pub fn read(&self) -> Option<Vec<u8>> {
        Interaction(self.api)
            .require_extension(InteractionExtension::BlockUse)
            .ok()?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the stack is live and the sink collects into the local Vec synchronously.
        unsafe { ((&raw const (*self.api.ptr).stack_read).read())(self.raw, sink) }.then_some(data)
    }

    /// Replace the stack with saved NBT; empty clears it. Needs `InteractionExtension::BlockUse`.
    pub fn write(&mut self, stack: &[u8]) -> bool {
        if Interaction(self.api)
            .require_extension(InteractionExtension::BlockUse)
            .is_err()
        {
            return false;
        }
        // SAFETY: the stack is live and the bytes are borrowed for the call.
        unsafe { ((&raw const (*self.api.ptr).stack_write).read())(self.raw, abi::Str::new(stack)) }
    }
}
