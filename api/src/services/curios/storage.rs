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
        let (key, before, after) = edit.archive;
        let raw = RawExchange {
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
        };
        // SAFETY: both images and the descriptor remain live until return.
        unsafe { (self.exchange)(world.raw(), &raw const raw) }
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
        let valid = |v: abi::Str, max| v.len <= max && (v.len == 0 || !v.ptr.is_null());
        if !valid(edit.slot, abi::MAX_STACK_BYTES)
            || !valid(edit.stack.expected, abi::MAX_STACK_BYTES)
            || !valid(edit.stack.replacement, abi::MAX_STACK_BYTES)
            || !valid(edit.archive.expected, abi::MAX_SAVED_DATA_BYTES)
            || !valid(edit.archive.replacement, abi::MAX_SAVED_DATA_BYTES)
            || (edit.stack.expected.len == 0 && edit.stack.replacement.len == 0)
            || edit.archive_key == 0
        {
            return false;
        }
        // SAFETY: all byte views are bounded and borrowed until the handler returns.
        let exchange = unsafe {
            Exchange {
                player: &edit.player,
                slot: edit.slot.str(),
                index: edit.index,
                expected: edit.stack.expected.bytes(),
                replacement: edit.stack.replacement.bytes(),
                archive: (
                    Key(edit.archive_key),
                    edit.archive.expected.bytes(),
                    edit.archive.replacement.bytes(),
                ),
            }
        };
        commit(world, exchange)
    })
}

const _: () = {
    assert!(std::mem::offset_of!(Table, foreign_clear) == size_of::<usize>());
    assert!(std::mem::offset_of!(Table, exchange) == size_of::<usize>() * 2);
    assert!(size_of::<Table>() == size_of::<usize>() * 3);
    assert!(std::mem::offset_of!(RawExchange, slot) == 16);
    assert!(std::mem::offset_of!(RawExchange, index) == 16 + size_of::<abi::Str>());
};
