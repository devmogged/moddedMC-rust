//! Item stacks outside inventories: item entities, and stacks a mod keeps itself.
//!
//! A stack is vanilla's saved `ItemStack` NBT (`id`, `count`, `components`) as Java named-root
//! binary, so a mod can store it in its block entity data as is.

use std::mem::offset_of;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, content::World,
    entities::Entity, guard, require_interface,
};

pub use abi::{FoodInfo, HungerInfo, ToolInfo};
pub use abi::{ItemDisplay, ItemDisplayAlternative, MAX_STACK_BYTES, StackInfo};
pub use abi::{TextDisplay, TextDisplayHandle};

#[derive(Clone, Copy)]
pub struct GroundEntities(InterfacePrefix<abi::GroundEntitiesV1>);

type GroundVoid = fn(World<'_>, Entity<'_>) -> bool;
static GROUND_VOID: OnceLock<GroundVoid> = OnceLock::new();
static GROUND_TICK_BELOW: OnceLock<GroundVoid> = OnceLock::new();

unsafe extern "C" fn ground_tick_below(world: abi::WorldRef, item: abi::EntityRef) -> bool {
    guard("ground item tick below", false, || {
        let (Some(world), Some(item), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(item),
            GROUND_TICK_BELOW.get(),
        ) else {
            return false;
        };
        callback(world, item)
    })
}

unsafe extern "C" fn ground_void(world: abi::WorldRef, item: abi::EntityRef) -> bool {
    guard("ground item void", false, || {
        let (Some(world), Some(item), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(item),
            GROUND_VOID.get(),
        ) else {
            return false;
        };
        callback(world, item)
    })
}

pub struct GroundItemTick<'a> {
    pub id: &'a str,
    pub world: World<'a>,
    pub item: Entity<'a>,
    pub position: [f64; 3],
    pub thrower: Option<[u8; 16]>,
}

type GroundItemTickCallback = fn(GroundItemTick<'_>);
static GROUND_ITEM_TICKS: LazyLock<Mutex<HashMap<String, GroundItemTickCallback>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

unsafe extern "C" fn ground_item_tick(
    world: abi::WorldRef,
    item: abi::EntityRef,
    id: abi::Str,
    position: abi::Vec3,
    thrower: *const [u8; 16],
) {
    guard("ground item tick", (), || {
        let (Some(world), Some(item)) = (World::borrowed(world), Entity::borrowed(item)) else {
            return;
        };
        // SAFETY: the ID and optional UUID are borrowed through the callback.
        let id = unsafe { id.str() };
        let thrower = unsafe { thrower.as_ref() }.copied();
        let callback = GROUND_ITEM_TICKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .copied();
        if let Some(callback) = callback {
            callback(GroundItemTick {
                id,
                world,
                item,
                position: position.0,
                thrower,
            });
        }
    });
}

pub fn require_ground_entities() -> Result<GroundEntities, InterfaceUnavailable> {
    // SAFETY: the original v1 prefix includes on_void.
    unsafe {
        InterfacePrefix::require(
            abi::GROUND_ENTITIES,
            1,
            offset_of!(abi::GroundEntitiesV1, on_tick_below),
        )
    }
    .map(GroundEntities)
}

impl GroundEntities {
    pub fn require_item_tick(self) -> Result<Self, InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::GroundEntitiesV1, on_item_tick))
            .map(|_| self)
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:ground_entities.on_item_tick",
                version: 1,
            })
    }

    /// Observe a staged item once per native tick before physics or removal.
    /// Pass positive infinity to subscribe at every height.
    pub fn on_item_tick(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        max_y_exclusive: f64,
        callback: GroundItemTickCallback,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::GroundEntitiesV1, on_item_tick))
            .ok_or(RegistrationError::InvalidDefinition)?;
        crate::content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        crate::entities::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the checked field and registrar are live, and the ID is borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_item_tick).read())(
                reg.reg,
                abi::Str::new(item.as_bytes()),
                max_y_exclusive,
                ground_item_tick,
            )
        })?;
        GROUND_ITEM_TICKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(item.to_owned(), callback);
        Ok(())
    }

    /// Observe a live item immediately before native void removal. Return true to veto.
    pub fn on_void(
        self,
        reg: &mut Registry<'_>,
        callback: GroundVoid,
    ) -> Result<(), RegistrationError> {
        GROUND_VOID
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration is borrowed and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_void).read())(reg.reg, ground_void)
        })
    }

    pub fn require_tick_below(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::GroundEntitiesV1, on_tick_below))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:ground_entities.on_tick_below",
                version: 1,
            })
    }

    /// Run before the native tick of a dropped item of this ID strictly below `max_y`.
    /// Return true after a successful action to consume the entire dropped stack.
    pub fn on_tick_below(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        max_y: i32,
        callback: GroundVoid,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::GroundEntitiesV1, on_tick_below))
            .ok_or(RegistrationError::InvalidDefinition)?;
        GROUND_TICK_BELOW
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is size checked; the registration and ID are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_tick_below).read())(
                reg.reg,
                crate::s(item),
                max_y,
                ground_tick_below,
            )
        })
    }

    /// IDs of live item entities (or XP orbs when `orbs` is true) intersecting the box.
    pub fn query(self, world: World<'_>, min: [f64; 3], max: [f64; 3], orbs: bool) -> Vec<i32> {
        let mut ids = vec![0; 64];
        loop {
            // SAFETY: the world and writable array are borrowed for the call.
            let count = unsafe {
                ((&raw const (*self.0.ptr).query).read())(
                    world.raw(),
                    abi::Vec3(min),
                    abi::Vec3(max),
                    orbs,
                    ids.as_mut_ptr(),
                    ids.len(),
                )
            };
            if count <= ids.len() {
                ids.truncate(count);
                return ids;
            }
            ids.resize(count, 0);
        }
    }

    /// Remaining pickup delay in ticks, including the never-pickup sentinel (32767).
    pub fn pickup_delay(self, entity: Entity<'_>) -> Option<i32> {
        let mut delay = 0;
        // SAFETY: the entity and output are borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).pickup_delay).read())(entity.raw(), &raw mut delay) }
            .then_some(delay)
    }

    /// Debit an exact count from an unchanged item stack. This is a live operation,
    /// not a durable cross-file transfer; use archive transfers for persistent storage.
    pub fn take_items(
        self,
        entity: Entity<'_>,
        expected: &[u8],
        count: u32,
        allow_finite_delay: bool,
    ) -> bool {
        // SAFETY: the entity and bytes are borrowed for the call.
        unsafe {
            ((&raw const (*self.0.ptr).take_items).read())(
                entity.raw(),
                abi::Str::new(expected),
                count,
                allow_finite_delay,
            )
        }
    }
}

#[cfg(test)]
#[test]
fn ground_item_tick_requires_the_appended_field() {
    let base_size = offset_of!(abi::GroundEntitiesV1, on_item_tick);
    let prefix = |size| {
        GroundEntities(InterfacePrefix {
            ptr: std::ptr::null(),
            size,
        })
    };
    assert!(prefix(base_size).require_item_tick().is_err());
    assert!(
        prefix(base_size + size_of::<usize>() - 1)
            .require_item_tick()
            .is_err()
    );
    assert!(
        prefix(size_of::<abi::GroundEntitiesV1>())
            .require_item_tick()
            .is_ok()
    );
}

#[derive(Clone, Copy)]
pub struct JournaledGroundTake(&'static abi::JournaledGroundTakeV1);

#[derive(Clone, Copy)]
pub struct JournaledGroundArchive(&'static abi::JournaledGroundTakeV1Archive);

#[derive(Clone, Copy)]
pub struct JournaledGroundExperience(&'static abi::JournaledGroundTakeV1Experience);

#[derive(Clone, Copy)]
pub struct JournaledGroundCustody(&'static abi::JournaledGroundTakeV1Custody);

#[derive(Clone, Copy)]
pub struct JournaledGroundItemCustody(&'static abi::JournaledGroundTakeV1ItemCustody);

#[derive(Clone, Copy)]
pub struct JournaledGroundPlaced(&'static abi::JournaledGroundTakeV1Placed);

#[derive(Clone, Copy)]
pub struct JournaledGroundContact(&'static abi::JournaledGroundTakeV1Contact);

#[derive(Clone, Copy)]
pub struct JournaledGroundMultiCell(&'static abi::JournaledGroundTakeV1MultiCell);

pub fn require_journaled_ground_multi_cell()
-> Result<JournaledGroundMultiCell, InterfaceUnavailable> {
    // SAFETY: require the complete appended multi-cell table.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundMultiCell)
}

impl JournaledGroundMultiCell {
    /// Debit one exact stack and update the archive and all loaded cell images
    /// in one decision. Equal images guard unchanged cells. Only set `contact`
    /// after establishing physical contact; remote collection leaves it false.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_item(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        key: crate::saved_data::Key,
        stack: &[u8],
        count: u32,
        expected: &[u8],
        replacement: &[u8],
        contact: bool,
    ) -> bool {
        if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len()) {
            return false;
        }
        let cells = cells
            .iter()
            .map(|cell| abi::ContentEntityEdit {
                position: cell.position,
                state: cell.expected.state,
                incarnation: cell.expected.incarnation,
                expected: abi::Str::new(&cell.expected.nbt),
                replacement: abi::Str::new(cell.replacement),
            })
            .collect::<Vec<_>>();
        // SAFETY: the handles, bounded cell descriptors and bytes are borrowed for this call.
        unsafe {
            (self.0.compare_cells_item)(
                world.raw(),
                entity.raw(),
                cells.as_ptr(),
                cells.len(),
                key.0,
                abi::Str::new(stack),
                count,
                abi::Str::new(expected),
                abi::Str::new(replacement),
                contact,
            )
        }
    }
}

pub fn require_journaled_ground_contact() -> Result<JournaledGroundContact, InterfaceUnavailable> {
    // SAFETY: require the complete appended placed-contact table.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundContact)
}

impl JournaledGroundContact {
    /// Like placed collection, but also admits items with the never-pickup delay.
    /// Call only after establishing physical contact, not for remote pickup.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_item(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        cell: crate::player_transactions::BlockEntityEdit<'_>,
        key: crate::saved_data::Key,
        stack: &[u8],
        count: u32,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        let cell = JournaledGroundPlaced::cell(cell);
        // SAFETY: handles, cell descriptor and bytes are borrowed for this call.
        unsafe {
            (self.0.compare_contact_item)(
                world.raw(),
                entity.raw(),
                &raw const cell,
                key.0,
                abi::Str::new(stack),
                count,
                abi::Str::new(expected),
                abi::Str::new(replacement),
            )
        }
    }
}

pub fn require_journaled_ground_placed() -> Result<JournaledGroundPlaced, InterfaceUnavailable> {
    // SAFETY: require the full append-only placed storage table.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundPlaced)
}

impl JournaledGroundPlaced {
    fn cell(edit: crate::player_transactions::BlockEntityEdit<'_>) -> abi::ContentEntityEdit {
        abi::ContentEntityEdit {
            position: edit.position,
            state: edit.expected.state,
            incarnation: edit.expected.incarnation,
            expected: abi::Str::new(&edit.expected.nbt),
            replacement: abi::Str::new(edit.replacement),
        }
    }

    /// Settle an exact item debit against an archive and the placed carrier.
    /// Pass the original cell NBT as the replacement for a read-only guard.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_item(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        cell: crate::player_transactions::BlockEntityEdit<'_>,
        key: crate::saved_data::Key,
        stack: &[u8],
        count: u32,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        let cell = Self::cell(cell);
        // SAFETY: handles, cell descriptor and bytes are borrowed for this call.
        unsafe {
            (self.0.compare_placed_item)(
                world.raw(),
                entity.raw(),
                &raw const cell,
                key.0,
                abi::Str::new(stack),
                count,
                abi::Str::new(expected),
                abi::Str::new(replacement),
            )
        }
    }

    /// Same exact placed carrier compare for a native experience orb.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_experience(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        cell: crate::player_transactions::BlockEntityEdit<'_>,
        key: crate::saved_data::Key,
        orb: abi::ExperienceOrbSnapshot,
        amount: u64,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        let cell = Self::cell(cell);
        // SAFETY: handles, cell descriptor and bytes are borrowed for this call.
        unsafe {
            (self.0.compare_placed_experience)(
                world.raw(),
                entity.raw(),
                &raw const cell,
                key.0,
                orb,
                amount,
                abi::Str::new(expected),
                abi::Str::new(replacement),
            )
        }
    }
}

pub fn require_journaled_ground_item_custody()
-> Result<JournaledGroundItemCustody, InterfaceUnavailable> {
    // SAFETY: require the complete appended item custody table.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundItemCustody)
}

impl JournaledGroundItemCustody {
    pub fn snapshot(self, player: Entity<'_>) -> Option<GroundCustodySnapshot> {
        JournaledGroundCustody(&self.0.base).snapshot(player)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compare_item(
        self,
        entity: Entity<'_>,
        player: Entity<'_>,
        custody: GroundCustodySnapshot,
        key: crate::saved_data::Key,
        stack: &[u8],
        count: u32,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        // SAFETY: handles, token and bytes remain live during the call.
        unsafe {
            (self.0.compare_guarded_item)(
                entity.raw(),
                player.raw(),
                key.0,
                abi::Str::new(stack),
                count,
                abi::Str::new(expected),
                abi::Str::new(replacement),
                &raw const custody.token,
            )
        }
    }
}

pub struct GroundCustodySnapshot {
    pub inventory: crate::player_transactions::InventorySnapshot,
    token: [u8; 16],
}

pub fn require_journaled_ground_custody() -> Result<JournaledGroundCustody, InterfaceUnavailable> {
    // SAFETY: require the full append-only custody table.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundCustody)
}

impl JournaledGroundCustody {
    pub fn snapshot(self, player: Entity<'_>) -> Option<GroundCustodySnapshot> {
        unsafe extern "C" fn field(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
            // SAFETY: the host borrows the output array and bytes for this call.
            let fields = unsafe { &mut *ctx.cast::<[Option<Vec<u8>>; 44]>() };
            if let Some(field) = usize::try_from(key).ok().and_then(|i| fields.get_mut(i)) {
                *field = Some(unsafe { value.bytes() }.to_vec());
            }
        }
        let mut fields: [Option<Vec<u8>>; 44] = std::array::from_fn(|_| None);
        let sink = abi::Sink {
            ctx: (&raw mut fields).cast(),
            put: field,
        };
        // SAFETY: the player and sink are borrowed during this call.
        if !unsafe { (self.0.snapshot_custody)(player.raw(), sink) } {
            return None;
        }
        let token = fields[43].take()?.try_into().ok()?;
        let selected = fields[42].take()?;
        if selected.len() != 1 || selected[0] > 8 {
            return None;
        }
        let cursor = fields[41].take()?;
        let slots = fields.into_iter().take(41).collect::<Option<Vec<_>>>()?;
        Some(GroundCustodySnapshot {
            inventory: crate::player_transactions::InventorySnapshot {
                slots,
                selected: selected[0],
                cursor,
            },
            token,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compare_experience(
        self,
        entity: Entity<'_>,
        player: Entity<'_>,
        custody: GroundCustodySnapshot,
        key: crate::saved_data::Key,
        orb: abi::ExperienceOrbSnapshot,
        amount: u64,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        // SAFETY: handles, token and bytes remain live during the call.
        unsafe {
            (self.0.compare_guarded_experience)(
                entity.raw(),
                player.raw(),
                key.0,
                orb,
                amount,
                abi::Str::new(expected),
                abi::Str::new(replacement),
                &raw const custody.token,
            )
        }
    }
}

pub fn require_journaled_ground_experience()
-> Result<JournaledGroundExperience, InterfaceUnavailable> {
    // SAFETY: the complete appended experience table is required.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundExperience)
}

pub fn require_journaled_ground_archive() -> Result<JournaledGroundArchive, InterfaceUnavailable> {
    // SAFETY: the complete appended table is required.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundArchive)
}

impl JournaledGroundArchive {
    /// Commit the exact entity debit and opaque archive credit in one journal.
    pub fn compare(
        self,
        entity: Entity<'_>,
        key: crate::saved_data::Key,
        stack: &[u8],
        count: u32,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        // SAFETY: the entity and all bytes are borrowed during the call.
        unsafe {
            (self.0.compare_archive)(
                entity.raw(),
                key.0,
                abi::Str::new(stack),
                count,
                abi::Str::new(expected),
                abi::Str::new(replacement),
            )
        }
    }
}

impl JournaledGroundExperience {
    /// Journal an exact orb debit and the archive replacement together.
    pub fn compare_experience(
        self,
        entity: Entity<'_>,
        key: crate::saved_data::Key,
        orb: abi::ExperienceOrbSnapshot,
        amount: u64,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        // SAFETY: all borrowed inputs remain valid for this call.
        unsafe {
            (self.0.compare_experience)(
                entity.raw(),
                key.0,
                orb,
                amount,
                abi::Str::new(expected),
                abi::Str::new(replacement),
            )
        }
    }
}

pub fn require_journaled_ground_take() -> Result<JournaledGroundTake, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { require_interface(abi::JOURNALED_GROUND_TAKE, 1) }.map(JournaledGroundTake)
}

impl JournaledGroundTake {
    /// Transfer one item into a durable saved-data stack. Empty destination
    /// bytes mean an initialized empty key. A successful call owns the credit;
    /// read the key rather than applying a second increment locally.
    pub fn take_one(
        self,
        entity: Entity<'_>,
        destination: crate::saved_data::Key,
        expected: &[u8],
        expected_destination: &[u8],
    ) -> bool {
        // SAFETY: the entity and both preimages are borrowed for the call.
        unsafe {
            (self.0.take_one)(
                entity.raw(),
                destination.0,
                abi::Str::new(expected),
                abi::Str::new(expected_destination),
            )
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PotionEffect {
    pub id: String,
    pub duration: i32,
    pub amplifier: u8,
}

#[derive(Clone, Copy)]
pub struct ItemInspection(&'static abi::ItemInspectionV1);

#[derive(Clone, Copy)]
pub struct Mending(&'static abi::ItemInspectionV1Mending);

pub fn require_mending() -> Result<Mending, InterfaceUnavailable> {
    // SAFETY: requiring the complete appended table leaves older hosts usable
    // by consumers of the original inspection prefix.
    unsafe { require_interface(abi::ITEM_INSPECTION, 1) }.map(Mending)
}

impl Mending {
    /// Returns a native repair proposal without touching the live inventory.
    /// The caller must commit the original stack and its repair cost together.
    pub fn repair(self, stack: &[u8], max_damage: i32) -> Option<(u32, Vec<u8>)> {
        if !(1..=1024).contains(&max_damage) || stack.is_empty() || stack.len() > MAX_STACK_BYTES {
            return None;
        }
        let mut after = Vec::new();
        // SAFETY: the input bytes and output sink remain live for the call.
        let restored = unsafe {
            (self.0.mending_repair)(
                abi::Str::new(stack),
                max_damage,
                crate::content::sink(&mut after),
            )
        };
        ((1..=max_damage).contains(&restored)
            && !after.is_empty()
            && after.len() <= MAX_STACK_BYTES)
            .then_some((restored as u32, after))
    }
}

#[derive(Clone, Copy)]
pub struct MiningInspection(&'static abi::ItemInspectionV1Mining);

pub fn require_mining_inspection() -> Result<MiningInspection, InterfaceUnavailable> {
    // SAFETY: require the complete size-checked v1 extension.
    unsafe { require_interface(abi::ITEM_INSPECTION, 1) }.map(MiningInspection)
}

impl MiningInspection {
    /// Check the live held stack, or evaluate the candidate with default player state.
    pub fn progress(
        self,
        world: World<'_>,
        player: Entity<'_>,
        pos: crate::Pos,
        state: u32,
        stack: &[u8],
        neutral: bool,
    ) -> Option<f32> {
        // SAFETY: the handles and canonical stack bytes are borrowed for the call.
        let progress = unsafe {
            (self.0.mining_progress)(
                world.raw(),
                player.raw(),
                pos,
                state,
                abi::Str::new(stack),
                neutral,
            )
        };
        progress.is_finite().then_some(progress)
    }
}

pub fn require_inspection() -> Result<ItemInspection, InterfaceUnavailable> {
    // SAFETY: this is the complete published inspection table.
    unsafe { require_interface(abi::ITEM_INSPECTION, 1) }.map(ItemInspection)
}

impl ItemInspection {
    pub fn food(self, stack: &[u8]) -> Option<FoodInfo> {
        let mut info = FoodInfo::default();
        // SAFETY: stack and output are live for the synchronous call.
        unsafe { (self.0.food)(abi::Str::new(stack), &raw mut info) }.then_some(info)
    }

    pub fn hunger(self, player: Entity<'_>) -> Option<HungerInfo> {
        let mut info = HungerInfo::default();
        // SAFETY: player and output are live for the synchronous call.
        unsafe { (self.0.hunger)(player.raw(), &raw mut info) }.then_some(info)
    }

    pub fn tool(self, stack: &[u8], state: u32) -> Option<ToolInfo> {
        let mut info = ToolInfo::default();
        // SAFETY: stack and output are live for the synchronous call.
        unsafe { (self.0.tool)(abi::Str::new(stack), state, &raw mut info) }.then_some(info)
    }

    pub fn potion_effects(self, stack: &[u8]) -> Option<Vec<PotionEffect>> {
        unsafe extern "C" fn collect(
            ctx: *mut std::ffi::c_void,
            id: abi::Str,
            duration: i32,
            amplifier: u8,
        ) {
            // SAFETY: the host invokes synchronously with the caller's Vec and a borrowed id.
            let effects = unsafe { &mut *ctx.cast::<Vec<PotionEffect>>() };
            effects.push(PotionEffect {
                id: unsafe { id.str() }.to_owned(),
                duration,
                amplifier,
            });
        }
        let mut effects = Vec::<PotionEffect>::new();
        // SAFETY: both the vector and input stack remain live during callbacks.
        unsafe { (self.0.potion_effects)(abi::Str::new(stack), (&raw mut effects).cast(), collect) }
            .then_some(effects)
    }
}

type Table = abi::ItemStacksV1Match;

// Fields appended after the first ABI 1 release, each checked on its own.
const COMPONENT: usize = offset_of!(Table, base.base.base.base.base.component);
const FUEL: usize = offset_of!(Table, base.base.base.base.fuel);
const MAX_ENCHANTMENT: usize = offset_of!(Table, base.base.base.has_maxed_enchantment);
const DAMAGE: usize = offset_of!(Table, base.base.damage);
const PORTABLE: usize = offset_of!(Table, base.portable_block_entity);
const PICKUP: usize = offset_of!(Table, base.take_one);
const SPAWN_WITH_FLAGS: usize = offset_of!(Table, spawn_with_flags);

#[derive(Clone, Copy)]
pub struct ItemStacks(InterfacePrefix<Table>);

pub fn require() -> Result<ItemStacks, InterfaceUnavailable> {
    // SAFETY: this is the latest table type for moddedmc:item_stacks v1; fields past the original
    // release are read only after `upto` checks the host's copy reaches them.
    unsafe { InterfacePrefix::require(abi::ITEM_STACKS, 1, abi::ITEM_STACKS_V1_BASE_SIZE) }
        .map(ItemStacks)
}

/// Opt-in durable ground drops from a registered saved-data owner.
#[derive(Clone, Copy)]
pub struct ArchiveSpawn(&'static abi::GroundArchiveSpawnV1);

pub fn require_archive_spawn() -> Result<ArchiveSpawn, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { require_interface(abi::GROUND_ARCHIVE_SPAWN, 1) }.map(ArchiveSpawn)
}

impl ArchiveSpawn {
    /// Commit the exact source archive debit and queue one persistent item entity.
    /// The caller owns accounting in the opaque archive image. True means the
    /// drop is durably queued, not necessarily visible yet. Do not debit again.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        self,
        world: World<'_>,
        position: [f64; 3],
        motion: [f64; 3],
        offered: &[u8],
        key: crate::saved_data::Key,
        archive_before: &[u8],
        archive_after: &[u8],
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: key.0,
            expected_present: true,
            expected: abi::Str::new(archive_before),
            replacement: abi::Str::new(archive_after),
        };
        // SAFETY: the world and borrowed stack and archive bytes live through the call.
        unsafe {
            (self.0.spawn)(
                world.raw(),
                abi::Vec3(position),
                abi::Vec3(motion),
                abi::Str::new(offered),
                &raw const archive,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct GroundItemOutputs(&'static abi::GroundItemOutputsV1);

pub fn require_ground_item_outputs() -> Result<GroundItemOutputs, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { require_interface(abi::GROUND_ITEM_OUTPUTS, 1) }.map(GroundItemOutputs)
}

impl GroundItemOutputs {
    /// Compare and replace one live item stack and queue all additional drops.
    /// An empty replacement retires the source entity. False means no commit.
    pub fn replace(
        self,
        source: Entity<'_>,
        expected: &[u8],
        replacement: &[u8],
        drops: &[(&[u8], [f64; 3])],
    ) -> bool {
        if drops.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        let drops: Vec<_> = drops
            .iter()
            .map(|(stack, motion)| abi::GroundItemDrop {
                stack: abi::Str::new(stack),
                motion: abi::Vec3(*motion),
            })
            .collect();
        // SAFETY: the live source and all borrowed images outlive the call.
        unsafe {
            (self.0.replace)(
                source.raw(),
                abi::Str::new(expected),
                abi::Str::new(replacement),
                drops.as_ptr(),
                drops.len(),
            )
        }
    }
}

impl ItemStacks {
    /// The original table, which every host has.
    fn base(self) -> *const abi::ItemStacksV1 {
        // SAFETY: the base table starts the allocation and `require` checked its size.
        unsafe { &raw const (*self.0.ptr).base.base.base.base.base }
    }

    /// Apply vanilla durability wear, including Unbreaking. Empty bytes indicate a broken stack.
    pub fn damage(self, stack: &[u8], amount: i32) -> Option<Vec<u8>> {
        let table = self.0.upto(DAMAGE)?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the size check covers the field; stack and sink are borrowed for the call.
        unsafe {
            ((&raw const (*table).base.base.damage).read())(abi::Str::new(stack), amount, sink)
        }
        .then_some(data)
    }

    pub fn require_pickup(self) -> Result<(), InterfaceUnavailable> {
        self.0.upto(PICKUP).map(|_| ()).ok_or(InterfaceUnavailable {
            name: "moddedmc:item_stacks.take_one",
            version: 1,
        })
    }

    pub fn thrower(self, entity: Entity<'_>) -> Option<[u8; 16]> {
        let table = self.0.upto(PICKUP)?;
        let mut uuid = [0; 16];
        // SAFETY: the entity and output are borrowed for the call.
        unsafe { ((&raw const (*table).base.thrower).read())(entity.raw(), &raw mut uuid) }
            .then_some(uuid)
    }

    pub fn take_one(self, entity: Entity<'_>, expected: &[u8]) -> Option<Vec<u8>> {
        let table = self.0.upto(PICKUP)?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the entity, expected bytes and sink are borrowed for the call.
        unsafe {
            ((&raw const (*table).base.take_one).read())(
                entity.raw(),
                abi::Str::new(expected),
                sink,
            )
        }
        .then_some(data)
    }

    pub fn require_damage(self) -> Result<(), InterfaceUnavailable> {
        self.0.upto(DAMAGE).map(|_| ()).ok_or(InterfaceUnavailable {
            name: "moddedmc:item_stacks.damage",
            version: 1,
        })
    }

    pub fn require_portable_block_entity(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(PORTABLE)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:item_stacks.portable_block_entity",
                version: 1,
            })
    }

    /// Attach full saved custom block entity NBT to a matching single block item.
    /// Normal placement restores it at the new position. Does not remove the source.
    pub fn portable_block_entity(self, stack: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
        let table = self.0.upto(PORTABLE)?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the prefix covers the field, inputs and sink are borrowed synchronously.
        unsafe {
            ((&raw const (*table).base.portable_block_entity).read())(
                abi::Str::new(stack),
                abi::Str::new(saved),
                sink,
            )
        }
        .then_some(data)
    }
    /// The stack an item entity carries; `None` for other entities.
    pub fn entity_stack(self, entity: Entity<'_>) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the entity is live and the sink collects into the local Vec synchronously.
        unsafe { ((&raw const (*self.base()).entity_stack).read())(entity.raw(), sink) }
            .then_some(data)
    }

    /// Replace an item entity's stack; an empty stack discards the entity.
    pub fn set_entity_stack(self, entity: Entity<'_>, stack: &[u8]) -> bool {
        // SAFETY: the entity and bytes are borrowed for the call.
        unsafe {
            ((&raw const (*self.base()).set_entity_stack).read())(
                entity.raw(),
                abi::Str::new(stack),
            )
        }
    }

    /// Drop `stack` as an item entity moving at `motion`, with the default pickup delay.
    pub fn spawn(
        self,
        world: World<'_>,
        position: [f64; 3],
        motion: [f64; 3],
        stack: &[u8],
    ) -> Option<i32> {
        // SAFETY: the world and bytes are borrowed for the call.
        let id = unsafe {
            ((&raw const (*self.base()).spawn).read())(
                world.raw(),
                abi::Vec3(position),
                abi::Vec3(motion),
                abi::Str::new(stack),
            )
        };
        (id != 0).then_some(id)
    }

    /// Drop `stack` at the supplied position and motion with optional glowing and finite
    /// extended lifetime. Gravity and the default pickup delay remain unchanged.
    /// `flags` accepts `item_entity_flags::GLOWING` and `EXTENDED_LIFETIME`.
    pub fn spawn_with_flags(
        self,
        world: World<'_>,
        position: [f64; 3],
        motion: [f64; 3],
        stack: &[u8],
        flags: u8,
    ) -> Option<i32> {
        let table = self.0.upto(SPAWN_WITH_FLAGS)?;
        // SAFETY: the field is size checked; world, stack and vectors are borrowed for the call.
        let id = unsafe {
            ((&raw const (*table).spawn_with_flags).read())(
                world.raw(),
                abi::Vec3(position),
                abi::Vec3(motion),
                abi::Str::new(stack),
                flags,
            )
        };
        (id != 0).then_some(id)
    }

    /// `None` when the host can't read the stack.
    pub fn info(self, stack: &[u8]) -> Option<StackInfo> {
        let mut info = StackInfo::default();
        // SAFETY: the bytes are borrowed for the call and the output is a local.
        unsafe { ((&raw const (*self.base()).info).read())(abi::Str::new(stack), &raw mut info) }
            .then_some(info)
    }

    /// Requires the functions appended after the first release, in `Mod::start`.
    pub fn require_extension(self, extension: StacksExtension) -> Result<(), InterfaceUnavailable> {
        let field = match extension {
            StacksExtension::Component => COMPONENT,
            StacksExtension::Fuel => FUEL,
            StacksExtension::Match => offset_of!(Table, in_tag),
            StacksExtension::RegistryId => offset_of!(Table, registry_id),
            StacksExtension::RegistryName => offset_of!(Table, registry_name),
            StacksExtension::CraftingRemainder => offset_of!(Table, crafting_remainder),
            StacksExtension::ComponentsEmpty => offset_of!(Table, components_empty),
            StacksExtension::SpawnWithFlags => SPAWN_WITH_FLAGS,
        };
        if self.0.upto(field).is_some() {
            Ok(())
        } else {
            Err(InterfaceUnavailable {
                name: match extension {
                    StacksExtension::Component => "moddedmc:item_stacks.component",
                    StacksExtension::Fuel => "moddedmc:item_stacks.fuel",
                    StacksExtension::Match => "moddedmc:item_stacks.match",
                    StacksExtension::RegistryId => "moddedmc:item_stacks.registry_id",
                    StacksExtension::RegistryName => "moddedmc:item_stacks.registry_name",
                    StacksExtension::CraftingRemainder => "moddedmc:item_stacks.crafting_remainder",
                    StacksExtension::ComponentsEmpty => "moddedmc:item_stacks.components_empty",
                    StacksExtension::SpawnWithFlags => "moddedmc:item_stacks.spawn_with_flags",
                },
                version: 1,
            })
        }
    }

    /// The stack's effective component (patch over item defaults) as `{value: <component>}`
    /// named-root NBT, empty for a unit component. `None` when absent or on a server without
    /// `StacksExtension::Component`.
    pub fn component(self, stack: &[u8], component: &str) -> Option<Vec<u8>> {
        let table = self.0.upto(COMPONENT)?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the size check covers the appended field; the inputs are borrowed and the
        // sink collects into the local Vec for the call.
        unsafe {
            ((&raw const (*table).base.base.base.base.base.component).read())(
                abi::Str::new(stack),
                abi::Str::new(component.as_bytes()),
                sink,
            )
        }
        .then_some(data)
    }

    /// Effective regular furnace burn time and the item's crafting remainder.
    pub fn fuel(self, stack: &[u8]) -> Option<(u32, Vec<u8>)> {
        let table = self.0.upto(FUEL)?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the size check covers the field; stack and sink are borrowed for the call.
        let ticks = unsafe {
            ((&raw const (*table).base.base.base.base.fuel).read())(abi::Str::new(stack), sink)
        };
        (ticks > 0).then_some((ticks, data))
    }

    /// Whether a stack has an applied enchantment at or above its defined maximum.
    /// Returns false when the host lacks the appended operation.
    pub fn has_maxed_enchantment(self, stack: &[u8]) -> bool {
        // SAFETY: the size check covers the field; the stack is borrowed for the call.
        self.0.upto(MAX_ENCHANTMENT).is_some_and(|table| unsafe {
            ((&raw const (*table).base.base.base.has_maxed_enchantment).read())(abi::Str::new(
                stack,
            ))
        })
    }

    /// Compare effective native components ignoring damage values, and/or compare damage.
    /// Item identity is deliberately independent of this comparison.
    pub fn matches_components(
        self,
        a: &[u8],
        b: &[u8],
        components: bool,
        damage: bool,
    ) -> Option<bool> {
        let table = self.0.upto(offset_of!(Table, match_components))?;
        // SAFETY: the field is size-checked and both byte slices are borrowed.
        match unsafe {
            ((&raw const (*table).match_components).read())(
                abi::Str::new(a),
                abi::Str::new(b),
                components,
                damage,
            )
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Current native item tag membership, including datapack additions.
    pub fn in_tag(self, stack: &[u8], tag: &str) -> Option<bool> {
        let table = self.0.upto(offset_of!(Table, in_tag))?;
        // SAFETY: the field is size-checked and inputs are borrowed.
        match unsafe {
            ((&raw const (*table).in_tag).read())(
                abi::Str::new(stack),
                abi::Str::new(tag.as_bytes()),
            )
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// The live numeric ID of a canonical namespaced item identifier, independent of its carrier.
    /// Returns None for an unknown item or a host without the appended operation.
    pub fn registry_id(self, item: &str) -> Option<u32> {
        let table = self.0.upto(offset_of!(Table, registry_id))?;
        // SAFETY: the field is size-checked and the item identifier is borrowed for the call.
        let id =
            unsafe { ((&raw const (*table).registry_id).read())(abi::Str::new(item.as_bytes())) };
        u32::try_from(id).ok()
    }

    /// Resolve a live numeric registry ID to its canonical namespaced item identifier.
    /// Returns None for an unknown ID or a host without the appended operation.
    pub fn registry_name(self, id: u32) -> Option<String> {
        let table = self.0.upto(offset_of!(Table, registry_name))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is size-checked and the sink borrows data for the call.
        unsafe { ((&raw const (*table).registry_name).read())(id, sink) }
            .then(|| String::from_utf8(data).ok())
            .flatten()
    }

    /// Native crafting remainder as a saved stack. Empty or unsupported returns None.
    pub fn crafting_remainder(self, stack: &[u8]) -> Option<Vec<u8>> {
        let table = self.0.upto(offset_of!(Table, crafting_remainder))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is size-checked and the input and sink are borrowed.
        unsafe { ((&raw const (*table).crafting_remainder).read())(abi::Str::new(stack), sink) }
            .then_some(data)
    }

    /// Test the effective component map, including item defaults and removals.
    pub fn components_empty(self, stack: &[u8]) -> Option<bool> {
        let table = self.0.upto(offset_of!(Table, components_empty))?;
        // SAFETY: the appended field is size-checked and the stack is borrowed.
        match unsafe { ((&raw const (*table).components_empty).read())(abi::Str::new(stack)) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

/// Item stack functions added after the first ABI 1 release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StacksExtension {
    Component,
    Fuel,
    Match,
    RegistryId,
    RegistryName,
    CraftingRemainder,
    ComponentsEmpty,
    SpawnWithFlags,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_id_requires_appended_field() {
        let old = ItemStacks(InterfacePrefix {
            ptr: std::ptr::null(),
            size: offset_of!(Table, registry_id),
        });
        assert!(old.require_extension(StacksExtension::Match).is_ok());
        assert!(old.require_extension(StacksExtension::RegistryId).is_err());
        assert_eq!(old.registry_id("minecraft:paper"), None);
        let forward_only = ItemStacks(InterfacePrefix {
            ptr: std::ptr::null(),
            size: offset_of!(Table, registry_name),
        });
        assert!(
            forward_only
                .require_extension(StacksExtension::RegistryId)
                .is_ok()
        );
        assert!(
            forward_only
                .require_extension(StacksExtension::RegistryName)
                .is_err()
        );
        assert_eq!(forward_only.registry_name(0), None);
    }

    #[test]
    fn spawn_with_flags_requires_its_appended_field() {
        let before_spawn_options = ItemStacks(InterfacePrefix {
            ptr: std::ptr::null(),
            size: SPAWN_WITH_FLAGS,
        });
        assert!(
            before_spawn_options
                .require_extension(StacksExtension::ComponentsEmpty)
                .is_ok()
        );
        assert!(
            before_spawn_options
                .require_extension(StacksExtension::SpawnWithFlags)
                .is_err()
        );

        let with_spawn_options = ItemStacks(InterfacePrefix {
            ptr: std::ptr::null(),
            size: size_of::<Table>(),
        });
        assert!(
            with_spawn_options
                .require_extension(StacksExtension::SpawnWithFlags)
                .is_ok()
        );
    }
}

#[derive(Clone, Copy)]
pub struct Displays(&'static abi::DisplaysV1);

pub fn require_displays() -> Result<Displays, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:displays v1.
    unsafe { require_interface(abi::DISPLAYS, 1) }.map(Displays)
}

impl Displays {
    /// A client-side item display that is never saved. Returns its id.
    pub fn spawn_item(self, world: World<'_>, stack: &[u8], display: &ItemDisplay) -> Option<i32> {
        // SAFETY: the world, bytes and display are borrowed for the call.
        let id = unsafe { (self.0.spawn_item)(world.raw(), abi::Str::new(stack), display) };
        (id != 0).then_some(id)
    }

    /// False when `id` is gone, for example because its chunk unloaded.
    pub fn update(self, world: World<'_>, id: i32, display: &ItemDisplay) -> bool {
        // SAFETY: the world and display are borrowed for the call.
        unsafe { (self.0.update)(world.raw(), id, display) }
    }

    pub fn set_item(self, world: World<'_>, id: i32, stack: &[u8]) -> bool {
        // SAFETY: the world and bytes are borrowed for the call.
        unsafe { (self.0.set_item)(world.raw(), id, abi::Str::new(stack)) }
    }

    pub fn remove(self, world: World<'_>, id: i32) {
        // SAFETY: the world is borrowed for the call.
        unsafe { (self.0.remove)(world.raw(), id) }
    }
}

#[derive(Clone, Copy)]
pub struct ItemDisplayAlternatives(&'static abi::ItemDisplayAlternativesV1);

/// Require the transient item display alternative interface.
pub fn require_item_display_alternatives() -> Result<ItemDisplayAlternatives, InterfaceUnavailable>
{
    // SAFETY: this is the published table type for moddedmc:item_display_alternatives v1.
    unsafe { require_interface(abi::ITEM_DISPLAY_ALTERNATIVES, 1) }.map(ItemDisplayAlternatives)
}

impl ItemDisplayAlternatives {
    /// Attach an alternate pose to a visual copy of an item stack.
    /// Use the result as a transient display stack.
    pub fn decorate(
        self,
        stack: &[u8],
        preference: &str,
        alternative: &ItemDisplayAlternative,
    ) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        // SAFETY: the inputs and byte sink are borrowed for this call.
        unsafe {
            (self.0.decorate)(
                abi::Str::new(stack),
                preference.into(),
                alternative,
                crate::content::sink(&mut bytes),
            )
        }
        .then_some(bytes)
    }
}

#[derive(Clone, Copy)]
pub struct ItemBillboards(&'static abi::DisplaysV1ItemBillboard);

pub fn require_item_billboards() -> Result<ItemBillboards, InterfaceUnavailable> {
    // SAFETY: the extension is a size-checked suffix of the published v1 table.
    unsafe { require_interface(abi::DISPLAYS, 1) }.map(ItemBillboards)
}

impl ItemBillboards {
    /// Change a transient item display's vanilla billboard constraint.
    pub fn set(self, world: World<'_>, id: i32, mode: u8) -> bool {
        // SAFETY: the world is borrowed for the call.
        unsafe { (self.0.set_item_billboard)(world.raw(), id, mode) }
    }
}

#[derive(Clone, Copy)]
pub struct ItemInterpolation(&'static abi::DisplaysV1ItemInterpolation);

pub fn require_item_interpolation() -> Result<ItemInterpolation, InterfaceUnavailable> {
    // SAFETY: the extension is a size-checked suffix of the published v1 table.
    unsafe { require_interface(abi::DISPLAYS, 1) }.map(ItemInterpolation)
}

impl ItemInterpolation {
    /// Update a live item display in this world and start a fresh transform blend.
    /// `duration` is independent of the position interpolation in `display`.
    pub fn update(self, world: World<'_>, id: i32, display: &ItemDisplay, duration: i32) -> bool {
        // SAFETY: world and display are borrowed for the call; the suffix is present.
        unsafe { (self.0.update_item_interpolated)(world.raw(), id, display, duration) }
    }
}

#[derive(Clone, Copy)]
pub struct TextDisplays(&'static abi::DisplaysV1Text);

#[derive(Clone, Copy)]
pub struct ItemTransforms(&'static abi::DisplaysV1ItemTransform);

pub fn require_item_transforms() -> Result<ItemTransforms, InterfaceUnavailable> {
    // SAFETY: the complete appended table is required.
    unsafe { require_interface(abi::DISPLAYS, 1) }.map(ItemTransforms)
}

impl ItemTransforms {
    /// Spawn an unsaved item display anchored at the given position, with independent scale and translation.
    pub fn spawn(
        self,
        world: World<'_>,
        stack: &[u8],
        transform: &abi::BlockDisplay,
        context: u8,
    ) -> Option<i32> {
        // SAFETY: all arguments are borrowed for this call.
        let id = unsafe {
            (self.0.spawn_item_transformed)(world.raw(), abi::Str::new(stack), transform, context)
        };
        (id != 0).then_some(id)
    }
}

pub fn require_text_displays() -> Result<TextDisplays, InterfaceUnavailable> {
    // SAFETY: the full extended v1 table is required; older hosts reject it.
    unsafe { require_interface(abi::DISPLAYS, 1) }.map(TextDisplays)
}

impl TextDisplays {
    pub fn spawn(
        self,
        world: World<'_>,
        text: &str,
        color: u32,
        display: &TextDisplay,
    ) -> Option<TextDisplayHandle> {
        let mut id = TextDisplayHandle::default();
        // SAFETY: world, text, display and output are borrowed for the call.
        unsafe {
            (self.0.spawn_text)(
                world.raw(),
                abi::Str::new(text.as_bytes()),
                color,
                display,
                &mut id,
            )
        }
        .then_some(id)
    }

    pub fn update(self, world: World<'_>, id: TextDisplayHandle, display: &TextDisplay) -> bool {
        // SAFETY: world and display are borrowed for the call.
        unsafe { (self.0.update_text)(world.raw(), id, display) }
    }

    pub fn set_text(self, world: World<'_>, id: TextDisplayHandle, text: &str, color: u32) -> bool {
        // SAFETY: world and text are borrowed for the call.
        unsafe { (self.0.set_text)(world.raw(), id, abi::Str::new(text.as_bytes()), color) }
    }

    pub fn remove(self, world: World<'_>, id: TextDisplayHandle) -> bool {
        // SAFETY: world is borrowed for the call.
        unsafe { (self.0.remove_text)(world.raw(), id) }
    }
}
