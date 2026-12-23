//! Optional custody checks and journaled exchanges for worn storage items.
use std::{ffi::c_void, ptr, sync::OnceLock};

use crate::{RegistrationError, Registry, abi, content::World, saved_data::Key, services};

pub const NAME: &str = "curios:storage";
pub const VERSION: u32 = 1;

/// Both archives must have a committed preimage. The consumer lends its
/// own record, and the provider constructs the worn inventory edit.
pub struct Exchange<'a> {
    pub player: &'a [u8; 16],
    pub slot: &'a str,
    pub index: u32,
    /// Empty selects a vacant slot. Older providers may reject insertion.
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
    pub archive: (Key, &'a [u8], &'a [u8]),
}

#[repr(C)]
pub struct RawExchange {
    pub player: [u8; 16],
    pub slot: abi::Str,
    pub index: u32,
    pub stack: abi::StackCompare,
    pub archive_key: u64,
    pub archive: abi::StackCompare,
}

type Conflicts = unsafe extern "C" fn(*mut c_void, abi::Str) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub foreign_clear:
        unsafe extern "C" fn(abi::WorldRef, *const [u8; 16], *mut c_void, Conflicts) -> bool,
    pub exchange: unsafe extern "C" fn(abi::WorldRef, *const RawExchange) -> bool,
}

pub type ForeignClear = fn(World<'_>, Option<&[u8; 16]>, &mut dyn FnMut(&[u8]) -> bool) -> bool;
pub type Commit = fn(World<'_>, Exchange<'_>) -> bool;
static HANDLERS: OnceLock<(ForeignClear, Commit)> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    foreign_clear,
    exchange,
};

pub fn publish(
    reg: &mut Registry<'_>,
    clear: ForeignClear,
    commit: Commit,
) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    let (a, b) = *HANDLERS.get_or_init(|| (clear, commit));
    if !ptr::fn_addr_eq(a, clear) || !ptr::fn_addr_eq(b, commit) {
        return Err(RegistrationError::InvalidDefinition);
    }
    // SAFETY: immutable process-lifetime table with the documented v1 layout.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

pub fn lookup() -> Option<&'static Table> {
    // SAFETY: require the complete curios:storage v1 table.
    unsafe { services::require(NAME, VERSION) }.ok()
}
/// Optional real-world equipped-slot payment. The provider owns the equipped
/// slot image and only lends its archive to the native admitted cell decision.
#[repr(C)]
pub struct CellTable {
    pub base: Table,
    pub cells: unsafe extern "C" fn(
        abi::WorldRef,
        abi::EntityRef,
        *const RawExchange,
        *const abi::OutputCellEdit,
        usize,
        u8,
    ) -> bool,
}

pub struct CellTargets<'a> {
    cells: &'a [abi::OutputCellEdit],
    collision_mask: u8,
}

impl CellTargets<'_> {
    pub const fn placing(&self) -> bool {
        self.collision_mask != 0
    }

    /// Commit the actual provider and caller archives together with the cells.
    pub fn compare(
        &self,
        world: World<'_>,
        actor: crate::entities::Entity<'_>,
        worn: crate::block_output::ArchiveEdit<'_>,
        owner: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Ok(host) = require_native_cells() else {
            return false;
        };
        let edit = abi::AccessoryCellExchange {
            cells: self.cells.as_ptr(),
            cell_count: self.cells.len(),
            collision_mask: self.collision_mask,
            worn_archive: crate::block_output::raw_archive(worn),
            owner_archive: crate::block_output::raw_archive(owner),
        };
        // SAFETY: the actor, targets and exact archive images are borrowed.
        unsafe { (host.compare)(world.raw(), actor.raw(), &raw const edit) }
    }
}

fn require_native_cells()
-> Result<&'static abi::AccessoryCellSettlementV1, crate::InterfaceUnavailable> {
    // SAFETY: this distinct Host interface publishes the complete v1.
    unsafe { crate::require_interface(abi::ACCESSORY_CELL_SETTLEMENT, 1) }
}

pub type CommitCells =
    for<'a> fn(World<'a>, crate::entities::Entity<'a>, Exchange<'a>, CellTargets<'a>) -> bool;
static CELL_HANDLER: OnceLock<CommitCells> = OnceLock::new();

static CELL_TABLE: CellTable = CellTable {
    base: Table {
        size: size_of::<CellTable>(),
        foreign_clear,
        exchange,
    },
    cells: exchange_cells,
};

pub fn publish_cells(reg: &mut Registry<'_>, commit: CommitCells) -> Result<(), RegistrationError> {
    if require_native_cells().is_err() {
        return Ok(());
    }
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    CELL_HANDLER
        .set(commit)
        .map_err(|_| RegistrationError::DuplicateId)?;
    // SAFETY: the table is complete, immutable and registered for the application's lifetime.
    unsafe { host.publish(reg, NAME, 2, (&raw const CELL_TABLE).cast()) }
}

pub fn lookup_cells() -> Option<&'static CellTable> {
    // SAFETY: require the entire version-2 service, never extend a v1 pointer.
    unsafe { services::require(NAME, 2) }.ok()
}

impl CellTable {
    /// Use an exact equipped slot to place or remove its associated loaded cells.
    pub fn exchange_cells(
        &self,
        world: World<'_>,
        actor: crate::entities::Entity<'_>,
        edit: Exchange<'_>,
        cells: &[crate::block_output::CellEdit<'_>],
        collision_mask: u8,
    ) -> bool {
        if !(1..=3).contains(&cells.len()) || u16::from(collision_mask) >> cells.len() != 0 {
            return false;
        }
        let raw = RawExchange::new(&edit);
        let cells = crate::multi_entity_cas::encode_cells(cells);
        // SAFETY: the provider borrows these descriptors only through its synchronous call.
        unsafe {
            (self.cells)(
                world.raw(),
                actor.raw(),
                &raw const raw,
                cells.as_ptr(),
                cells.len(),
                collision_mask,
            )
        }
    }
}

impl Table {
    /// Debit the caller's archive only if the whole stack can be equipped.
    /// Visit slot types in provider order and try the first vacant index of each.
    pub fn equip_first(
        &self,
        world: World<'_>,
        player: &[u8; 16],
        stack: &[u8],
        archive: (Key, &[u8], &[u8]),
    ) -> bool {
        let Some(accessories) = super::lookup() else {
            return false;
        };
        if stack.is_empty() || archive.1 == archive.2 {
            return false;
        }
        for slot in accessories.slots(world, player) {
            let mut occupied = accessories.equipped(world, player, &slot);
            occupied.sort_unstable_by_key(|&(index, _)| index);
            let index = occupied
                .iter()
                .zip(0u32..)
                .take_while(|((i, _), next)| i == next)
                .count();
            if self.exchange(
                world,
                Exchange {
                    player,
                    slot: &slot,
                    index: index as u32,
                    expected: &[],
                    replacement: stack,
                    archive,
                },
            ) {
                return true;
            }
        }
        false
    }

    /// The predicate may inspect the stack only. Includes offline owners.
    /// A failed scan or a predicate panic counts as a conflict.
    pub fn foreign_clear<F: FnMut(&[u8]) -> bool>(
        &self,
        world: World<'_>,
        except: Option<&[u8; 16]>,
        mut conflicts: F,
    ) -> bool {
        unsafe extern "C" fn visit<F: FnMut(&[u8]) -> bool>(
            ctx: *mut c_void,
            stack: abi::Str,
        ) -> bool {
            crate::guard("accessory custody", true, || {
                // SAFETY: the provider lends the stack while the predicate is live.
                unsafe { (&mut *ctx.cast::<F>())(stack.bytes()) }
            })
        }
        // SAFETY: the world, UUID and predicate are borrowed for this synchronous call.
        unsafe {
            (self.foreign_clear)(
                world.raw(),
                except.map_or(ptr::null(), ptr::from_ref),
                (&raw mut conflicts).cast(),
                visit::<F>,
            )
        }
    }

    /// Commit an exact worn stack replacement and the caller's archive together.
    pub fn exchange(&self, world: World<'_>, edit: Exchange<'_>) -> bool {
        let raw = RawExchange::new(&edit);
        // SAFETY: both images and the descriptor remain live until return.
        unsafe { (self.exchange)(world.raw(), &raw const raw) }
    }
}

impl RawExchange {
    fn new(edit: &Exchange<'_>) -> Self {
        let (key, before, after) = edit.archive;
        Self {
            player: *edit.player,
            slot: abi::Str::from(edit.slot),
            index: edit.index,
            stack: abi::StackCompare {
                expected: abi::Str::new(edit.expected),
                replacement: abi::Str::new(edit.replacement),
            },
            archive_key: key.0,
            archive: abi::StackCompare {
                expected: abi::Str::new(before),
                replacement: abi::Str::new(after),
            },
        }
    }

    unsafe fn data(&self) -> Option<Exchange<'_>> {
        let valid = |v: abi::Str, max| v.len <= max && (v.len == 0 || !v.ptr.is_null());
        if !valid(self.slot, abi::MAX_STACK_BYTES)
            || !valid(self.stack.expected, abi::MAX_STACK_BYTES)
            || !valid(self.stack.replacement, abi::MAX_STACK_BYTES)
            || !valid(self.archive.expected, abi::MAX_SAVED_DATA_BYTES)
            || !valid(self.archive.replacement, abi::MAX_SAVED_DATA_BYTES)
            || (self.stack.expected.len == 0 && self.stack.replacement.len == 0)
            || self.archive_key == 0
        {
            return None;
        }
        // SAFETY: the lending ABI call supplies the bounded and live bytes checked above.
        Some(unsafe {
            Exchange {
                player: &self.player,
                slot: std::str::from_utf8(self.slot.bytes()).ok()?,
                index: self.index,
                expected: self.stack.expected.bytes(),
                replacement: self.stack.replacement.bytes(),
                archive: (
                    Key(self.archive_key),
                    self.archive.expected.bytes(),
                    self.archive.replacement.bytes(),
                ),
            }
        })
    }
}

unsafe extern "C" fn foreign_clear(
    world: abi::WorldRef,
    except: *const [u8; 16],
    ctx: *mut c_void,
    conflicts: Conflicts,
) -> bool {
    crate::guard("accessory custody", false, || {
        let (Some(world), Some((clear, _))) = (World::borrowed(world), HANDLERS.get()) else {
            return false;
        };
        // SAFETY: a null UUID excludes nobody. The caller lends all other arguments.
        let except = unsafe { except.as_ref() };
        clear(world, except, &mut |stack| {
            // SAFETY: the predicate and context are live and only borrow the bytes here.
            unsafe { conflicts(ctx, abi::Str::new(stack)) }
        })
    })
}

unsafe extern "C" fn exchange(world: abi::WorldRef, edit: *const RawExchange) -> bool {
    crate::guard("accessory exchange", false, || {
        // SAFETY: the caller lends the descriptor and its images for this call.
        let (Some(world), Some((_, commit)), Some(edit)) =
            (World::borrowed(world), HANDLERS.get(), unsafe {
                edit.as_ref()
            })
        else {
            return false;
        };
        // SAFETY: the ABI lends each byte view for the synchronous exchange.
        let Some(exchange) = (unsafe { edit.data() }) else {
            return false;
        };
        commit(world, exchange)
    })
}

unsafe extern "C" fn exchange_cells(
    world: abi::WorldRef,
    actor: abi::EntityRef,
    edit: *const RawExchange,
    cells: *const abi::OutputCellEdit,
    count: usize,
    collision_mask: u8,
) -> bool {
    crate::guard("equipped cell exchange", false, || {
        if cells.is_null() || !(1..=3).contains(&count) || u16::from(collision_mask) >> count != 0 {
            return false;
        }
        // SAFETY: the call lends the actor, exchange and bounded cell descriptors.
        let (Some(world), Some(actor), Some(edit), Some(commit)) = (
            World::borrowed(world),
            crate::entities::Entity::borrowed(actor),
            // SAFETY: the sender borrows this initialized descriptor and its bytes.
            unsafe { edit.as_ref().and_then(|edit| edit.data()) },
            CELL_HANDLER.get(),
        ) else {
            return false;
        };
        // SAFETY: the bounded array remains borrowed for this call.
        let cells = unsafe { std::slice::from_raw_parts(cells, count) };
        commit(
            world,
            actor,
            edit,
            CellTargets {
                cells,
                collision_mask,
            },
        )
    })
}

const _: () = {
    assert!(std::mem::offset_of!(Table, foreign_clear) == size_of::<usize>());
    assert!(std::mem::offset_of!(Table, exchange) == size_of::<usize>() * 2);
    assert!(size_of::<Table>() == size_of::<usize>() * 3);
    assert!(std::mem::offset_of!(CellTable, base) == 0);
    assert!(std::mem::offset_of!(CellTable, cells) == size_of::<Table>());
    assert!(std::mem::offset_of!(RawExchange, slot) == 16);
    assert!(std::mem::offset_of!(RawExchange, index) == 16 + size_of::<abi::Str>());
};
