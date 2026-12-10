use std::{
    cell::Cell,
    collections::HashMap,
    ptr,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::player::Player;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::{
    native_menu::{
        GhostAction, GhostClickKind, MenuInventory, MenuTransfer, NativeMenu, SlotAccess,
        ValidateMenu,
    },
    screen_handler::{InventoryPlayer, ScreenHandler},
};
use pumpkin_nbt::Nbt;
use pumpkin_util::text::TextComponent;
use uuid::Uuid;

use crate::{lock, native, saved_data::Transaction, stacks};

pub mod managed;
pub mod openers;
pub mod presentation;
pub mod recipe_book;
pub use presentation::TEXT_TABLE as NATIVE_SCREEN_TEXT;

/// Resolve a GUI hover to the current server-owned stack. Managed screen
/// projections are handled separately because their player slots are trials.
pub fn hover_slot(player: &Player, sync: u8, slot: u16) -> Option<(u64, u64, u32, Vec<u8>)> {
    let handler = player.current_screen_handler.try_lock().ok()?.clone();
    let screen = handler.try_lock().ok()?;
    if screen.sync_id() != sync || !screen.can_use(player) {
        return None;
    }
    if let Some(target) = managed::hover_slot(&*screen, player, slot) {
        return Some(target);
    }
    let slot = screen.get_behaviour().slots.get(usize::from(slot))?;
    let inventory: Arc<dyn pumpkin_inventory::inventory::Inventory> = player.inventory().clone();
    if !Arc::ptr_eq(&slot.get_inventory(), &inventory) {
        return None;
    }
    let index = slot.get_index();
    if index > 40 {
        return None;
    }
    let stack = slot.get_stack();
    let bytes = if stack.is_empty() {
        Vec::new()
    } else {
        Nbt::from(stack.to_nbt()?).write_canonical().to_vec()
    };
    (bytes.len() <= abi::MAX_STACK_BYTES).then_some((0, 0, index as u32, bytes))
}

#[derive(Clone, Copy)]
struct Kind {
    owner: &'static str,
    callback: Option<abi::InventoryMenuCallback>,
    managed: Option<abi::InventoryMenuManagedCallback>,
    action: Option<abi::InventoryMenuActionCallback>,
}

#[derive(Clone, Copy, Default)]
pub struct Registration {
    binding: Option<(u64, abi::InventoryMenuCallback)>,
    managed: Option<(u64, abi::InventoryMenuManagedCallback)>,
    legacy_action: Option<abi::InventoryMenuActionCallback>,
    managed_action: Option<abi::InventoryMenuActionCallback>,
    last_managed: bool,
}

type InventoryId = (Uuid, u64, u64);
type ControlAction = Arc<dyn Fn(&dyn InventoryPlayer, bool) + Send + Sync>;
type OpenInventory = Mutex<Option<LiveInventory>>;

struct LiveInventory {
    slots: Arc<MenuInventory>,
    controls: u64,
}
static NEXT_KIND: AtomicU64 = AtomicU64::new(1);
static KINDS: LazyLock<Mutex<HashMap<u64, Kind>>> = LazyLock::new(Mutex::default);
static INVENTORIES: LazyLock<Mutex<HashMap<InventoryId, Weak<OpenInventory>>>> =
    LazyLock::new(Mutex::default);

thread_local! {
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

fn invoke_callback<T>(call: impl FnOnce() -> T) -> T {
    IN_CALLBACK.set(true);
    let result = call();
    IN_CALLBACK.set(false);
    result
}

const GHOST_MENU: abi::InventoryMenuV1Ghost = abi::InventoryMenuV1Ghost {
    base: abi::InventoryMenuV1JournalReplacement {
        base: abi::InventoryMenuV1Conversion {
            base: abi::InventoryMenuV1Capacity {
                base: abi::InventoryMenuV1Infinity {
                    base: abi::InventoryMenuV1Wide {
                        base: abi::InventoryMenuV1Checkpoint {
                            base: abi::InventoryMenuV1BeforeSlots {
                                base: abi::InventoryMenuV1Managed {
                                    base: abi::InventoryMenuV1Validity {
                                        base: abi::InventoryMenuV1Actions {
                                            base: abi::InventoryMenuV1 {
                                                size: size_of::<abi::InventoryMenuV1ResultActions>(
                                                ),
                                                register: stage_kind,
                                                open,
                                                restore_matching,
                                            },
                                            on_action: stage_action,
                                            open_with_actions,
                                        },
                                        open_validated,
                                    },
                                    register_managed: stage_managed,
                                    open_managed: managed::open,
                                    mutate: managed::mutate,
                                    open_limited: managed::open_limited,
                                    accept_cursor,
                                    cursor,
                                    replace_cursor,
                                },
                                before_slots: Transaction::before_slots,
                            },
                            checkpoint_version: abi::MENU_CHECKPOINT_VERSION,
                        },
                        open_wide: managed::open_wide,
                        mutate_wide: managed::mutate_wide,
                    },
                    gamemaster,
                },
                open_capacity: managed::open_capacity,
            },
            open_conversion: managed::open_conversion,
        },
        replace_journaled: managed::replace_journaled,
    },
    open_ghost,
};

pub static INVENTORY_MENU: abi::InventoryMenuV1ResultActions = abi::InventoryMenuV1ResultActions {
    base: abi::InventoryMenuV1ComponentTitle {
        base: abi::InventoryMenuV1ManagedView {
            base: abi::InventoryMenuV1Catalogue {
                base: abi::InventoryMenuV1Openers {
                    base: GHOST_MENU,
                    open_tracked,
                    opener_count: openers::count,
                },
                open_catalogue,
            },
            managed_view_open: managed::view_open,
        },
        open_component_title,
    },
    allow_result_actions,
    action_quick_move,
};

pub static RECOVERY: abi::InventoryMenuRecoveryV1 = abi::InventoryMenuRecoveryV1 {
    size: size_of::<abi::InventoryMenuRecoveryV1>(),
    open: managed::open_recovery,
    mutate: managed::mutate_recovery,
};

fn menu_title(title: &str) -> TextComponent {
    const SCREEN: &str = "moddedmc:screen/";
    if let Some((layout, label)) = title
        .strip_prefix(SCREEN)
        .and_then(|value| value.split_once('|'))
        && crate::content_pack::valid_model(layout)
        && !label.is_empty()
    {
        return TextComponent::text(label.to_owned()).insertion(format!("{SCREEN}{layout}"));
    }
    TextComponent::text(title.to_owned())
}

fn is_gamemaster(player: &dyn InventoryPlayer) -> bool {
    player
        .as_any()
        .downcast_ref::<Player>()
        .is_some_and(|player| {
            player.permission_lvl.load() >= pumpkin_util::permission::PermissionLvl::Two
        })
}

unsafe extern "C" fn gamemaster(raw: abi::PlayerRef) -> bool {
    // SAFETY: the player is borrowed for this call.
    unsafe { native::player(raw) }.is_some_and(|player| is_gamemaster(player))
}

unsafe extern "C" fn stage_kind(
    reg: Reg,
    callback: abi::InventoryMenuCallback,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the staging argument and output belong to the current registration.
    let staging = unsafe { native::staging(reg) };
    if staging.inventory_menu.binding.is_some() {
        return code::DUPLICATE_ID;
    }
    let id = NEXT_KIND.fetch_add(1, Ordering::Relaxed);
    staging.inventory_menu.binding = Some((id, callback));
    staging.inventory_menu.last_managed = false;
    // SAFETY: a successful registration receives the assigned ID in the caller's output.
    unsafe { out.write(id) };
    code::OK
}

unsafe extern "C" fn stage_managed(
    reg: Reg,
    callback: abi::InventoryMenuManagedCallback,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the staging context and output belong to the current registration.
    let staging = &mut unsafe { native::staging(reg) }.inventory_menu;
    if staging.managed.is_some() {
        return code::DUPLICATE_ID;
    }
    let id = NEXT_KIND.fetch_add(1, Ordering::Relaxed);
    staging.managed = Some((id, callback));
    staging.last_managed = true;
    // SAFETY: the caller supplies a valid output for the assigned kind.
    unsafe { out.write(id) };
    code::OK
}

unsafe extern "C" fn stage_action(reg: Reg, callback: abi::InventoryMenuActionCallback) -> i32 {
    // SAFETY: the caller borrows the staging context during registration.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    if staged.binding.is_none() && staged.managed.is_none() {
        return code::INVALID_DEFINITION;
    }
    let action = if staged.last_managed {
        &mut staged.managed_action
    } else {
        &mut staged.legacy_action
    };
    if action.is_some() {
        return code::DUPLICATE_ID;
    }
    *action = Some(callback);
    code::OK
}

pub fn register(owner: &'static str, registration: Registration) {
    if let Some((id, callback)) = registration.binding {
        lock(&KINDS).insert(
            id,
            Kind {
                owner,
                callback: Some(callback),
                managed: None,
                action: registration.legacy_action,
            },
        );
    }
    if let Some((id, callback)) = registration.managed {
        lock(&KINDS).insert(
            id,
            Kind {
                owner,
                callback: None,
                managed: Some(callback),
                action: registration.managed_action,
            },
        );
    }
}

const fn decode_access(access: u8) -> Option<SlotAccess> {
    if access & !(abi::MENU_TAKE | abi::MENU_INSERT) != 0 {
        return None;
    }
    Some(SlotAccess {
        take: access & abi::MENU_TAKE != 0,
        insert: access & abi::MENU_INSERT != 0,
    })
}

unsafe extern "C" fn open(request: *const abi::InventoryMenuOpen) -> bool {
    // SAFETY: the caller borrows the request for the duration of this call.
    unsafe { request.as_ref() }
        .is_some_and(|request| open_menu(request, None, &[], None, None, None, None))
}

unsafe extern "C" fn open_with_actions(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    controls: *const abi::InventoryMenuControl,
    count: usize,
) -> bool {
    if world.is_null() || count > 54 || (count != 0 && controls.is_null()) {
        return false;
    }
    let controls = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller borrows the complete controls array for this call.
        unsafe { std::slice::from_raw_parts(controls, count) }
    };
    // SAFETY: the caller borrows the request for the duration of this call.
    unsafe { request.as_ref() }
        .is_some_and(|request| open_menu(request, Some(world), controls, None, None, None, None))
}

unsafe extern "C" fn open_validated(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    context: Str,
    callback: abi::InventoryMenuValidityCallback,
) -> bool {
    open_with_validation(request, world, context, callback, None, None)
}

unsafe extern "C" fn open_tracked(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    context: Str,
    callback: abi::InventoryMenuValidityCallback,
    pos: abi::Pos,
    incarnation: u64,
) -> bool {
    open_with_validation(
        request,
        world,
        context,
        callback,
        Some((pos, incarnation)),
        None,
    )
}

unsafe extern "C" fn open_component_title(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    context: Str,
    callback: abi::InventoryMenuValidityCallback,
    pos: abi::Pos,
    incarnation: u64,
    title: Str,
) -> bool {
    if title.len > abi::MAX_MENU_VALIDITY_CONTEXT || (title.len > 0 && title.ptr.is_null()) {
        return false;
    }
    let title = if title.len == 0 {
        None
    } else {
        // SAFETY: bounded NBT bytes are borrowed until this call returns.
        crate::content::read_nbt(unsafe { title.bytes() })
            .and_then(|nbt| nbt.get("title").map(TextComponent::from_nbt))
    };
    let anchor = (incarnation != 0).then_some((pos, incarnation));
    open_with_validation(request, world, context, callback, anchor, title)
}

fn open_with_validation(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    context: Str,
    callback: abi::InventoryMenuValidityCallback,
    anchor: Option<(abi::Pos, u64)>,
    title: Option<TextComponent>,
) -> bool {
    if world.is_null() || context.len > abi::MAX_MENU_VALIDITY_CONTEXT || IN_CALLBACK.get() {
        return false;
    }
    // SAFETY: the caller borrows the request and context until this call returns.
    let Some(request) = (unsafe { request.as_ref() }) else {
        return false;
    };
    // SAFETY: as above.
    let context = unsafe { context.bytes() }.to_vec();
    open_menu(
        request,
        Some(world),
        &[],
        Some((context, callback)),
        None,
        anchor,
        title,
    )
}

struct GhostOptions {
    samples: u64,
    catalogue: bool,
    context: Vec<u8>,
    callback: abi::InventoryMenuGhostCallback,
}

unsafe extern "C" fn open_ghost(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    context: Str,
    validity: abi::InventoryMenuValidityCallback,
    samples: u64,
    callback: abi::InventoryMenuGhostCallback,
) -> bool {
    // SAFETY: all descriptors remain borrowed for this open call.
    unsafe { open_sample_view(request, world, context, validity, samples, callback, false) }
}

unsafe extern "C" fn open_catalogue(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    context: Str,
    validity: abi::InventoryMenuValidityCallback,
    samples: u64,
    callback: abi::InventoryMenuGhostCallback,
) -> bool {
    // SAFETY: all descriptors remain borrowed for this open call.
    unsafe { open_sample_view(request, world, context, validity, samples, callback, true) }
}

unsafe fn open_sample_view(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    context: Str,
    validity: abi::InventoryMenuValidityCallback,
    samples: u64,
    callback: abi::InventoryMenuGhostCallback,
    catalogue: bool,
) -> bool {
    if world.is_null() || context.len > abi::MAX_MENU_VALIDITY_CONTEXT || IN_CALLBACK.get() {
        return false;
    }
    // SAFETY: the request and context are borrowed for this synchronous call.
    let Some(request) = (unsafe { request.as_ref() }) else {
        return false;
    };
    // SAFETY: the caller keeps the context bytes alive through this call.
    let context = unsafe { context.bytes() }.to_vec();
    open_menu(
        request,
        Some(world),
        &[],
        Some((context.clone(), validity)),
        Some(GhostOptions {
            samples,
            catalogue,
            context,
            callback,
        }),
        None,
        None,
    )
}

#[expect(clippy::too_many_lines, reason = "one checked open transaction")]
fn open_menu(
    request: &abi::InventoryMenuOpen,
    expected_world: Option<abi::WorldRef>,
    controls: &[abi::InventoryMenuControl],
    validation: Option<(Vec<u8>, abi::InventoryMenuValidityCallback)>,
    ghost: Option<GhostOptions>,
    anchor: Option<(abi::Pos, u64)>,
    title: Option<TextComponent>,
) -> bool {
    if IN_CALLBACK.get() {
        return false;
    }
    // SAFETY: the request borrows the host's player for this call.
    let Some(player) = (unsafe { request.player.0.cast::<Player>().as_ref() }) else {
        return false;
    };
    if !(9..=54).contains(&request.count)
        || !request.count.is_multiple_of(9)
        || request.access.is_null()
        || request.title.len > 256
    {
        return false;
    }
    let Some(kind) = lock(&KINDS).get(&request.kind).copied() else {
        return false;
    };
    if kind.callback.is_none() {
        return false;
    }
    // SAFETY: the request borrows the complete array and title for this call.
    let access = unsafe { std::slice::from_raw_parts(request.access, request.count) };
    let Some(access): Option<Vec<_>> = access.iter().copied().map(decode_access).collect() else {
        return false;
    };
    let world = player.world();
    if expected_world
        .is_some_and(|expected| !ptr::eq(expected, ptr::from_ref(world.as_ref()).cast()))
    {
        return false;
    }
    let id = (world.uuid, request.kind, request.inventory);
    let validity: Option<Arc<ValidateMenu>> = validation.map(|(context, callback)| {
        let check: Arc<ValidateMenu> = Arc::new(move |player| {
            if IN_CALLBACK.get() {
                return false;
            }
            let Some(player) = player.as_any().downcast_ref::<Player>() else {
                return false;
            };
            let world = player.world();
            if world.uuid != id.0 {
                return false;
            }
            let validity = abi::InventoryMenuValidity {
                player: abi::PlayerRef(ptr::from_ref(player).cast()),
                world: ptr::from_ref(world.as_ref()).cast(),
                inventory: id.2,
                context: Str::new(&context),
            };
            // SAFETY: player, world and owned context live through this synchronous call.
            invoke_callback(|| unsafe { callback(&raw const validity) })
        });
        check
    });
    if validity.as_ref().is_some_and(|check| !check(player)) {
        return false;
    }
    let Some(actions) = menu_actions(kind, id, &access, controls) else {
        return false;
    };
    let controls = actions.iter().fold(0, |mask, (slot, _)| mask | (1 << slot));
    if ghost.as_ref().is_some_and(|ghost| {
        ghost.samples == 0
            || ghost.samples >> access.len() != 0
            || access.iter().any(|slot| slot.take || slot.insert)
    }) {
        return false;
    }
    let view = if ghost.is_some() {
        // Ghost samples are per-view projections. Reopen always loads a fresh owner image.
        Arc::new(Mutex::new(None))
    } else {
        let mut open = lock(&INVENTORIES);
        open.retain(|_, inventory| inventory.strong_count() != 0);
        open.get(&id).and_then(Weak::upgrade).unwrap_or_else(|| {
            let inventory = Arc::new(Mutex::new(None));
            open.insert(id, Arc::downgrade(&inventory));
            inventory
        })
    };
    let inventory = {
        let mut current = lock(&view);
        if current.is_none() {
            *current = initialize_inventory(request).map(|slots| LiveInventory {
                slots: Arc::new(slots),
                controls,
            });
        }
        let Some(inventory) = current.as_ref().filter(|inventory| {
            inventory.slots.size() == access.len() && inventory.controls == controls
        }) else {
            return false;
        };
        Arc::clone(&inventory.slots)
    };
    if expected_world.is_some() && !Arc::ptr_eq(&world, &player.world()) {
        return false;
    }
    let tracked = match anchor {
        Some((pos, incarnation)) => {
            let Some(viewer) = openers::track(&world, pos, incarnation, player.gameprofile.id)
            else {
                return false;
            };
            Some(viewer)
        }
        None => None,
    };
    player.increment_screen_handler_sync_id();
    let Some(mut menu) = NativeMenu::new(
        player.screen_handler_sync_id.load(Ordering::Relaxed),
        player,
        inventory,
        access,
        Arc::new(move |player, transfer| {
            let _keep_view_alive = (&view, &tracked);
            persist(kind, id, player, transfer)
        }),
    ) else {
        return false;
    };
    if let Some(validity) = validity {
        menu.set_validity(validity);
    }
    for (index, action) in actions {
        if !menu.set_slot_action(index, Arc::new(move |player| action(player, false))) {
            return false;
        }
    }
    if let Some(ghost) = ghost {
        let action = ghost_action(id, ghost.context, ghost.callback);
        let installed = if ghost.catalogue {
            menu.set_catalogue_actions((id.1, id.2), ghost.samples, action)
        } else {
            menu.set_ghost((id.1, id.2), ghost.samples, action)
        };
        if !installed || !menu.can_use(player) {
            return false;
        }
    }
    let title = title.unwrap_or_else(|| {
        // SAFETY: the fallback title bytes are borrowed through this call.
        menu_title(unsafe { request.title.str() })
    });
    carry_cursor(player);
    player.open_handled_screen_direct(Arc::new(Mutex::new(menu)), &title);
    true
}

/// Mods refresh a view by reopening it, where source mods update it in place, so the held
/// stack moves to the new view instead of dropping back into the inventory on close.
fn carry_cursor(player: &Player) {
    let handler = lock(&player.current_screen_handler).clone();
    let mut handler = lock(&handler);
    if let Some(previous) = handler.as_any_mut().downcast_mut::<NativeMenu>() {
        previous.preserve_cursor_for_reopen();
    }
}

fn initialize_inventory(request: &abi::InventoryMenuOpen) -> Option<MenuInventory> {
    MenuInventory::new(initialize_stacks(request)?)
}

fn initialize_descriptors(request: &abi::InventoryMenuOpen) -> Option<Vec<Str>> {
    let mut initial = vec![Str::EMPTY; request.count];
    // SAFETY: the caller keeps its initializer alive until open returns.
    if !invoke_callback(|| unsafe {
        (request.initialize)(
            request.initialize_context,
            initial.as_mut_ptr(),
            initial.len(),
        )
    }) {
        return None;
    }
    Some(initial)
}

fn initialize_stacks(request: &abi::InventoryMenuOpen) -> Option<Vec<ItemStack>> {
    initialize_descriptors(request)?
        .into_iter()
        .map(|stack| {
            if stack.len == 0 {
                Some(ItemStack::EMPTY.clone())
            } else {
                stacks::read_stack(stack)
            }
        })
        .collect()
}

fn menu_actions(
    kind: Kind,
    id: InventoryId,
    access: &[SlotAccess],
    controls: &[abi::InventoryMenuControl],
) -> Option<Vec<(usize, ControlAction)>> {
    let mut seen = [false; 54];
    controls
        .iter()
        .map(|control| {
            let index = usize::from(control.slot);
            let slot = access.get(index)?;
            if slot.take || slot.insert || std::mem::replace(&mut seen[index], true) {
                return None;
            }
            let callback = kind.action?;
            let tag = control.tag;
            let action: ControlAction = Arc::new(move |player, quick_move| {
                let Some(player) = player.as_any().downcast_ref::<Player>() else {
                    return;
                };
                let world = player.world();
                if world.uuid != id.0 {
                    return;
                }
                let action = abi::InventoryMenuActionClick {
                    base: abi::InventoryMenuAction {
                        player: abi::PlayerRef(ptr::from_ref(player).cast()),
                        world: ptr::from_ref(world.as_ref()).cast(),
                        inventory: id.2,
                        tag,
                    },
                    quick_move,
                };
                // SAFETY: player, world and action context live through this synchronous callback.
                unsafe { callback(&raw const action.base) };
            });
            Some((index, action))
        })
        .collect()
}

unsafe extern "C" fn action_quick_move(raw: *const abi::InventoryMenuAction) -> bool {
    // SAFETY: every action this host hands to the SDK has the extended context.
    unsafe { raw.cast::<abi::InventoryMenuActionClick>().as_ref() }
        .is_some_and(|action| action.quick_move)
}

fn ghost_action(
    id: InventoryId,
    context: Vec<u8>,
    callback: abi::InventoryMenuGhostCallback,
) -> Arc<GhostAction> {
    Arc::new(move |player, click| {
        let Some(player) = player.as_any().downcast_ref::<Player>() else {
            return;
        };
        let world = player.world();
        if world.uuid != id.0 {
            return;
        }
        let Some(bytes) = encode(&[click.stack.clone(), click.cursor.clone()]) else {
            return;
        };
        let action = abi::InventoryMenuGhostClick {
            player: abi::PlayerRef(ptr::from_ref(player).cast()),
            world: ptr::from_ref(world.as_ref()).cast(),
            inventory: id.2,
            context: Str::new(&context),
            kind: match click.kind {
                GhostClickKind::Pickup | GhostClickKind::SelectOne => abi::MENU_GHOST_PICKUP,
                GhostClickKind::QuickMove => abi::MENU_GHOST_QUICK_MOVE,
                GhostClickKind::Drag => abi::MENU_GHOST_DRAG,
                // Select-one is reserved for native catalogue controls.
            },
            slot: click
                .slot
                .and_then(|slot| i32::try_from(slot).ok())
                .unwrap_or(-1),
            player_slot: click
                .player_slot
                .and_then(|slot| i32::try_from(slot).ok())
                .unwrap_or(-1),
            button: if click.kind == GhostClickKind::SelectOne {
                abi::MENU_CATALOGUE_SINGLE
            } else {
                click.button
            },
            drag_slots: click.drag_slots,
            stack: bytes[0].as_deref().map_or(Str::EMPTY, Str::new),
            cursor: bytes[1].as_deref().map_or(Str::EMPTY, Str::new),
        };
        // SAFETY: the deferred action owns all borrowed bytes and runs outside the screen lock.
        unsafe { callback(&raw const action) };
    })
}

unsafe extern "C" fn restore_matching(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    targets: *const abi::InventoryMenuTarget,
    count: usize,
) -> bool {
    if IN_CALLBACK.get() {
        return false;
    }
    // SAFETY: the caller borrows the player and target array for this call.
    let Some(player) = (unsafe { player.0.cast::<Player>().as_ref() }) else {
        return false;
    };
    if !(1..=54).contains(&count) || targets.is_null() {
        return false;
    }
    // SAFETY: the caller borrows the non-null array of validated length through this call.
    let targets: Vec<_> = unsafe { std::slice::from_raw_parts(targets, count) }
        .iter()
        .map(|target| {
            (
                usize::from(target.menu_slot),
                (target.player_slot != abi::MENU_ANY_SLOT)
                    .then_some(usize::from(target.player_slot)),
            )
        })
        .collect();
    with_open_view(player, kind, inventory, |menu| {
        menu.restore_matching(player, &targets)
    })
}

/// Runs `call` on the player's open screen when it is a view of this registered inventory.
fn with_open_view(
    player: &Player,
    kind: u64,
    inventory: u64,
    call: impl FnOnce(&mut NativeMenu) -> bool,
) -> bool {
    let id = (player.world().uuid, kind, inventory);
    let Some(inventory) = legacy_inventory(id) else {
        return false;
    };
    let handler = lock(&player.current_screen_handler).clone();
    let mut handler = lock(&handler);
    handler
        .as_any_mut()
        .downcast_mut::<NativeMenu>()
        .is_some_and(|menu| menu.is_view_of(&inventory) && call(menu))
}

fn legacy_inventory(id: InventoryId) -> Option<Arc<MenuInventory>> {
    let view = lock(&INVENTORIES).get(&id).and_then(Weak::upgrade)?;
    lock(&view)
        .as_ref()
        .map(|inventory| Arc::clone(&inventory.slots))
}

/// Capture the validated registered menu before entering the player save fence.
pub fn withdrawal_view(
    player: &Player,
    (kind, inventory): (u64, u64),
) -> Option<Arc<Mutex<dyn ScreenHandler>>> {
    if IN_CALLBACK.get() {
        return None;
    }
    let id = (player.world().uuid, kind, inventory);
    let legacy = legacy_inventory(id);
    let screen = player.current_screen_handler.try_lock().ok()?.clone();
    {
        let handler = screen.try_lock().ok()?;
        let menu = handler.as_any().downcast_ref::<NativeMenu>()?;
        if !menu.can_use(player)
            || !(legacy.is_some_and(|inventory| menu.is_view_of(&inventory))
                || menu.is_ghost_view((id.1, id.2)))
        {
            return None;
        }
    }
    Some(screen)
}

/// Read only the cursor of the exact registered inventory currently on screen.
fn cursor_for_view(
    handler: &dyn ScreenHandler,
    id: InventoryId,
    legacy: Option<&Arc<MenuInventory>>,
    player: Option<&Player>,
) -> Option<ItemStack> {
    let matches = handler
        .as_any()
        .downcast_ref::<NativeMenu>()
        .is_some_and(|menu| {
            legacy.is_some_and(|inventory| menu.is_view_of(inventory))
                || (menu.is_ghost_view((id.1, id.2))
                    && player.is_some_and(|player| menu.can_use(player)))
        })
        || managed::is_open_view(handler, id);
    matches.then(|| lock(&handler.get_behaviour().cursor_stack).clone())
}

fn open_player<'a>(player: abi::PlayerRef) -> Option<&'a Player> {
    if IN_CALLBACK.get() {
        return None;
    }
    // SAFETY: the caller borrows the player for this call.
    unsafe { player.0.cast::<Player>().as_ref() }
}

unsafe extern "C" fn accept_cursor(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    slots: u64,
) -> bool {
    let Some(player) = open_player(player) else {
        return false;
    };
    let id = (player.world().uuid, kind, inventory);
    let handler = lock(&player.current_screen_handler).clone();
    let managed = managed::accept_cursor_clicks(&mut *lock(&handler), id, slots);
    managed.unwrap_or_else(|| {
        with_open_view(player, kind, inventory, |menu| {
            menu.accept_cursor_clicks(slots)
        })
    })
}

unsafe extern "C" fn allow_result_actions(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    slots: u64,
) -> bool {
    let Some(player) = open_player(raw) else {
        return false;
    };
    let id = (player.world().uuid, kind, inventory);
    let handler = lock(&player.current_screen_handler).clone();
    managed::allow_result_actions(&mut *lock(&handler), id, slots)
}

unsafe extern "C" fn cursor(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    out: abi::Sink,
) -> bool {
    let Some(player) = open_player(player) else {
        return false;
    };
    let id = (player.world().uuid, kind, inventory);
    let legacy = legacy_inventory(id);
    let handler = lock(&player.current_screen_handler).clone();
    let Some(stack) = cursor_for_view(&*lock(&handler), id, legacy.as_ref(), Some(player)) else {
        return false;
    };
    if stack.is_empty() {
        return true;
    }
    let Some(nbt) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(nbt).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the sink copies the borrowed bytes before returning.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

fn stack_or_empty(stack: Str) -> Option<ItemStack> {
    if stack.len == 0 {
        Some(ItemStack::EMPTY.clone())
    } else {
        stacks::read_stack(stack)
    }
}

unsafe extern "C" fn replace_cursor(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    expected: Str,
    replacement: Str,
) -> bool {
    let (Some(player), Some(expected), Some(replacement)) = (
        open_player(player),
        stack_or_empty(expected),
        stack_or_empty(replacement),
    ) else {
        return false;
    };
    with_open_view(player, kind, inventory, |menu| {
        menu.replace_cursor(&expected, replacement)
    })
}

fn encode(stacks: &[ItemStack]) -> Option<Vec<Option<bytes::Bytes>>> {
    stacks
        .iter()
        .map(|stack| {
            if stack.is_empty() {
                Some(None)
            } else {
                let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
                (bytes.len() <= abi::MAX_STACK_BYTES).then_some(Some(bytes))
            }
        })
        .collect()
}

fn persist(
    kind: Kind,
    id: InventoryId,
    player: &dyn InventoryPlayer,
    transfer: &MenuTransfer<'_>,
) -> bool {
    let Some(callback) = kind.callback else {
        return false;
    };
    let Some(player) = player.as_any().downcast_ref::<Player>() else {
        return false;
    };
    let world = player.world();
    if world.uuid != id.0 {
        return false;
    }
    let raw_world = ptr::from_ref(world.as_ref()).cast();
    if !transfer.drops.is_empty() && transfer.player_save.is_none() {
        return false;
    }
    let checkpoint = match transfer.player_save {
        Some(_) => match crate::menu_checkpoint::Pending::prepare(player, transfer) {
            Some(checkpoint) => Some(checkpoint),
            None => return false,
        },
        None => None,
    };
    if !transfer.container_changed() && transfer.overflow.is_empty() {
        return persist_player_only(player, raw_world, checkpoint.as_ref());
    }
    let (Some(before), Some(bytes), Some(overflow_bytes)) = (
        encode(transfer.before_container),
        encode(transfer.after_container),
        encode(transfer.overflow),
    ) else {
        return false;
    };
    let stacks: Vec<_> = bytes
        .iter()
        .map(|bytes| bytes.as_deref().map_or(Str::EMPTY, Str::new))
        .collect();
    let overflow: Vec<_> = overflow_bytes
        .iter()
        .flatten()
        .map(|bytes| Str::new(bytes))
        .collect();
    let mut transaction = Transaction::new(raw_world, kind.owner)
        .with_before_slots(before)
        .with_checkpoint(checkpoint, player.requires_durable_menu_checkpoint());
    let change = abi::InventoryMenuChange {
        world: raw_world,
        player_uuid: *player.gameprofile.id.as_bytes(),
        inventory: id.2,
        stacks: stacks.as_ptr(),
        count: stacks.len(),
        overflow: overflow.as_ptr(),
        overflow_count: overflow.len(),
        transaction: (&raw mut transaction).cast(),
        commit: Transaction::commit,
    };
    // SAFETY: the world, trial stacks and transaction live through this synchronous callback.
    invoke_callback(|| unsafe { callback(&raw const change) });
    transaction.publish_checkpoint(player);
    transaction.committed
}

fn persist_player_only(
    player: &Player,
    world: abi::WorldRef,
    checkpoint: Option<&crate::menu_checkpoint::Pending>,
) -> bool {
    let Some(checkpoint) = checkpoint else {
        return !player.requires_durable_menu_checkpoint();
    };
    if !crate::saved_data::commit_menu(world, checkpoint, None) {
        return false;
    }
    if let Some(metadata) = crate::menu_checkpoint::metadata(&checkpoint.nbt) {
        player.menu_checkpoint.store(metadata);
    }
    true
}

#[cfg(test)]
mod registration_tests {
    use super::*;

    unsafe extern "C" fn legacy(_: *const abi::InventoryMenuChange) {}
    unsafe extern "C" fn managed(_: *const abi::InventoryMenuManagedChange) {}
    unsafe extern "C" fn legacy_action(_: *const abi::InventoryMenuAction) {}
    unsafe extern "C" fn managed_action(_: *const abi::InventoryMenuAction) {}

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "the fixture initializes the full registration transaction"
    )]
    fn legacy_and_managed_menus_have_distinct_registrations() {
        let registry = crate::Registry::default();
        let mut staging = crate::Staging {
            registry: &registry,
            package: None,
            mod_idx: 0,
            entity_types: Vec::new(),
            blocks: Vec::new(),
            commands: Vec::new(),
            command_trees: Vec::new(),
            on_stopping: None,
            on_player_join: None,
            on_config_reload: None,
            on_started: None,
            on_first_strike: None,
            villager_work: None,
            world_lifecycle: None,
            content: Vec::new(),
            content_index: std::collections::HashMap::new(),
            content_items: Vec::new(),
            content_hooks: crate::content::Hooks::default(),
            state_cache: crate::content::StateCache::default(),
            mobs: Vec::new(),
            mob_ai: std::collections::BTreeMap::default(),
            criterion_triggers: Vec::new(),
            custom_statistics: Vec::new(),
            advancement_completed: None,
            target_veto: None,
            saved_keys: Vec::new(),
            player_death: None,
            player_death_with_kept_inventory: None,
            player_damage: None,
            living_knockback: None,
            brewed_potion: None,
            pre_actions: crate::interaction::PreActions::default(),
            projectile_impact: None,
            hurt_cooldown: None,
            inventory_menu: Registration::default(),
            native_actor: None,
            native_minecarts: Vec::new(),
            private_container: None,
            services: Vec::new(),
            player_actions: Vec::new(),
            equipment: Vec::new(),
            item_destroyed: None,
            item_loss: None,
            item_void: None,
            item_tick_below: None,
            item_explosion_immunity: None,
            item_pickup: None,
            block_pick: None,
            journaled_block_pick: None,
            disabled_structure_sets: Vec::new(),
            disabled_pack_items: Vec::new(),
            disabled_pack_resources: Vec::new(),
            worldgen_features: Vec::new(),
            worldgen_pools: Vec::new(),
            configured_features: crate::worldgen_configured_features::Registrations::new(),
            worldgen_biome_selectors: Vec::new(),
            worldgen_surface_rules: Vec::new(),
            procedural_structures: pumpkin_world::generation::structure::native::Registry::new(),
            structure_replacements: Vec::new(),
            loot_pools: None,
            loot_tables: None,
            loot_weighted_entries: Vec::new(),
            loot_result_transforms: Vec::new(),
            crafting_finishers: Vec::new(),
            native_crafting: Vec::new(),
            custom_effects: Vec::new(),
            brewing: crate::brewing::Registration::default(),
            trade_compost: crate::trade_compost::Registration::default(),
            anvil: crate::anvil::Registration::default(),
            native_block_rules: crate::native_block_rules::Registration::default(),
            living_death: None,
            spawner_tick: None,
            enchantment_support: Vec::new(),
        };
        let reg = (&raw mut staging).cast();
        let (mut legacy_id, mut managed_id) = (0, 0);
        // SAFETY: reg points to the live staging record and outputs are writable.
        unsafe {
            assert_eq!(stage_action(reg, legacy_action), code::INVALID_DEFINITION);
            assert_eq!(stage_kind(reg, legacy, &raw mut legacy_id), code::OK);
            assert_eq!(stage_action(reg, legacy_action), code::OK);
            assert_eq!(stage_managed(reg, managed, &raw mut managed_id), code::OK);
            assert_eq!(stage_action(reg, managed_action), code::OK);
            assert_eq!(
                stage_kind(reg, legacy, &raw mut legacy_id),
                code::DUPLICATE_ID
            );
            assert_eq!(
                stage_managed(reg, managed, &raw mut managed_id),
                code::DUPLICATE_ID
            );
        };
        assert_ne!(legacy_id, managed_id);
        register("test:mixed_menu", staging.inventory_menu);
        let mut kinds = lock(&KINDS);
        let acts = |action: Option<abi::InventoryMenuActionCallback>,
                    expected: abi::InventoryMenuActionCallback| {
            action.is_some_and(|action| std::ptr::fn_addr_eq(action, expected))
        };
        assert!(kinds.remove(&legacy_id).is_some_and(|kind| {
            kind.callback.is_some() && kind.managed.is_none() && acts(kind.action, legacy_action)
        }));
        assert!(kinds.remove(&managed_id).is_some_and(|kind| {
            kind.callback.is_none() && kind.managed.is_some() && acts(kind.action, managed_action)
        }));
    }
}
