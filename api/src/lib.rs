//! Rust SDK for moddedMC-rust mods.
//!
//! A mod is a `cdylib` that implements [`Mod`] and calls [`export_mod!`]. It talks to the server
//! only through the stable C ABI in [`abi`], so it does not contain the server and does not have
//! to be rebuilt when the server is. Package it with `scripts\pack-mod.ps1` and drop the `.mmc`
//! file into the server's `mods/` folder.
//!
//! ```ignore
//! struct Hello;
//! impl moddedmc_api::Mod for Hello {
//!     fn register(&self, r: &mut moddedmc_api::Registry<'_>) -> Result<(), moddedmc_api::RegistrationError> {
//!         r.add_command("hello", "Says hello", 0)
//!     }
//!     fn command(&self, _tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
//!         command.reply("Hello!");
//!         1
//!     }
//! }
//! moddedmc_api::export_mod!(Hello);
//! ```

pub mod abi;
pub mod anvil;
pub mod arrow_recovery;
pub mod block_break_progress;
pub mod block_displays;
pub mod block_entity_presentation;
pub mod block_fire;
pub mod block_light;
pub mod block_output;
pub mod block_path;
pub mod block_physics;
pub mod block_ticks;
pub mod block_tooltips;
pub mod boat_physics;
pub mod brewing;
pub mod carried_item_ticks;
pub mod catalogue_panel;
pub mod chunks;
pub mod client_presentation;
pub mod commands;
pub mod connectionless_player;
pub mod container_conversion;
pub mod container_loot;
pub mod containers;
pub mod content;
pub mod crafting;
pub mod effects;
pub mod enchantments;
pub mod entities;
pub mod equipment;
pub mod fluid_world;
pub mod guide;
pub mod hotbar_placement;
pub mod interaction;
pub mod inventory_menu;
pub mod item_input;
pub mod items;
pub mod lifecycle;
pub mod lightning;
pub mod living_death;
pub mod living_knockback;
pub mod loaded_volume;
pub mod managed_recipe_book;
pub mod managed_recipe_transfer;
pub mod mob_ai;
pub mod mob_replacement;
pub mod mobs;
pub mod multi_entity_cas;
pub mod named_actor_presentation;
pub mod native_block_rules;
pub mod native_entity;
pub mod native_item_use;
pub mod native_minecarts;
pub mod native_mobs;
pub mod native_screen;
pub mod placement_presentation;
pub mod player_actions;
pub mod player_block_mining;
pub mod player_block_placements;
pub mod player_damage;
pub mod player_death;
pub mod player_swing;
pub mod player_transactions;
pub mod private_container;
pub mod private_mesh;
pub mod projectile_world;
pub mod recipe_selection;
pub mod remote_view;
pub mod resources;
pub mod saved_data;
pub mod scoreboard;
pub mod services;
pub mod spawner_ticks;
pub mod stack_interactions;
pub mod stacks;
pub mod structure_cells;
pub mod tags;
pub mod target_primary_melee;
pub mod text_localization;
pub mod vanilla_target_melee;
pub mod villager_trades;
pub mod wandering_trades;
pub mod weathering_copper;
pub mod world;
pub mod world_lifecycle;
pub mod world_mesh;
pub mod world_points;
pub mod worldgen_biomes;
pub mod worldgen_block_entities;
pub mod worldgen_configured_features;
pub mod worldgen_environment;
pub mod worldgen_features;
mod worldgen_groups;
pub mod worldgen_lookup;
pub mod worldgen_piece_chests;
pub mod worldgen_procedural_structures;
pub mod worldgen_sampling;
pub mod worldgen_structure_replacements;
pub mod worn_armor;

use std::{
    collections::HashMap,
    ffi::c_void,
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{
        OnceLock, RwLock,
        atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering},
    },
};

pub use abi::{ABI_VERSION, Pos};

impl Pos {
    #[must_use]
    pub fn from_coords(coords: [f64; 3]) -> Self {
        Self {
            x: coords[0].floor() as i32,
            y: coords[1].floor() as i32,
            z: coords[2].floor() as i32,
        }
    }

    #[must_use]
    pub fn center(self) -> [f64; 3] {
        [
            f64::from(self.x) + 0.5,
            f64::from(self.y) + 0.5,
            f64::from(self.z) + 0.5,
        ]
    }

    #[must_use]
    pub const fn offset(self, x: i32, y: i32, z: i32) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            z: self.z + z,
        }
    }
}
use abi::{HostApi, ModApi, PlayerRef, Reg, Sink, Str, code};

static HOST: AtomicPtr<HostApi> = AtomicPtr::new(std::ptr::null_mut());

// Positive cache of process-lifetime host/service interface tables keyed by name and version.
// Only non-null tables are cached so interfaces registered later during startup are still found.
type InterfaceCache = HashMap<Box<str>, Vec<(u32, usize, usize)>>;
static INTERFACE_CACHE: OnceLock<RwLock<InterfaceCache>> = OnceLock::new();

const FAST_CACHE_SLOTS: usize = 512;

struct FastInterfaceSlot {
    name_ptr: AtomicUsize,
    name_len: AtomicUsize,
    version: AtomicU32,
    size: AtomicUsize,
    ptr: AtomicPtr<c_void>,
}

impl FastInterfaceSlot {
    const fn empty() -> Self {
        Self {
            name_ptr: AtomicUsize::new(0),
            name_len: AtomicUsize::new(0),
            version: AtomicU32::new(0),
            size: AtomicUsize::new(0),
            ptr: AtomicPtr::new(std::ptr::null_mut()),
        }
    }
}

static FAST_INTERFACE_CACHE: [FastInterfaceSlot; FAST_CACHE_SLOTS] =
    [const { FastInterfaceSlot::empty() }; FAST_CACHE_SLOTS];

#[inline]
fn fast_slot_index(name: &'static str, version: u32) -> usize {
    let h = (name.as_ptr() as usize).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (version as usize).wrapping_mul(0x517C_C1B7_2722_0A95);
    (h ^ (h >> 16)) & (FAST_CACHE_SLOTS - 1)
}

#[inline]
fn fast_cached_interface(name: &'static str, version: u32) -> Option<(*const c_void, usize)> {
    let base = fast_slot_index(name, version);
    let nptr = name.as_ptr() as usize;
    let nlen = name.len();
    for probe in 0..2 {
        let slot = &FAST_INTERFACE_CACHE[(base + probe) & (FAST_CACHE_SLOTS - 1)];
        let ptr = slot.ptr.load(Ordering::Acquire);
        if !ptr.is_null()
            && slot.name_ptr.load(Ordering::Relaxed) == nptr
            && slot.name_len.load(Ordering::Relaxed) == nlen
            && slot.version.load(Ordering::Relaxed) == version
        {
            return Some((ptr.cast_const(), slot.size.load(Ordering::Relaxed)));
        }
    }
    None
}

fn fast_cache_insert(name: &'static str, version: u32, ptr: *const c_void, size: usize) {
    if ptr.is_null() {
        return;
    }
    let lock = INTERFACE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let Ok(_guard) = lock.write() else {
        return;
    };
    let base = fast_slot_index(name, version);
    let nptr = name.as_ptr() as usize;
    let nlen = name.len();
    for probe in 0..2 {
        let slot = &FAST_INTERFACE_CACHE[(base + probe) & (FAST_CACHE_SLOTS - 1)];
        let existing = slot.ptr.load(Ordering::Relaxed);
        if existing.is_null() {
            slot.name_ptr.store(nptr, Ordering::Relaxed);
            slot.name_len.store(nlen, Ordering::Relaxed);
            slot.version.store(version, Ordering::Relaxed);
            slot.size.store(size, Ordering::Relaxed);
            slot.ptr.store(ptr.cast_mut(), Ordering::Release);
            return;
        }
        if slot.name_ptr.load(Ordering::Relaxed) == nptr
            && slot.name_len.load(Ordering::Relaxed) == nlen
            && slot.version.load(Ordering::Relaxed) == version
        {
            return;
        }
    }
}

fn cached_interface(name: &str, version: u32) -> Option<(*const c_void, usize)> {
    let cache = INTERFACE_CACHE.get()?.read().ok()?;
    let entries = cache.get(name)?;
    entries
        .iter()
        .find(|(v, _, _)| *v == version)
        .map(|(_, ptr, size)| (*ptr as *const c_void, *size))
}

fn cache_interface(name: &str, version: u32, ptr: *const c_void, size: usize) {
    let lock = INTERFACE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(mut cache) = lock.write() {
        let entries = cache.entry(Box::from(name)).or_default();
        if !entries.iter().any(|(v, _, _)| *v == version) {
            entries.push((version, ptr as usize, size));
        }
    }
}

// Read individual fields. An older ABI 1 server owns only the published prefix.
macro_rules! host_field {
    ($field:ident) => {{
        let host = $crate::HOST.load(std::sync::atomic::Ordering::Acquire);
        assert!(
            !host.is_null(),
            "moddedmc: host API used before the mod was loaded"
        );
        // SAFETY: export checks the prefix size, and callers check any appended field.
        (&raw const (*host).$field).read()
    }};
}

fn s(text: &str) -> Str {
    Str::from(text)
}

pub fn info(message: &str) {
    // SAFETY: host functions accept any borrowed string.
    unsafe { (host_field!(log))(abi::level::INFO, s(message)) }
}
pub fn warn(message: &str) {
    // SAFETY: as above.
    unsafe { (host_field!(log))(abi::level::WARN, s(message)) }
}
pub fn error(message: &str) {
    // SAFETY: as above.
    unsafe { (host_field!(log))(abi::level::ERROR, s(message)) }
}

/// `<server>/config/<mod id>`, already created.
pub fn data_dir() -> &'static Path {
    // SAFETY: the host documents `data_dir` as static.
    Path::new(unsafe { host_field!(data_dir).str() })
}

/// Server ticks since start.
pub fn tick_count() -> u64 {
    // SAFETY: no arguments.
    unsafe { (host_field!(tick_count))() }
}

/// Loaded dimensions, e.g. `minecraft:overworld`.
pub fn dimensions() -> impl Iterator<Item = &'static str> {
    // SAFETY: the host documents dimension names as static.
    (0..)
        .map(|i| unsafe { (host_field!(dimension))(i).str() })
        .take_while(|d| !d.is_empty())
}

/// A required interface is missing, or its table is shorter than this SDK needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterfaceUnavailable {
    pub name: &'static str,
    pub version: u32,
}

impl std::fmt::Display for InterfaceUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "missing required interface {} version {}",
            self.name, self.version
        )
    }
}

impl std::error::Error for InterfaceUnavailable {}

/// # Safety
/// T must be the published table for this name/version, starting with a usize size.
unsafe fn require_interface<T>(
    name: &'static str,
    version: u32,
) -> Result<&'static T, InterfaceUnavailable> {
    // SAFETY: forwarded from the caller; the full table size is required.
    let table = unsafe { InterfacePrefix::<T>::require(name, version, size_of::<T>())? };
    // SAFETY: the caller identifies T and the size check covers the whole table.
    Ok(unsafe { &*table.ptr })
}

fn managed_cooking_awards_v1() -> Option<&'static abi::ManagedCookingAwardsV1> {
    let host = HOST.load(Ordering::Acquire);
    // SAFETY: export installs a process-lifetime HostApi with its published header.
    unsafe { lookup_managed_cooking_awards_v1(host) }
}

fn managed_cooking_awards_v2() -> Option<&'static abi::ManagedCookingAwardsV2> {
    let host = HOST.load(Ordering::Acquire);
    // SAFETY: export installs a process-lifetime HostApi with its published header.
    unsafe { lookup_managed_cooking_awards_v2(host) }
}

/// The fixed cooking-awards tables have no leading size word. Do not read or
/// cache one. Versions 1 and 2 share the fixed layout but differ in semantics.
///
/// # Safety
/// If non-null, `host` must be aligned storage with an initialized, readable
/// `size` field. When that size advertises the complete `get_interface` field,
/// it must contain an initialized valid callback returning the published static
/// table for the exact name/version, or null. Only the typed fixed-version
/// wrappers below interpret the returned pointer.
unsafe fn lookup_fixed_cooking_awards(host: *const HostApi, version: u32) -> *const c_void {
    if host.is_null() {
        return std::ptr::null();
    }
    // SAFETY: the caller guarantees the HostApi header; don't read appended fields yet.
    let size = unsafe { (&raw const (*host).size).read() };
    if size < std::mem::offset_of!(HostApi, get_interface) + size_of::<usize>() {
        return std::ptr::null();
    }
    // SAFETY: the advertised host prefix includes get_interface and the id is borrowed.
    let lookup = unsafe { (&raw const (*host).get_interface).read() };
    // SAFETY: the exact published name/version is borrowed for this call.
    unsafe { lookup(s(abi::MANAGED_COOKING_AWARDS), version) }
}

/// # Safety
/// The same HostApi prefix contract as lookup_fixed_cooking_awards.
unsafe fn lookup_managed_cooking_awards_v1(
    host: *const HostApi,
) -> Option<&'static abi::ManagedCookingAwardsV1> {
    // SAFETY: exact v1 publishes the fixed post-commit table or null.
    unsafe {
        lookup_fixed_cooking_awards(host, 1)
            .cast::<abi::ManagedCookingAwardsV1>()
            .as_ref()
    }
}

/// # Safety
/// The same HostApi prefix contract as lookup_fixed_cooking_awards.
unsafe fn lookup_managed_cooking_awards_v2(
    host: *const HostApi,
) -> Option<&'static abi::ManagedCookingAwardsV2> {
    // SAFETY: only explicit v2 publishes the fixed prepare table; v1 is not a fallback.
    unsafe {
        lookup_fixed_cooking_awards(host, 2)
            .cast::<abi::ManagedCookingAwardsV2>()
            .as_ref()
    }
}

#[cfg(test)]
mod fixed_cooking_awards_tests {
    use super::*;

    unsafe extern "C" fn record(
        _: *const abi::InventoryMenuManagedChange,
        _: *const u8,
        _: usize,
        _: *const Str,
        _: usize,
    ) -> bool {
        true
    }

    static TABLE: abi::ManagedCookingAwardsV1 = abi::ManagedCookingAwardsV1 { record };
    static PREPARE_TABLE: abi::ManagedCookingAwardsV2 =
        abi::ManagedCookingAwardsV2 { prepare: record };

    unsafe extern "C" fn present(name: Str, version: u32) -> *const c_void {
        // SAFETY: the caller lends an ordinary borrowed interface identifier.
        if version == 1 && unsafe { name.str() } == abi::MANAGED_COOKING_AWARDS {
            std::ptr::from_ref(&TABLE).cast()
        } else {
            std::ptr::null()
        }
    }

    unsafe extern "C" fn both(name: Str, version: u32) -> *const c_void {
        // SAFETY: the caller lends an ordinary borrowed interface identifier.
        if unsafe { name.str() } != abi::MANAGED_COOKING_AWARDS {
            return std::ptr::null();
        }
        match version {
            1 => std::ptr::from_ref(&TABLE).cast(),
            2 => std::ptr::from_ref(&PREPARE_TABLE).cast(),
            _ => std::ptr::null(),
        }
    }

    unsafe extern "C" fn missing(_: Str, _: u32) -> *const c_void {
        std::ptr::null()
    }

    #[test]
    fn fixed_cooking_awards_v1_checks_host_prefix_and_exact_legacy_table()
    -> Result<(), &'static str> {
        let mut storage = std::mem::MaybeUninit::<HostApi>::uninit();
        let host = storage.as_mut_ptr();
        let offset = std::mem::offset_of!(HostApi, get_interface);
        // Internal lookup seam: initialize only the header size and lookup field
        // that this function can read through raw pointers. No HostApi reference,
        // global HOST installation, or managed transaction is manufactured.
        // SAFETY: the allocated storage has room for both fields written below.
        unsafe {
            (&raw mut (*host).size).write(offset);
            (&raw mut (*host).get_interface).write(present);
        }
        // SAFETY: null is rejected before reading any header.
        assert!(unsafe { lookup_managed_cooking_awards_v1(std::ptr::null()) }.is_none());
        // SAFETY: the header advertises a short prefix.
        assert!(unsafe { lookup_managed_cooking_awards_v1(host) }.is_none());
        // SAFETY: both fields read by the helper are initialized.
        unsafe { (&raw mut (*host).size).write(offset + size_of::<usize>()) };
        // SAFETY: both advertised fields contain initialized valid values.
        let available = unsafe { lookup_managed_cooking_awards_v1(host) };
        // The public capability query is this same checked lookup's presence.
        assert!(available.is_some());
        let table = available.ok_or("exact fixed v1 table was unavailable")?;
        assert!(std::ptr::eq(table, &TABLE));
        // SAFETY: replace only the initialized lookup field with another valid callback.
        unsafe { (&raw mut (*host).get_interface).write(missing) };
        // SAFETY: the prefix remains initialized; the callback now returns null.
        let unavailable = unsafe { lookup_managed_cooking_awards_v1(host) };
        assert!(unavailable.is_none());
        Ok(())
    }

    #[test]
    fn fixed_cooking_awards_v2_requires_explicit_prepare_version() -> Result<(), &'static str> {
        let mut storage = std::mem::MaybeUninit::<HostApi>::uninit();
        let host = storage.as_mut_ptr();
        let offset = std::mem::offset_of!(HostApi, get_interface);
        // SAFETY: both written fields belong to the allocated uninitialized table.
        unsafe {
            (&raw mut (*host).size).write(offset);
            (&raw mut (*host).get_interface).write(both);
        }
        // SAFETY: null cannot reach the callback.
        assert!(unsafe { lookup_managed_cooking_awards_v2(std::ptr::null()) }.is_none());
        // SAFETY: the header advertises a short prefix.
        assert!(unsafe { lookup_managed_cooking_awards_v2(host) }.is_none());
        // SAFETY: the full advertised lookup field was initialized above.
        unsafe { (&raw mut (*host).size).write(offset + size_of::<usize>()) };
        // SAFETY: the exact initialized callback has both static versions.
        let v2 = unsafe { lookup_managed_cooking_awards_v2(host) }
            .ok_or("prepare version was unavailable")?;
        assert!(std::ptr::eq(v2, &PREPARE_TABLE));
        // SAFETY: the existing exact v1 remains independently available.
        let v1 = unsafe { lookup_managed_cooking_awards_v1(host) }
            .ok_or("record version was unavailable")?;
        assert!(std::ptr::eq(v1, &TABLE));
        // SAFETY: this initialized callback exposes only the older v1.
        unsafe { (&raw mut (*host).get_interface).write(present) };
        // SAFETY: the advertised callback remains initialized, but exposes no v2.
        assert!(unsafe { lookup_managed_cooking_awards_v2(host) }.is_none());
        Ok(())
    }
}

/// A table whose host may implement only the original prefix.
struct InterfacePrefix<T> {
    ptr: *const T,
    size: usize,
}

impl<T> Clone for InterfacePrefix<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for InterfacePrefix<T> {}

// SAFETY: the host owns the immutable, process-lifetime ABI table.
unsafe impl<T: Sync> Send for InterfacePrefix<T> {}
// SAFETY: sharing this handle does not mutate the immutable ABI table.
unsafe impl<T: Sync> Sync for InterfacePrefix<T> {}

impl<T> InterfacePrefix<T> {
    /// T must be the ABI table for this name and version, starting with its size.
    unsafe fn require(
        name: &'static str,
        version: u32,
        min_size: usize,
    ) -> Result<Self, InterfaceUnavailable> {
        if let Some((table, size)) = fast_cached_interface(name, version) {
            return if size >= min_size {
                Ok(Self {
                    ptr: table.cast::<T>(),
                    size,
                })
            } else {
                Err(InterfaceUnavailable { name, version })
            };
        }
        // SAFETY: forwarded from the caller; the name is borrowed only during lookup.
        let found = unsafe { Self::lookup(name, version, min_size) }
            .ok_or(InterfaceUnavailable { name, version })?;
        fast_cache_insert(name, version, found.ptr.cast::<c_void>(), found.size);
        Ok(found)
    }

    /// T must be the ABI table for this name and version, starting with its size.
    unsafe fn lookup(name: &str, version: u32, min_size: usize) -> Option<Self> {
        if let Some((table, size)) = cached_interface(name, version) {
            if size < min_size {
                return None;
            }
            return Some(Self {
                ptr: table.cast::<T>(),
                size,
            });
        }
        if HOST.load(Ordering::Acquire).is_null() {
            return None;
        }
        // SAFETY: size is part of the checked ABI 1 prefix.
        if unsafe { host_field!(size) }
            < std::mem::offset_of!(HostApi, get_interface) + size_of::<usize>()
        {
            return None;
        }
        // SAFETY: the size check includes get_interface and the name is borrowed for the call.
        let table = unsafe { (host_field!(get_interface))(s(name), version) };
        // SAFETY: a non-null result points to a static, aligned table with a leading size.
        let size = *unsafe { table.cast::<usize>().as_ref() }?;
        cache_interface(name, version, table, size);
        if size < min_size {
            return None;
        }
        Some(Self {
            ptr: table.cast::<T>(),
            size,
        })
    }

    /// The table when the host's copy reaches past `field`, the offset of a pointer-sized field.
    /// Each call checks only its own field, so a mod built against a newer table still uses the
    /// older fields of an older host.
    const fn upto(self, field: usize) -> Option<*const T> {
        if self.size >= field + size_of::<usize>() {
            Some(self.ptr)
        } else {
            None
        }
    }
}

/// A block entity type. Its state is opaque bytes owned by the mod; the server saves them with
/// the block and hands them back on every call.
pub struct BlockEntityDef {
    /// Namespaced id, e.g. `demo:counter`.
    pub id: String,
    /// Bump when the state layout changes; saved next to the state.
    pub state_version: u32,
    pub initial_state: Vec<u8>,
    /// `Some(n)`: loaded instances tick every `n` ticks (n > 0). `None`: event-driven only.
    pub tick_interval: Option<u32>,
}

pub struct BlockDef {
    /// Namespaced id, e.g. `demo:counter`.
    pub id: String,
    pub display_name: String,
    /// Vanilla block the client sees: `minecraft:barrel`, `minecraft:dropper` or `minecraft:dispenser`.
    pub stand_in: String,
    /// Id of a block entity type registered by this mod.
    pub block_entity: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationError {
    InvalidDefinition,
    DuplicateId,
    UnknownEntityType,
    UnsupportedStandIn,
}

impl RegistrationError {
    const fn from_code(code: i32) -> Result<(), Self> {
        match code {
            code::OK => Ok(()),
            code::DUPLICATE_ID => Err(Self::DuplicateId),
            code::UNKNOWN_ENTITY_TYPE => Err(Self::UnknownEntityType),
            code::UNSUPPORTED_STAND_IN => Err(Self::UnsupportedStandIn),
            _ => Err(Self::InvalidDefinition),
        }
    }

    const fn code(self) -> i32 {
        match self {
            Self::InvalidDefinition => code::INVALID_DEFINITION,
            Self::DuplicateId => code::DUPLICATE_ID,
            Self::UnknownEntityType => code::UNKNOWN_ENTITY_TYPE,
            Self::UnsupportedStandIn => code::UNSUPPORTED_STAND_IN,
        }
    }
}

/// Open only during [`Mod::register`].
pub struct Registry<'a> {
    reg: Reg,
    // Not Send: valid only on the calling thread, during the call.
    _call: PhantomData<(&'a mut (), *const ())>,
}

impl Registry<'_> {
    /// Returns the entity type index that later calls carry.
    pub fn add_block_entity(&mut self, def: BlockEntityDef) -> Result<u32, RegistrationError> {
        let mut index = 0;
        // SAFETY: `reg` is live for this registration; strings are borrowed for the call.
        let code = unsafe {
            (host_field!(add_block_entity))(
                self.reg,
                s(&def.id),
                def.state_version,
                Str::new(&def.initial_state),
                def.tick_interval.unwrap_or(0),
                &raw mut index,
            )
        };
        RegistrationError::from_code(code).map(|()| index)
    }

    pub fn add_block(&mut self, def: BlockDef) -> Result<(), RegistrationError> {
        // SAFETY: as above.
        RegistrationError::from_code(unsafe {
            (host_field!(add_block))(
                self.reg,
                s(&def.id),
                s(&def.display_name),
                s(&def.stand_in),
                s(&def.block_entity),
            )
        })
    }

    /// A root command open to every player. [`Mod::command`] receives `tag` when it runs.
    pub fn add_command(
        &mut self,
        name: &str,
        description: &str,
        tag: u64,
    ) -> Result<(), RegistrationError> {
        // SAFETY: as above.
        RegistrationError::from_code(unsafe {
            (host_field!(add_command))(self.reg, s(name), s(description), tag)
        })
    }
}

/// An online player, usable only during the call that handed it over.
#[derive(Clone, Copy)]
pub struct Player<'a> {
    raw: PlayerRef,
    // Not Send: valid only on the calling thread, during the call.
    _call: PhantomData<(&'a (), *const ())>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

impl<'a> Player<'a> {
    fn new(raw: PlayerRef) -> Option<Self> {
        (!raw.0.is_null()).then_some(Self {
            raw,
            _call: PhantomData,
        })
    }

    /// Normalized language of this player's active client, not an account or country lookup.
    /// Older hosts or unsupported client codes return None.
    pub fn locale(&self) -> Option<String> {
        // SAFETY: host-owned, complete named v1 table; the player lives for this callback.
        let api =
            unsafe { require_interface::<abi::PlayerLocaleV1>(abi::PLAYER_LOCALE, 1) }.ok()?;
        let mut buf = [0; 16];
        // SAFETY: the host receives only this live player and a writable, fixed-size array.
        let n = usize::from(unsafe { (api.read)(self.raw, &raw mut buf) });
        let text = std::str::from_utf8(buf.get(..n)?).ok()?;
        guide::locale_key(text)
    }

    pub fn name(&self) -> &'a str {
        // SAFETY: the name lives as long as the player reference.
        unsafe { (host_field!(player_name))(self.raw).str() }
    }

    pub fn dimension(&self) -> &'static str {
        // SAFETY: dimension names are static.
        unsafe { (host_field!(player_dimension))(self.raw).str() }
    }

    pub fn position(&self) -> Position {
        let mut out = [0.0; 5];
        // SAFETY: `out` is the 5 doubles the host writes.
        unsafe { (host_field!(player_position))(self.raw, &raw mut out) };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "yaw and pitch are f32 on the server"
        )]
        Position {
            x: out[0],
            y: out[1],
            z: out[2],
            yaw: out[3] as f32,
            pitch: out[4] as f32,
        }
    }

    pub fn send_message(&self, text: &str) {
        // SAFETY: borrowed for the call.
        unsafe { (host_field!(send_message))(self.raw, s(text), false) }
    }

    pub fn action_bar(&self, text: &str) {
        // SAFETY: borrowed for the call.
        unsafe { (host_field!(send_message))(self.raw, s(text), true) }
    }

    /// Puts the item that places `block_id` in the player's hand. False if no such block.
    pub fn give_block(&self, block_id: &str) -> bool {
        // SAFETY: borrowed for the call.
        unsafe { (host_field!(give_block))(self.raw, s(block_id)) }
    }

    /// Moves the player, across dimensions if needed. `rotation` is (yaw, pitch); `None` keeps it.
    pub fn teleport(
        &self,
        dimension: &str,
        x: f64,
        y: f64,
        z: f64,
        rotation: Option<(f32, f32)>,
    ) -> bool {
        let (yaw, pitch) = rotation.unwrap_or((f32::NAN, f32::NAN));
        // SAFETY: borrowed for the call.
        unsafe { (host_field!(teleport))(self.raw, s(dimension), x, y, z, yaw, pitch) }
    }

    /// Shows a menu of buttons; a pick arrives in [`Mod::menu_click`] with the button's action.
    pub fn show_menu(&self, menu: &Menu) {
        self.show_menu_inner(menu, None);
    }

    /// Show a menu with the given column count and button width on supported hosts.
    pub fn show_menu_with_layout(&self, menu: &Menu, columns: u8, button_width: u16) {
        self.show_menu_inner(menu, Some((columns, button_width)));
    }

    fn show_menu_inner(&self, menu: &Menu, layout: Option<(u8, u16)>) {
        let buttons: Vec<abi::MenuButton> = menu
            .buttons
            .iter()
            .map(|b| abi::MenuButton {
                label: s(&b.label),
                tooltip: s(&b.tooltip),
                action: s(&b.action),
            })
            .collect();
        if let Some((columns, width)) = layout {
            // SAFETY: this is the published table for moddedmc:menu_layout v1.
            if let Ok(table) =
                unsafe { require_interface::<abi::MenuLayoutV1>(abi::MENU_LAYOUT, 1) }
            {
                // SAFETY: the player, text and button array live through the call.
                unsafe {
                    (table.show)(
                        self.raw,
                        s(&menu.title),
                        s(&menu.body),
                        buttons.as_ptr(),
                        buttons.len(),
                        columns,
                        width,
                    );
                }
                return;
            }
        }
        // SAFETY: everything is borrowed for the call.
        unsafe {
            (host_field!(show_menu))(
                self.raw,
                s(&menu.title),
                s(&menu.body),
                buttons.as_ptr(),
                buttons.len(),
            );
        }
    }
}

pub struct Menu {
    pub title: String,
    pub body: String,
    pub buttons: Vec<MenuButton>,
}

pub struct MenuButton {
    pub label: String,
    /// Empty for none.
    pub tooltip: String,
    /// A resource location, e.g. `mymod:go/1`.
    pub action: String,
}

/// One of this mod's blocks, for use, place and break calls.
pub struct Block<'a> {
    pub entity_type: u32,
    pub pos: Pos,
    pub dimension: &'a str,
    pub state: &'a [u8],
    /// `None` when the console placed or something else broke it.
    pub player: Option<Player<'a>>,
}

#[derive(Default)]
pub struct UseResult {
    /// New state, or `None` to keep it.
    pub state: Option<Vec<u8>>,
    /// Shown in the player's action bar.
    pub message: Option<String>,
}

/// The block entities of one dimension that are due this tick.
pub struct Tick<'a> {
    pub tick: u64,
    pub dimension: &'a str,
    entries: &'a [abi::TickEntry],
    out: &'a Sink,
}

pub struct Entry<'a> {
    pub index: usize,
    pub entity_type: u32,
    pub pos: Pos,
    pub state: &'a [u8],
}

impl<'a> Tick<'a> {
    pub fn entries(&self) -> impl Iterator<Item = Entry<'a>> + 'a {
        self.entries.iter().enumerate().map(|(index, e)| Entry {
            index,
            entity_type: e.entity_type,
            pos: e.pos,
            // SAFETY: entries borrow server memory for the call.
            state: unsafe { e.state.bytes() },
        })
    }

    /// Replaces the state of `entries()[index]`; it is saved with the block.
    pub fn set_state(&self, index: usize, state: &[u8]) {
        // SAFETY: the server copies the bytes before returning.
        unsafe { (self.out.put)(self.out.ctx, index as u64, Str::new(state)) }
    }
}

/// A command registered with [`Registry::add_command`] being run.
pub struct Command<'a> {
    /// `None` when the console ran it.
    pub player: Option<Player<'a>>,
    /// The whole command line, without the leading `/`.
    pub input: &'a str,
    source: *const c_void,
}

impl Command<'_> {
    /// Answers whoever ran the command.
    pub fn reply(&self, text: &str) {
        // SAFETY: `source` is live for this call.
        unsafe { (host_field!(reply))(self.source, s(text)) }
    }
}

/// Implemented by a mod. Calls can arrive from several threads at once. A panic is caught,
/// logged, and treated as "did nothing".
pub trait Mod: Send + Sync + 'static {
    /// Check required interfaces at library startup, before worlds load.
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        Ok(())
    }

    /// Called once, on the server's first tick.
    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError>;

    fn tick(&self, _tick: &Tick<'_>) {}

    fn use_block(&self, _block: Block<'_>) -> UseResult {
        UseResult::default()
    }

    /// Return a replacement for the initial state, or `None`.
    fn place_block(&self, _block: Block<'_>) -> Option<Vec<u8>> {
        None
    }

    /// The block is about to be removed; its state is final.
    fn break_block(&self, _block: Block<'_>) {}

    /// Returns the command's result (0 = nothing happened).
    fn command(&self, _tag: u64, _command: Command<'_>) -> i32 {
        0
    }

    /// A player picked a menu button. Every mod sees every click: check the action is yours.
    fn menu_click(&self, _player: Player<'_>, _action: &str) {}
}

// ---------------------------------------------------------------- export glue

/// Panics must not unwind into the server (that aborts the process).
fn guard<R>(what: &str, fallback: R, call: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|_| {
        error(&format!("panicked in {what}"));
        fallback
    })
}

/// # Safety
/// `instance` is the pointer `export` leaked for `M`.
const unsafe fn instance<'a, M>(instance: *const c_void) -> &'a M {
    // SAFETY: the caller's contract.
    unsafe { &*instance.cast::<M>() }
}

/// # Safety
/// `call` points to a live `BlockCall`.
unsafe fn block<'a>(call: *const abi::BlockCall) -> Block<'a> {
    // SAFETY: the caller's contract; everything in it is borrowed for the call.
    unsafe {
        let call = &*call;
        Block {
            entity_type: call.entity_type,
            pos: call.pos,
            dimension: call.dimension.str(),
            state: call.state.bytes(),
            player: Player::new(call.player),
        }
    }
}

unsafe extern "C" fn register<M: Mod>(inst: *const c_void, reg: Reg) -> i32 {
    guard("register", code::PANICKED, || {
        let mut registry = Registry {
            reg,
            _call: PhantomData,
        };
        // SAFETY: the server passes back our own instance.
        match unsafe { instance::<M>(inst) }.register(&mut registry) {
            Ok(()) => code::OK,
            Err(e) => e.code(),
        }
    })
}

unsafe extern "C" fn tick<M: Mod>(
    inst: *const c_void,
    tick: u64,
    dimension: Str,
    entries: *const abi::TickEntry,
    count: usize,
    out: Sink,
) {
    guard("tick", (), || {
        // SAFETY: the server passes `count` live entries and our own instance.
        let tick = unsafe {
            Tick {
                tick,
                dimension: dimension.str(),
                entries: if count == 0 {
                    &[]
                } else {
                    std::slice::from_raw_parts(entries, count)
                },
                out: &out,
            }
        };
        unsafe { instance::<M>(inst) }.tick(&tick);
    });
}

unsafe extern "C" fn use_block<M: Mod>(
    inst: *const c_void,
    call: *const abi::BlockCall,
    out: Sink,
) {
    guard("use_block", (), || {
        // SAFETY: live call and our own instance.
        let result = unsafe { instance::<M>(inst).use_block(block(call)) };
        // SAFETY: the server copies before returning.
        unsafe {
            if let Some(state) = &result.state {
                (out.put)(out.ctx, 0, Str::new(state));
            }
            if let Some(message) = &result.message {
                (out.put)(out.ctx, 1, s(message));
            }
        }
    });
}

unsafe extern "C" fn place_block<M: Mod>(
    inst: *const c_void,
    call: *const abi::BlockCall,
    out: Sink,
) {
    guard("place_block", (), || {
        // SAFETY: live call and our own instance.
        if let Some(state) = unsafe { instance::<M>(inst).place_block(block(call)) } {
            // SAFETY: the server copies before returning.
            unsafe { (out.put)(out.ctx, 0, Str::new(&state)) };
        }
    });
}

unsafe extern "C" fn break_block<M: Mod>(inst: *const c_void, call: *const abi::BlockCall) {
    // SAFETY: live call and our own instance.
    guard("break_block", (), || unsafe {
        instance::<M>(inst).break_block(block(call));
    });
}

unsafe extern "C" fn command<M: Mod>(
    inst: *const c_void,
    tag: u64,
    call: *const abi::CommandCall,
) -> i32 {
    guard("command", 0, || {
        // SAFETY: live call and our own instance.
        unsafe {
            let call = &*call;
            instance::<M>(inst).command(
                tag,
                Command {
                    player: Player::new(call.player),
                    input: call.input.str(),
                    source: call.source,
                },
            )
        }
    })
}

unsafe extern "C" fn menu_click<M: Mod>(inst: *const c_void, player: PlayerRef, action: Str) {
    guard("menu_click", (), || {
        let Some(player) = Player::new(player) else {
            return;
        };
        // SAFETY: live arguments and our own instance.
        unsafe { instance::<M>(inst).menu_click(player, action.str()) };
    });
}

/// Used by [`export_mod!`].
#[doc(hidden)]
/// # Safety
/// The host points to the process-lifetime ABI header and the advertised table bytes.
pub unsafe fn export<M: Mod>(
    host: *const HostApi,
    version: &'static str,
    make: fn() -> M,
) -> *const ModApi {
    // SAFETY: the loader supplies the ABI header even when only the original prefix exists.
    if host.is_null()
        || unsafe { (&raw const (*host).abi_version).read() } != ABI_VERSION
        || unsafe { (&raw const (*host).size).read() }
            < std::mem::offset_of!(HostApi, get_interface)
    {
        return std::ptr::null();
    }
    let _ = HOST.compare_exchange(
        std::ptr::null_mut(),
        host.cast_mut(),
        Ordering::Release,
        Ordering::Relaxed,
    );
    let Some(module) = guard("startup", None, || {
        let module = make();
        if let Err(err) = module.start() {
            error(&err.to_string());
            return None;
        }
        Some(module)
    }) else {
        return std::ptr::null();
    };
    let api = ModApi {
        abi_version: ABI_VERSION,
        size: size_of::<ModApi>(),
        version: s(version),
        instance: Box::into_raw(Box::new(module)).cast_const().cast(),
        register: register::<M>,
        tick: tick::<M>,
        use_block: use_block::<M>,
        place_block: place_block::<M>,
        break_block: break_block::<M>,
        command: command::<M>,
        menu_click: menu_click::<M>,
    };
    Box::into_raw(Box::new(api))
}

/// Exports a mod. The id defaults to the package name; it namespaces everything the mod adds.
///
/// ```ignore
/// moddedmc_api::export_mod!(MyMod);
/// moddedmc_api::export_mod!(MyMod::new(), id = "my_mod");
/// ```
#[macro_export]
macro_rules! export_mod {
    ($make:expr) => {
        $crate::export_mod!($make, id = env!("CARGO_PKG_NAME"));
    };
    ($make:expr, id = $id:expr) => {
        #[unsafe(no_mangle)]
        pub static MODDEDMC_ABI: u32 = $crate::abi::ABI_VERSION;

        #[unsafe(no_mangle)]
        pub static MODDEDMC_ID: $crate::abi::Str = $crate::abi::Str::new($id.as_bytes());

        #[unsafe(no_mangle)]
        /// # Safety
        /// The loader passes a process-lifetime host ABI table.
        pub unsafe extern "C" fn moddedmc_mod(
            host: *const $crate::abi::HostApi,
        ) -> *const $crate::abi::ModApi {
            // SAFETY: the loader supplies the table described by the ABI.
            unsafe { $crate::export(host, env!("CARGO_PKG_VERSION"), || $make) }
        }
    };
}
