use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ptr,
    sync::{
        Arc, LazyLock, Mutex, PoisonError, RwLock, Weak,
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

pub mod cooking_awards;
pub mod hotbar_debit;
pub mod managed;
pub mod openers;
pub mod paid_control;
pub mod presentation;
pub mod recipe_book;
pub mod worn_cargo;
pub mod worn_cargo_session;
pub use presentation::{
    LIVE_TEXT_TABLE as NATIVE_SCREEN_TEXT_PREVIEW, TEXT_TABLE as NATIVE_SCREEN_TEXT,
};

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
    mod_idx: usize,
    callback: Option<abi::InventoryMenuCallback>,
    managed: Option<abi::InventoryMenuManagedCallback>,
    action: Option<abi::InventoryMenuActionCallback>,
    catalogue_wheel: bool,
    catalogue_insert: bool,
    catalogue_preview: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Registration {
    binding: Option<(u64, abi::InventoryMenuCallback)>,
    managed: Option<(u64, abi::InventoryMenuManagedCallback)>,
    legacy_action: Option<abi::InventoryMenuActionCallback>,
    managed_action: Option<abi::InventoryMenuActionCallback>,
    last_managed: bool,
    catalogue_wheel: bool,
    catalogue_insert: bool,
    catalogue_preview: bool,
}

type InventoryId = (Uuid, u64, u64);
enum ControlPress<'a> {
    Click {
        quick_move: bool,
        result: Option<&'a AtomicU64>,
        cursor_offer: Option<ItemStack>,
        primary_result_cursor: Option<ItemStack>,
        paid_view: Option<Arc<AtomicU64>>,
    },
    Hotbar(u8),
}
type ControlAction = Arc<dyn Fn(&dyn InventoryPlayer, ControlPress<'_>) + Send + Sync>;

#[repr(C)]
struct HotbarActionContext {
    base: abi::InventoryMenuActionClick,
    hotbar: abi::InventoryMenuHotbarPress,
    debit_ticket: u64,
    cursor_debit_ticket: u64,
}
type OpenInventory = Mutex<Option<LiveInventory>>;

struct LiveInventory {
    slots: Arc<MenuInventory>,
    controls: u64,
}
static NEXT_KIND: AtomicU64 = AtomicU64::new(1);
static KINDS: LazyLock<RwLock<HashMap<u64, Kind>>> = LazyLock::new(RwLock::default);
static INVENTORIES: LazyLock<Mutex<HashMap<InventoryId, Weak<OpenInventory>>>> =
    LazyLock::new(Mutex::default);

pub type ScreenView = Arc<Mutex<dyn ScreenHandler>>;

type CataloguePayment = (Option<usize>, &'static pumpkin_data::item::Item);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatalogueDeviceGesture {
    Cursor,
    CursorInsert,
    QuickResult,
    QuickPlayer(usize),
}

#[derive(Clone, Copy)]
struct CatalogueDispatch {
    id: InventoryId,
    registered_owner: usize,
    player: Uuid,
    screen: *const Mutex<dyn ScreenHandler>,
    used: bool,
    bucket_quick: Option<bool>,
    cursor_bucket: bool,
    bucket_deposit: Option<CataloguePayment>,
    fluid_container: Option<CataloguePayment>,
    device_gesture: Option<CatalogueDeviceGesture>,
}

thread_local! {
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
    static CATALOGUE_DISPATCH: Cell<Option<CatalogueDispatch>> = const { Cell::new(None) };
    static BUCKET_RESULT: Cell<Option<(CatalogueDispatch, bool)>> = const { Cell::new(None) };
    // An actual primary result control owns the exact cursor at its click,
    // including an empty cursor. None still denotes a legacy/deferred call.
    static PRIMARY_RESULT_CURSOR: RefCell<Option<ItemStack>> = const { RefCell::new(None) };
}

// Keep normal result callbacks separate from the typed catalogue's V7/V8 token.
struct BucketResultGuard {
    previous: Option<(CatalogueDispatch, bool)>,
    previous_cursor: Option<ItemStack>,
}

impl BucketResultGuard {
    fn enter(
        player: &Player,
        id: InventoryId,
        owner: usize,
        slot: usize,
        quick: bool,
        view_marker: Option<&AtomicU64>,
        primary_cursor: Option<ItemStack>,
    ) -> Self {
        let previous = BUCKET_RESULT.take();
        let previous_cursor = PRIMARY_RESULT_CURSOR.with(|scope| scope.replace(primary_cursor));
        if previous.is_none()
            && let Some(marker) = view_marker
            && let Ok(current) = player.current_screen_handler.try_lock()
            && let Ok(handler) = current.try_lock()
            && let Some(screen) = handler
                .as_any()
                .downcast_ref::<managed::screen::ManagedScreen>()
            && screen.is_result_from(slot, marker)
            && managed::is_open_view(&*handler, id)
        {
            BUCKET_RESULT.set(Some((
                CatalogueDispatch {
                    id,
                    registered_owner: owner,
                    player: player.gameprofile.id,
                    screen: Arc::as_ptr(&current),
                    used: false,
                    bucket_quick: None,
                    cursor_bucket: false,
                    bucket_deposit: None,
                    fluid_container: None,
                    device_gesture: None,
                },
                quick,
            )));
        }
        Self {
            previous,
            previous_cursor,
        }
    }
}

impl Drop for BucketResultGuard {
    fn drop(&mut self) {
        BUCKET_RESULT.set(self.previous);
        PRIMARY_RESULT_CURSOR.with(|scope| {
            let _ = scope.replace(self.previous_cursor.take());
        });
    }
}

/// Consume only this actual managed result click; no panel, ghost or legacy fallback.
pub fn bucket_result_view(
    player: &Player,
    menu: (u64, u64),
    quick: bool,
    owns: impl FnOnce(&str) -> bool,
) -> Option<ScreenView> {
    let (mut scope, physical_quick) = BUCKET_RESULT.get()?;
    if scope.used
        || physical_quick != quick
        || scope.player != player.gameprofile.id
        || scope.id != (player.world().uuid, menu.0, menu.1)
    {
        return None;
    }
    scope.used = true;
    BUCKET_RESULT.set(Some((scope, quick)));
    let registered = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&menu.0)
        .copied()?;
    if registered.mod_idx != scope.registered_owner
        || registered.managed.is_none()
        || !owns(registered.owner)
    {
        return None;
    }
    let screen = withdrawal_view(player, menu, true)?;
    ptr::eq(scope.screen, Arc::as_ptr(&screen)).then_some(screen)
}

struct CatalogueDispatchGuard;

impl CatalogueDispatchGuard {
    fn enter(scope: CatalogueDispatch) -> Option<Self> {
        if CATALOGUE_DISPATCH.get().is_some() {
            return None;
        }
        CATALOGUE_DISPATCH.set(Some(scope));
        Some(Self)
    }
}

impl Drop for CatalogueDispatchGuard {
    fn drop(&mut self) {
        CATALOGUE_DISPATCH.set(None);
    }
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
                                                size: size_of::<abi::InventoryMenuV1DisplayNames>(),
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

const RESULT_MENU: abi::InventoryMenuV1ResultActions = abi::InventoryMenuV1ResultActions {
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

pub static INVENTORY_MENU: abi::InventoryMenuV1DisplayNames = abi::InventoryMenuV1DisplayNames {
    base: abi::InventoryMenuV1RouteFilter {
        base: RESULT_MENU,
        restrict_routes: managed::restrict_routes,
    },
    open_named_actions,
    open_named_managed: managed::open_named,
};

pub static MANAGED_CATALOGUE: abi::InventoryMenuManagedCatalogueV1 =
    abi::InventoryMenuManagedCatalogueV1 {
        size: size_of::<abi::InventoryMenuManagedCatalogueV1>(),
        allow: allow_managed_catalogue,
    };

pub static HOTBAR_ACTIONS: abi::InventoryMenuHotbarActionsV1 = abi::InventoryMenuHotbarActionsV1 {
    size: size_of::<abi::InventoryMenuHotbarActionsV1>(),
    allow: allow_hotbar_actions,
    action_hotbar,
};

pub static RETURN: abi::InventoryMenuReturnV1 = abi::InventoryMenuReturnV1 {
    size: size_of::<abi::InventoryMenuReturnV1>(),
    open: managed::open_returning,
};

pub static RETURN_V2: abi::InventoryMenuReturnV2 = abi::InventoryMenuReturnV2 {
    base: abi::InventoryMenuReturnV1 {
        size: size_of::<abi::InventoryMenuReturnV2>(),
        open: managed::open_returning,
    },
    open_dropping: managed::open_dropping,
};

pub static RETURN_SLOT: abi::InventoryMenuReturnSlotV1 = abi::InventoryMenuReturnSlotV1 {
    size: size_of::<abi::InventoryMenuReturnSlotV1>(),
    slot: Transaction::return_slot,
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

// Invalid as a resource identifier: even an older companion treats this optional
// layout as absent rather than interpreting the player's visible text as a layout.
const DISPLAY_NAME_MARKER: &str = "moddedmc:screen/!display";

/// A device's saved name is display data, never the native layout marker.
/// Preserve its styling/translation while stripping actions even in children.
fn display_name(raw: Str) -> Option<TextComponent> {
    if raw.ptr.is_null() || raw.len == 0 || raw.len > abi::MAX_MENU_VALIDITY_CONTEXT {
        return None;
    }
    // SAFETY: the open call borrows this checked, bounded NBT field.
    let mut root = crate::content::read_nbt(unsafe { raw.bytes() })?;
    let mut title = root.child_tags.remove("title")?;
    strip_title_interactions(&mut title);
    Some(
        TextComponent::empty()
            .insertion(DISPLAY_NAME_MARKER.to_owned())
            .add_child(TextComponent::from_nbt(&title)),
    )
}

fn strip_title_interactions(tag: &mut pumpkin_nbt::tag::NbtTag) {
    use pumpkin_nbt::tag::NbtTag;
    match tag {
        NbtTag::Compound(value) => {
            for key in [
                "insertion",
                "click_event",
                "hover_event",
                "clickEvent",
                "hoverEvent",
            ] {
                value.child_tags.remove(key);
            }
            value
                .child_tags
                .values_mut()
                .for_each(strip_title_interactions);
        }
        NbtTag::List(parts) => parts.iter_mut().for_each(strip_title_interactions),
        _ => {}
    }
}

#[test]
fn device_title_keeps_visual_children_but_not_layout_or_input_actions() -> Result<(), &'static str>
{
    use pumpkin_nbt::{NbtCompound, tag::NbtTag};

    let mut suffix = NbtCompound::new();
    suffix.put_string("text", "Hall".to_owned());
    suffix.put_byte("bold", 1);
    suffix.put_string(
        "insertion",
        "moddedmc:screen/moddedmc:search_status_47".to_owned(),
    );
    let mut click = NbtCompound::new();
    click.put_string("action", "suggest_command".to_owned());
    click.put_string("command", "/help".to_owned());
    suffix.put_compound("click_event", click);
    let mut named = NbtCompound::new();
    named.put_string("text", "Ore ".to_owned());
    named.put_string("color", "aqua".to_owned());
    named.put_list("extra", vec![NbtTag::Compound(suffix)]);
    let mut root = NbtCompound::new();
    root.put_compound("title", named);
    let bytes = Nbt::from(root).write_canonical();
    let title = display_name(Str::new(&bytes)).ok_or("expected valid title")?;
    assert_eq!(
        title.0.style.insertion.as_deref(),
        Some(DISPLAY_NAME_MARKER)
    );
    let visual = &title.0.extra[0];
    assert!(visual.style.color.is_some());
    assert_eq!(visual.extra[0].style.bold, Some(true));
    assert!(visual.extra[0].style.insertion.is_none());
    assert!(visual.extra[0].style.click_event.is_none());
    Ok(())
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

/// Only the module's currently staged managed kind may elect to receive new input.
unsafe extern "C" fn stage_catalogue_wheel(reg: Reg, kind: u64) -> i32 {
    // SAFETY: the SDK lends the current module's staging context during registration.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    enable_staged_input(staged, kind, |staging| &mut staging.catalogue_wheel)
}

unsafe extern "C" fn stage_catalogue_insert(reg: Reg, kind: u64) -> i32 {
    // SAFETY: the caller lends this module's live registration context.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    enable_staged_input(staged, kind, |staging| &mut staging.catalogue_insert)
}

unsafe extern "C" fn stage_catalogue_preview(reg: Reg, kind: u64) -> i32 {
    // SAFETY: the caller lends this module's live registration context.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    enable_staged_input(staged, kind, |staging| &mut staging.catalogue_preview)
}

fn enable_staged_input(
    staged: &mut Registration,
    kind: u64,
    field: fn(&mut Registration) -> &mut bool,
) -> i32 {
    if staged.managed.is_none_or(|(id, _)| id != kind) {
        return code::INVALID_DEFINITION;
    }
    let flag = field(staged);
    if *flag {
        return code::DUPLICATE_ID;
    }
    *flag = true;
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

pub fn register(owner: &'static str, mod_idx: usize, registration: Registration) {
    if let Some((id, callback)) = registration.binding {
        KINDS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Kind {
                    owner,
                    mod_idx,
                    callback: Some(callback),
                    managed: None,
                    action: registration.legacy_action,
                    catalogue_wheel: false,
                    catalogue_insert: false,
                    catalogue_preview: false,
                },
            );
    }
    if let Some((id, callback)) = registration.managed {
        KINDS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Kind {
                    owner,
                    mod_idx,
                    callback: None,
                    managed: Some(callback),
                    action: registration.managed_action,
                    catalogue_wheel: registration.catalogue_wheel,
                    catalogue_insert: registration.catalogue_insert,
                    catalogue_preview: registration.catalogue_preview,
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
    open_actions_impl(request, world, controls, count, None)
}

unsafe extern "C" fn open_named_actions(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    controls: *const abi::InventoryMenuControl,
    count: usize,
    name: Str,
) -> bool {
    open_actions_impl(request, world, controls, count, display_name(name))
}

fn open_actions_impl(
    request: *const abi::InventoryMenuOpen,
    world: abi::WorldRef,
    controls: *const abi::InventoryMenuControl,
    count: usize,
    name: Option<TextComponent>,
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
        .is_some_and(|request| open_menu(request, Some(world), controls, None, None, None, name))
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
    let Some(kind) = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&request.kind)
        .copied()
    else {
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
        if !menu.set_slot_action(
            index,
            Arc::new(move |player| {
                action(
                    player,
                    ControlPress::Click {
                        quick_move: false,
                        result: None,
                        cursor_offer: None,
                        primary_result_cursor: None,
                        paid_view: None,
                    },
                );
            }),
        ) {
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
            let action: ControlAction = Arc::new(move |player, press| {
                let Some(player) = player.as_any().downcast_ref::<Player>() else {
                    return;
                };
                let world = player.world();
                if world.uuid != id.0 {
                    return;
                }
                let (quick_move, hotbar, result, cursor_offer, primary_cursor, paid_view) =
                    match press {
                        ControlPress::Click {
                            quick_move,
                            result,
                            cursor_offer,
                            primary_result_cursor,
                            paid_view,
                        } => (
                            quick_move,
                            u8::MAX,
                            result,
                            cursor_offer,
                            primary_result_cursor,
                            paid_view,
                        ),
                        ControlPress::Hotbar(slot) => (false, slot, None, None, None, None),
                    };
                let cursor_debit_ticket = cursor_offer
                    .and_then(|offer| hotbar_debit::capture(player, id, index, None, offer, result))
                    .unwrap_or(0);
                let stack = (hotbar < 9 || hotbar == abi::MENU_SWAP_OFFHAND)
                    .then(|| player.inventory().get_slot(usize::from(hotbar)));
                let mut debit_ticket = 0;
                let offer = if let Some(stack) = stack.filter(|stack| !stack.is_empty()) {
                    let Some(nbt) = stack.to_nbt() else {
                        return;
                    };
                    let bytes = Nbt::from(nbt).write_canonical().to_vec();
                    if bytes.len() > abi::MAX_STACK_BYTES {
                        return;
                    }
                    debit_ticket =
                        hotbar_debit::capture(player, id, index, Some(hotbar), stack, None)
                            .unwrap_or(0);
                    bytes
                } else {
                    Vec::new()
                };
                let action = HotbarActionContext {
                    base: abi::InventoryMenuActionClick {
                        base: abi::InventoryMenuAction {
                            player: abi::PlayerRef(ptr::from_ref(player).cast()),
                            world: ptr::from_ref(world.as_ref()).cast(),
                            inventory: id.2,
                            tag,
                        },
                        quick_move,
                    },
                    hotbar: abi::InventoryMenuHotbarPress {
                        slot: hotbar,
                        stack: Str::new(&offer),
                    },
                    debit_ticket,
                    cursor_debit_ticket,
                };
                let _scope = (hotbar == u8::MAX).then(|| {
                    BucketResultGuard::enter(
                        player,
                        id,
                        kind.mod_idx,
                        index,
                        quick_move,
                        result,
                        primary_cursor,
                    )
                });
                let _paid = paid_control::Guard::enter(
                    player,
                    id,
                    kind.mod_idx,
                    index,
                    paid_view.as_deref(),
                );
                // SAFETY: player, world and action context live through this synchronous callback.
                unsafe { callback(&raw const action.base.base) };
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

unsafe extern "C" fn action_hotbar(
    raw: *const abi::InventoryMenuAction,
) -> abi::InventoryMenuHotbarPress {
    // SAFETY: the live context is lent only for this callback.
    unsafe { action_swap_press(raw, false) }
}

pub unsafe extern "C" fn action_menu_offhand(
    raw: *const abi::InventoryMenuAction,
) -> abi::InventoryMenuHotbarPress {
    // SAFETY: the live context is lent only for this callback.
    unsafe { action_swap_press(raw, true) }
}

unsafe fn action_swap_press(
    raw: *const abi::InventoryMenuAction,
    offhand: bool,
) -> abi::InventoryMenuHotbarPress {
    // SAFETY: all live menu actions have this first-field context.
    unsafe { raw.cast::<HotbarActionContext>().as_ref() }
        .filter(|action| {
            if offhand {
                action.hotbar.slot == abi::MENU_SWAP_OFFHAND
            } else {
                action.hotbar.slot < 9
            }
        })
        .map_or(
            abi::InventoryMenuHotbarPress {
                slot: u8::MAX,
                stack: Str::EMPTY,
            },
            |action| action.hotbar,
        )
}

pub unsafe extern "C" fn action_hotbar_debit_ticket(raw: *const abi::InventoryMenuAction) -> u64 {
    // SAFETY: only the host's live menu callback lends the prefixed action.
    unsafe { raw.cast::<HotbarActionContext>().as_ref() }.map_or(0, |action| action.debit_ticket)
}

pub unsafe extern "C" fn action_cursor_debit_ticket(raw: *const abi::InventoryMenuAction) -> u64 {
    // SAFETY: only the host's live menu callback lends the prefixed action.
    unsafe { raw.cast::<HotbarActionContext>().as_ref() }
        .map_or(0, |action| action.cursor_debit_ticket)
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
    result: bool,
) -> Option<Arc<Mutex<dyn ScreenHandler>>> {
    if IN_CALLBACK.get() {
        return None;
    }
    let id = (player.world().uuid, kind, inventory);
    let legacy = (!result).then(|| legacy_inventory(id)).flatten();
    let screen = player.current_screen_handler.try_lock().ok()?.clone();
    {
        let handler = screen.try_lock().ok()?;
        let registered = !result
            && handler
                .as_any()
                .downcast_ref::<NativeMenu>()
                .is_some_and(|menu| {
                    legacy.is_some_and(|inventory| menu.is_view_of(&inventory))
                        || menu.is_ghost_view((id.1, id.2))
                })
            || managed::allows_withdrawal(&*handler, id, result);
        if !registered || !handler.can_use(player) {
            return None;
        }
    }
    Some(screen)
}

/// A synchronous physical primary result must still be in its original
/// managed handler with the exact cursor captured on that click. If that
/// result marker could not be admitted, never fall back to a same-ID screen.
/// Older deferred and non-primary callers keep the existing view path.
pub fn legacy_menu_result_view(
    player: &Player,
    menu: (u64, u64),
    expected: &ItemStack,
) -> Option<ScreenView> {
    match primary_result_cursor_matches(expected) {
        Some(true) => bucket_result_view(player, menu, false, |_| true),
        Some(false) => None,
        None => withdrawal_view(player, menu, true),
    }
}

fn primary_result_cursor_matches(expected: &ItemStack) -> Option<bool> {
    PRIMARY_RESULT_CURSOR.with(|scope| {
        scope
            .borrow()
            .as_ref()
            .map(|captured| crate::player_transactions::same(captured, expected))
    })
}

/// A player-only menu result may also be owned by one current managed
/// catalogue gesture. A registered view alone does not authorize the write.
pub fn catalogue_result_view(player: &Player, menu: (u64, u64)) -> Option<ScreenView> {
    catalogue_result_view_if(player, menu, |_| true)
}

/// Additional cell results can require exact participant ownership before consuming the same single-use token.
pub fn catalogue_result_view_if(
    player: &Player,
    menu: (u64, u64),
    owns: impl FnOnce(&'static str) -> bool,
) -> Option<ScreenView> {
    consume_catalogue_result(player, menu, |_| true, owns)
}

/// Linked carried bucket results are only available for the actual sample pickup or quick move.
pub fn linked_bucket_result_view(
    player: &Player,
    menu: (u64, u64),
    quick: bool,
    charged: bool,
    cursor_paid: bool,
    owns: impl FnOnce(&'static str) -> bool,
) -> Option<ScreenView> {
    let mode = if quick {
        CatalogueDeviceGesture::QuickResult
    } else {
        CatalogueDeviceGesture::Cursor
    };
    consume_catalogue_result(
        player,
        menu,
        |scope| {
            scope.bucket_quick == Some(quick)
                && (!charged || scope.device_gesture == Some(mode))
                && (!cursor_paid || charged && scope.cursor_bucket)
        },
        owns,
    )
}

/// Admit only the captured native cursor pickup or physically clicked quick-move.
pub fn linked_bucket_deposit_view(
    player: &Player,
    menu: (u64, u64),
    payer: Option<usize>,
    filled: &'static pumpkin_data::item::Item,
    charged: bool,
    owns: impl FnOnce(&'static str) -> bool,
) -> Option<ScreenView> {
    use CatalogueDeviceGesture::{Cursor, CursorInsert, QuickPlayer};
    consume_catalogue_result(
        player,
        menu,
        |scope| {
            scope
                .bucket_deposit
                .is_some_and(|(slot, item)| slot == payer && item.id == filled.id)
                && (!charged
                    || payer.map_or(
                        matches!(scope.device_gesture, Some(Cursor | CursorInsert)),
                        |slot| scope.device_gesture == Some(QuickPlayer(slot)),
                    ))
        },
        owns,
    )
}

/// Capture only the real singleton cursor or physically Shift-clicked main slot.
// A result-side Shift with a real cursor pays that cursor only for an
// owned registered-fluid fill. The old Pickup and physical-slot paths keep
// their original admission, including explicit cursor deposits.
fn linked_fluid_gesture(
    quick: Option<bool>,
    payer: Option<usize>,
    fill: bool,
    owned_registered: bool,
) -> bool {
    if payer.is_none() && quick == Some(true) {
        return owned_registered && fill;
    }
    !fill || payer.is_none() && quick == Some(false)
}

pub fn linked_fluid_container_view(
    player: &Player,
    menu: (u64, u64),
    payer: Option<usize>,
    item: &'static pumpkin_data::item::Item,
    fill: bool,
    owned_registered: bool,
    owns: impl FnOnce(&'static str) -> bool,
) -> Option<ScreenView> {
    consume_catalogue_result(
        player,
        menu,
        |scope| {
            linked_fluid_gesture(scope.bucket_quick, payer, fill, owned_registered)
                && scope
                    .fluid_container
                    .is_some_and(|(slot, observed)| slot == payer && observed.id == item.id)
        },
        owns,
    )
}

/// Consume the exact typed click once; a catalogue preview does not lend this scope.
pub fn linked_catalogue_device_view(
    player: &Player,
    menu: (u64, u64),
    requested: CatalogueDeviceGesture,
    owns: impl FnOnce(&'static str) -> bool,
) -> Option<ScreenView> {
    consume_catalogue_result(
        player,
        menu,
        |scope| {
            scope.device_gesture.is_some_and(|captured| {
                captured == requested
                    || (captured == CatalogueDeviceGesture::Cursor
                        && requested == CatalogueDeviceGesture::CursorInsert)
            })
        },
        owns,
    )
}

fn consume_catalogue_result(
    player: &Player,
    (kind, inventory): (u64, u64),
    admits_gesture: impl FnOnce(CatalogueDispatch) -> bool,
    owns: impl FnOnce(&'static str) -> bool,
) -> Option<ScreenView> {
    if IN_CALLBACK.get() {
        return None;
    }
    let mut scope = CATALOGUE_DISPATCH.get()?;
    let id = (player.world().uuid, kind, inventory);
    if scope.used
        || scope.id != id
        || scope.player != player.gameprofile.id
        || !admits_gesture(scope)
    {
        return None;
    }
    let registered = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&kind)
        .copied()?;
    if registered.mod_idx != scope.registered_owner
        || registered.managed.is_none()
        || !owns(registered.owner)
    {
        return None;
    }
    let view = player.current_screen_handler.try_lock().ok()?.clone();
    if !ptr::eq(scope.screen, Arc::as_ptr(&view)) {
        return None;
    }
    {
        let handler = view.try_lock().ok()?;
        if !managed::allows_withdrawal(&*handler, id, false) || !handler.can_use(player) {
            return None;
        }
    }
    // Keep the used token present until the callback unwinds, so it cannot
    // enter a second/nested dispatch or pay the same scoped input again.
    scope.used = true;
    CATALOGUE_DISPATCH.set(Some(scope));
    Some(view)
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

/// Capture only the native catalogue cursor or physically clicked singleton.
/// A modified insert click uses the existing checked panel binding.
fn linked_catalogue_payment(
    click: &pumpkin_inventory::native_menu::GhostClick,
) -> Option<(Option<usize>, &ItemStack)> {
    let (slot, payment) = match (click.kind, click.slot, click.player_slot, click.button) {
        (
            GhostClickKind::Pickup,
            Some(_),
            None,
            0 | 1 | abi::MENU_CATALOGUE_INSERT_ENTIRE | abi::MENU_CATALOGUE_INSERT_SINGLE,
        ) => (None, &click.cursor),
        (GhostClickKind::QuickMove, Some(_), Some(slot @ 0..=35), 0 | 1)
            if click.cursor.is_empty() =>
        {
            (Some(slot), &click.stack)
        }
        _ => return None,
    };
    (!payment.is_empty() && payment.item_count == 1).then_some((slot, payment))
}

fn linked_bucket_deposit_click(
    payment: Option<(Option<usize>, &ItemStack)>,
) -> Option<CataloguePayment> {
    use pumpkin_data::item::Item;
    let (slot, payment) = payment?;
    let item = payment.item;
    if item.id != Item::WATER_BUCKET.id && item.id != Item::LAVA_BUCKET.id {
        return None;
    }
    crate::player_transactions::same(payment, &ItemStack::new(1, item)).then_some((slot, item))
}

const fn catalogue_device_gesture(
    click: &pumpkin_inventory::native_menu::GhostClick,
) -> Option<CatalogueDeviceGesture> {
    use CatalogueDeviceGesture::{Cursor, CursorInsert, QuickPlayer, QuickResult};
    match (click.kind, click.slot, click.player_slot, click.button) {
        (GhostClickKind::Pickup, Some(_), None, 0 | 1) => Some(Cursor),
        (
            GhostClickKind::Pickup,
            Some(_),
            None,
            abi::MENU_CATALOGUE_INSERT_ENTIRE | abi::MENU_CATALOGUE_INSERT_SINGLE,
        ) => Some(CursorInsert),
        (GhostClickKind::QuickMove, Some(_), None, 0 | 1) => Some(QuickResult),
        (GhostClickKind::QuickMove, Some(_), Some(slot @ 0..=35), 0 | 1)
            if click.cursor.is_empty() =>
        {
            Some(QuickPlayer(slot))
        }
        _ => None,
    }
}

unsafe extern "C" fn allow_managed_catalogue(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    samples: u64,
    quick_move_inputs: u64,
    player_quick_move: bool,
    callback: abi::InventoryMenuGhostCallback,
) -> bool {
    let Some(player) = open_player(raw) else {
        return false;
    };
    let id = (player.world().uuid, kind, inventory);
    let Some(registered_owner) = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&kind)
        .filter(|kind| kind.managed.is_some())
        .map(|kind| kind.mod_idx)
    else {
        return false;
    };
    let current = lock(&player.current_screen_handler).clone();
    let witness = Arc::downgrade(&current);
    let mut handler = lock(&current);
    if !managed::is_open_view(&*handler, id) {
        return false;
    }
    let Some(screen) = handler
        .as_any_mut()
        .downcast_mut::<managed::screen::ManagedScreen>()
    else {
        return false;
    };
    let callback = ghost_action(id, screen.context.to_vec(), callback);
    let action: Arc<GhostAction> = Arc::new(move |actor, click| {
        let (Some(player), Some(screen)) =
            (actor.as_any().downcast_ref::<Player>(), witness.upgrade())
        else {
            return;
        };
        if player.world().uuid != id.0
            || !player
                .current_screen_handler
                .try_lock()
                .is_ok_and(|current| Arc::ptr_eq(&screen, &current))
        {
            return;
        }
        if click.button == abi::MENU_CATALOGUE_PREVIEW {
            // Presentation only. Do not lend the V7/V8 cursor or world settlement scope.
            callback(actor, click);
            return;
        }
        let bucket_quick =
            (click.slot.is_some() && click.player_slot.is_none() && matches!(click.button, 0 | 1))
                .then_some(match click.kind {
                    GhostClickKind::Pickup => Some(false),
                    GhostClickKind::QuickMove => Some(true),
                    _ => None,
                })
                .flatten();
        let payment = linked_catalogue_payment(click);
        let cursor_bucket = bucket_quick.is_some()
            && crate::player_transactions::same(
                &click.cursor,
                &ItemStack::new(1, &pumpkin_data::item::Item::BUCKET),
            );
        let Some(_scope) = CatalogueDispatchGuard::enter(CatalogueDispatch {
            id,
            registered_owner,
            player: player.gameprofile.id,
            screen: Arc::as_ptr(&screen),
            used: false,
            bucket_quick,
            cursor_bucket,
            bucket_deposit: linked_bucket_deposit_click(payment),
            fluid_container: payment.map(|(slot, stack)| (slot, stack.item)).or_else(|| {
                // Do not lend this new result cursor to the old bucket or
                // physical-slot scopes. It is still a real singleton click.
                (bucket_quick == Some(true) && !click.cursor.is_empty() && click.cursor.item_count == 1)
                    .then_some((None, click.cursor.item))
            }),
            device_gesture: catalogue_device_gesture(click),
        }) else {
            return;
        };
        callback(actor, click);
    });
    screen.allow_catalogue(samples, quick_move_inputs, player_quick_move, action)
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

unsafe extern "C" fn allow_hotbar_actions(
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
    managed::allow_hotbar_actions(&mut *lock(&handler), id, slots)
}

pub unsafe extern "C" fn allow_menu_offhand(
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
    let mut live = lock(&handler);
    if !managed::is_open_view(&*live, id) {
        return false;
    }
    live.as_any_mut()
        .downcast_mut::<managed::screen::ManagedScreen>()
        .is_some_and(|screen| screen.allow_swap_actions(slots, true))
}

pub unsafe extern "C" fn allow_menu_cursor_debit(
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
    let mut live = lock(&handler);
    if !managed::is_open_view(&*live, id) {
        return false;
    }
    live.as_any_mut()
        .downcast_mut::<managed::screen::ManagedScreen>()
        .is_some_and(|screen| screen.allow_cursor_debit(slots))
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
mod physical_result_tests {
    use super::{ItemStack, PRIMARY_RESULT_CURSOR, linked_fluid_gesture, primary_result_cursor_matches};
    use pumpkin_data::item::Item;

    #[test]
    fn registered_shift_result_pays_only_the_owned_actual_cursor() {
        assert!(linked_fluid_gesture(Some(true), None, true, true));
        assert!(!linked_fluid_gesture(Some(true), None, true, false));
        assert!(!linked_fluid_gesture(Some(true), None, false, true));
        assert!(!linked_fluid_gesture(Some(true), Some(0), true, true));
        assert!(linked_fluid_gesture(Some(false), None, true, false));
        assert!(linked_fluid_gesture(Some(false), None, false, false));
        assert!(linked_fluid_gesture(None, Some(0), false, false));
        assert!(!linked_fluid_gesture(None, None, true, true));
    }

    #[test]
    fn an_actual_empty_cursor_is_not_an_absent_primary_result_scope() {
        let offer = ItemStack::new(2, &Item::HONEYCOMB);
        let restored = ItemStack::new(64, &Item::HONEYCOMB);
        let previous = PRIMARY_RESULT_CURSOR.with(|scope| scope.replace(None));
        let absent = primary_result_cursor_matches(ItemStack::EMPTY);
        let _ = PRIMARY_RESULT_CURSOR.with(|scope| scope.replace(Some(offer.clone())));
        let exact = primary_result_cursor_matches(&offer);
        let wrong_empty = primary_result_cursor_matches(ItemStack::EMPTY);
        let wrong_count = primary_result_cursor_matches(&restored);
        let _ = PRIMARY_RESULT_CURSOR.with(|scope| scope.replace(Some(ItemStack::EMPTY.clone())));
        let empty = primary_result_cursor_matches(ItemStack::EMPTY);
        let wrong_offer = primary_result_cursor_matches(&offer);
        let _ = PRIMARY_RESULT_CURSOR.with(|scope| scope.replace(previous));
        assert_eq!(absent, None);
        assert_eq!(exact, Some(true));
        assert_eq!(wrong_empty, Some(false));
        assert_eq!(wrong_count, Some(false));
        assert_eq!(empty, Some(true));
        assert_eq!(wrong_offer, Some(false));
    }
}
