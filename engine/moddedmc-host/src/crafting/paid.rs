//! Match a visual native result without touching the archive. The same route is
//! re-selected from the exact paid grid on a real result take.

use std::{
    collections::HashMap,
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Str};
use pumpkin_data::{item::Item, item_stack::ItemStack};
use pumpkin_inventory::crafting::{
    crafting_screen_handler::{
        MatchedPaidCraft, RecipeResult, native_paid_preview_allowed,
        set_matched_paid_crafting_finisher,
    },
    recipes::RecipeInputInventory,
};

use super::{CraftResultSink, encode_grid_stack};
use crate::player_transactions::paid_crafting;

#[derive(Clone)]
enum Preview {
    Native(abi::CraftingMatchFn),
    Matched {
        result: Arc<str>,
        finish: abi::MatchedPaidCraftingPreviewFn,
    },
}

impl Preview {
    fn result_id(&self) -> Option<&str> {
        match self {
            Self::Native(_) => None,
            Self::Matched { result, .. } => Some(result),
        }
    }
}

#[derive(Clone)]
struct Route {
    owner: &'static str,
    archive: u64,
    preview: Preview,
    take: abi::PaidCraftingPlanFn,
}

pub struct PaidRegistration {
    recipe: String,
    anchor: String,
    archive: u64,
    preview: Preview,
    take: abi::PaidCraftingPlanFn,
}

type Routes = HashMap<String, HashMap<String, Route>>;
static ROUTES: LazyLock<RwLock<Routes>> = LazyLock::new(RwLock::default);

pub(super) unsafe extern "C" fn register(
    reg: abi::Reg,
    recipe: Str,
    anchor: Str,
    archive: u64,
    preview: abi::CraftingMatchFn,
    take: abi::PaidCraftingPlanFn,
) -> i32 {
    // SAFETY: exactly the register callback owns the staging handle.
    let staging = unsafe { crate::native::staging(reg) };
    stage(
        staging,
        recipe,
        anchor,
        archive,
        Preview::Native(preview),
        take,
    )
}

pub(super) unsafe extern "C" fn register_matched(
    reg: abi::Reg,
    recipe: Str,
    anchor: Str,
    result: Str,
    archive: u64,
    finish: abi::MatchedPaidCraftingPreviewFn,
    take: abi::PaidCraftingPlanFn,
) -> i32 {
    if result.len == 0 || result.len > 256 || result.ptr.is_null() {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: this register callback owns the staging and the bounded result ID.
    let (staging, result) = unsafe { (crate::native::staging(reg), result.str()) };
    if !crate::valid_resource_id(result) || !crate::content::staged_item(staging, result) {
        return abi::code::INVALID_DEFINITION;
    }
    stage(
        staging,
        recipe,
        anchor,
        archive,
        Preview::Matched {
            result: result.into(),
            finish,
        },
        take,
    )
}

fn stage(
    staging: &mut crate::Staging<'_>,
    recipe: Str,
    anchor: Str,
    archive: u64,
    preview: Preview,
    take: abi::PaidCraftingPlanFn,
) -> i32 {
    if recipe.len == 0
        || recipe.len > 256
        || recipe.ptr.is_null()
        || anchor.len == 0
        || anchor.len > 256
        || anchor.ptr.is_null()
    {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: the active registration owns both bounded names.
    let (recipe, anchor) = unsafe {
        (
            std::str::from_utf8(recipe.bytes()),
            std::str::from_utf8(anchor.bytes()),
        )
    };
    let (Ok(recipe), Ok(anchor)) = (recipe, anchor) else {
        return abi::code::INVALID_DEFINITION;
    };
    // The staged entry is its actual owner; release item namespaces may differ
    // from the native package ID used for that owner's saved archive.
    if !crate::valid_resource_id(recipe)
        || recipe.starts_with("minecraft:")
        || !crate::valid_resource_id(anchor)
        || !crate::content::staged_item(staging, anchor)
        || !staging
            .saved_keys
            .iter()
            .any(|(handle, _)| *handle == archive)
    {
        return abi::code::INVALID_DEFINITION;
    }
    if preview.result_id().is_some()
        && !staging
            .package
            .is_some_and(|package| super::has_packaged_recipe(package, recipe))
    {
        return abi::code::INVALID_DEFINITION;
    }
    if super::regular_serializer_registered(recipe)
        || staging
            .native_crafting
            .iter()
            .any(|entry| entry.serializer == recipe)
        || staging.paid_crafting.iter().any(|entry| {
            entry.recipe == recipe
                && (entry.anchor == anchor
                    || entry.preview.result_id().is_some() != preview.result_id().is_some())
        })
        || ROUTES
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(recipe)
            .is_some_and(|anchors| {
                anchors.contains_key(anchor)
                    || anchors.values().any(|route| {
                        route.preview.result_id().is_some() != preview.result_id().is_some()
                    })
            })
    {
        return abi::code::DUPLICATE_ID;
    }
    staging.paid_crafting.push(PaidRegistration {
        recipe: recipe.into(),
        anchor: anchor.into(),
        archive,
        preview,
        take,
    });
    abi::code::OK
}

pub fn register_paid_recipes(owner: &'static str, registrations: Vec<PaidRegistration>) {
    if registrations.is_empty() {
        return;
    }
    super::install_native_matcher();
    let _ = set_matched_paid_crafting_finisher(preview_matched);
    let _ = pumpkin_core::entity::player::install_paid_crafting_take_hook(take_result);
    let mut routes = ROUTES.write().unwrap_or_else(PoisonError::into_inner);
    for PaidRegistration {
        recipe,
        anchor,
        archive,
        preview,
        take,
    } in registrations
    {
        routes.entry(recipe).or_default().insert(
            anchor,
            Route {
                owner,
                archive,
                preview,
                take,
            },
        );
    }
}

pub(super) fn recipe_registered(recipe: &str) -> bool {
    ROUTES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(recipe)
        .is_some_and(|anchors| {
            anchors
                .values()
                .any(|route| route.preview.result_id().is_none())
        })
}

fn any_recipe_registered(recipe: &str) -> bool {
    ROUTES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(recipe)
}

fn route(recipe: &str, grid: &[ItemStack]) -> Option<Route> {
    let routes = ROUTES.read().unwrap_or_else(PoisonError::into_inner);
    let anchors = routes.get(recipe)?;
    let mut eligible = anchors.iter().filter_map(|(id, route)| {
        let item = Item::from_registry_key(id)?;
        grid.iter()
            .any(|stack| !stack.is_empty() && stack.item == item)
            .then(|| route.clone())
    });
    let selected = eligible.next()?;
    eligible.next().is_none().then_some(selected)
}

pub(super) fn preview(recipe: &str, input: &dyn RecipeInputInventory) -> Option<RecipeResult> {
    if !native_paid_preview_allowed(input) {
        return None;
    }
    let grid = grid_image(input);
    let Preview::Native(preview) = route(recipe, &grid)?.preview else {
        return None;
    };
    let saved: Vec<_> = grid.iter().map(encode_grid_stack).collect::<Option<_>>()?;
    let views: Vec<_> = saved.iter().map(|bytes| Str::new(bytes)).collect();
    let mut out = CraftResultSink::new(grid.len());
    // SAFETY: the exact server grid bytes and result collector are borrowed until return.
    unsafe {
        preview(
            recipe.into(),
            recipe.into(),
            input.get_width().try_into().ok()?,
            input.get_height().try_into().ok()?,
            views.as_ptr(),
            out.sink(),
        )
    }
    .then_some(())?;
    Some(out.finish(true)?.into_paid_preview())
}

fn grid_image(input: &dyn RecipeInputInventory) -> Vec<ItemStack> {
    (0..input.size())
        .map(|slot| input.get_stack(slot))
        .collect()
}

fn expected_result(item: &ItemStack, result: &str) -> bool {
    !item.is_empty() && item.item_count == 1 && item.item.identifier().as_ref() == result
}

fn preview_matched(
    recipe: &str,
    input: &dyn RecipeInputInventory,
    result: &mut RecipeResult,
) -> MatchedPaidCraft {
    if !any_recipe_registered(recipe) || !native_paid_preview_allowed(input) {
        return MatchedPaidCraft::Ordinary;
    }
    let grid = grid_image(input);
    let Some(Route {
        preview: Preview::Matched {
            result: expected,
            finish,
        },
        ..
    }) = route(recipe, &grid)
    else {
        return MatchedPaidCraft::Ordinary;
    };
    let ordinary = result.to_item_stack();
    if !expected_result(&ordinary, &expected) {
        return MatchedPaidCraft::Ordinary;
    }
    let (Some(saved), Some(native)) = (
        grid.iter()
            .map(encode_grid_stack)
            .collect::<Option<Vec<_>>>(),
        encode_grid_stack(&ordinary),
    ) else {
        return MatchedPaidCraft::Rejected;
    };
    let views: Vec<_> = saved.iter().map(|bytes| Str::new(bytes)).collect();
    let mut out = CraftResultSink::new(grid.len());
    // SAFETY: this callback receives only exact borrowed native matches and a bounded sink.
    match unsafe {
        finish(
            recipe.into(),
            views.as_ptr(),
            views.len(),
            Str::new(&native),
            out.sink(),
        )
    } {
        abi::MATCHED_CRAFT_ORDINARY => MatchedPaidCraft::Ordinary,
        abi::MATCHED_CRAFT_PAID => {
            if grid
                .iter()
                .any(|stack| stack.crafting_remainder_or_else(|| None).is_some())
                || result
                    .remaining_items
                    .as_ref()
                    .is_some_and(|items| items.iter().any(Option::is_some))
            {
                return MatchedPaidCraft::Rejected;
            }
            let Some(finished) = out
                .finish(true)
                .filter(|made| expected_result(&made.to_item_stack(), &expected))
            else {
                return MatchedPaidCraft::Rejected;
            };
            *result = finished;
            MatchedPaidCraft::Paid
        }
        _ => MatchedPaidCraft::Rejected,
    }
}

use pumpkin_core::entity::player::Player;
use pumpkin_inventory::{
    crafting::crafting_inventory::CraftingInventory,
    screen_handler::{InventoryPlayer, ScreenHandler},
};
use pumpkin_protocol::java::server::play::SlotActionType;
use std::sync::{Arc, Mutex, atomic::Ordering};

fn native_menu(screen: &dyn ScreenHandler) -> Option<(String, Arc<dyn RecipeInputInventory>)> {
    let screen = screen.as_any();
    if let Some(menu) = screen.downcast_ref::<super::CraftingTableScreenHandler>() {
        let input = menu.crafting_payment_input()?;
        Some((menu.selected_recipe_id()?, input))
    } else {
        let menu = screen.downcast_ref::<super::PlayerScreenHandler>()?;
        let input = menu.crafting_payment_input()?;
        Some((menu.selected_recipe_id()?, input))
    }
}

struct Claim {
    recipe: String,
    input: Arc<dyn RecipeInputInventory>,
    before: Vec<ItemStack>,
}

fn visible_claim(menu: &dyn ScreenHandler, action: &SlotActionType, button: i32) -> Option<Claim> {
    if matches!((action, button), (SlotActionType::Pickup, 1))
        && pumpkin_inventory::crafting::crafting_screen_handler::recipe_result_cycling_enabled()
        && menu.get_behaviour().cursor_stack.lock().ok()?.is_empty()
    {
        return None;
    }
    let (recipe, input) = native_menu(menu)?;
    if !any_recipe_registered(&recipe) {
        return None;
    }
    let before = grid_image(input.as_ref());
    Some(Claim {
        recipe,
        input,
        before,
    })
}

fn take_result(
    player: &Player,
    screen: &Arc<Mutex<dyn ScreenHandler>>,
    sync: u8,
    revision: i32,
    action: &SlotActionType,
    button: i32,
) -> bool {
    let Some(Claim {
        recipe,
        input,
        before,
    }) = screen
        .lock()
        .ok()
        .and_then(|menu| visible_claim(&*menu, action, button))
    else {
        return false;
    };
    let Some(server) = player.world().server.upgrade() else {
        return true;
    };
    let Some(grid) = input.as_any().downcast_ref::<CraftingInventory>() else {
        return true;
    };
    let storage = &server.player_data_storage;
    let shift = matches!((action, button), (SlotActionType::QuickMove, 0 | 1));
    let allowed = shift || matches!((action, button), (SlotActionType::Pickup, 0 | 1));
    let finished = if allowed && !player.has_unclaimed_paid_crafting() {
        storage.with_checked_transfer_cursor(
            player,
            |active, live| {
                if !Arc::ptr_eq(active, screen)
                    || live.sync_id() != sync
                    || live.get_behaviour().revision.load(Ordering::Relaxed) as i32 != revision
                    || !live.can_use(player)
                    || !native_menu(live).is_some_and(|(chosen, checked)| {
                        chosen == recipe && Arc::ptr_eq(&checked, &input)
                    })
                {
                    return false;
                }
                player.track_paid_crafting_screen(active);
                true
            },
            |save, cursor, _selection| {
                let mut live = grid.items.try_write().ok()?;
                let selected = route(&recipe, &live)?;
                let world = player.world();
                let (key, expected) = crate::saved_data::owned_archive_image(
                    &world,
                    selected.owner,
                    selected.archive,
                )?;
                paid_crafting::commit(
                    storage,
                    &world,
                    player,
                    save,
                    cursor,
                    &mut live,
                    paid_crafting::Take {
                        key,
                        expected,
                        shift,
                        plan: |current: &[ItemStack], archive: Option<&[u8]>| {
                            plan_claimed_step(
                                player,
                                &recipe,
                                (grid.width, grid.height),
                                &selected,
                                &before,
                                current,
                                archive,
                            )
                        },
                    },
                )
            },
        )
    } else {
        None
    };
    if let Some(delivery) = finished {
        for output in delivery.publish(player) {
            player.increment_stat(
                pumpkin_data::statistic::StatisticCategory::Crafted,
                output.item.id as i32,
                i32::from(output.item_count),
            );
            player.on_recipe_crafted(&output);
        }
    }
    // Always repair an unsuccessful claim's predicted inventory/cursor as well.
    if let Ok(mut live) = screen.lock() {
        live.sync_state();
    }
    true
}

fn plan_claimed_step(
    player: &Player,
    recipe: &str,
    dimensions: (u8, u8),
    selected: &Route,
    before: &[ItemStack],
    current: &[ItemStack],
    archive: Option<&[u8]>,
) -> Option<paid_crafting::Step> {
    let next = route(recipe, current)?;
    let result = selected.preview.result_id();
    if next.owner != selected.owner
        || next.archive != selected.archive
        || next.preview.result_id() != result
        || result.is_some() && !same_grid(current, before)
    {
        return None;
    }
    let step = plan_take(
        player,
        recipe,
        dimensions.0,
        dimensions.1,
        current,
        archive,
        next.take,
    )?;
    (result.is_none_or(|id| expected_result(&step.output, id))
        && player.can_take_recipe_result(current, &step.output))
    .then_some(step)
}

fn same_grid(a: &[ItemStack], b: &[ItemStack]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(left, right)| crate::player_transactions::same(left, right))
}

struct PaidResult {
    recipe: CraftResultSink,
    archive: Option<Vec<u8>>,
}

unsafe extern "C" fn collect_paid(ctx: *mut std::ffi::c_void, key: u64, value: Str) {
    // SAFETY: the capture record is owned by the synchronous native callback.
    let out = unsafe { &mut *ctx.cast::<PaidResult>() };
    if key == abi::PAID_CRAFTING_ARCHIVE_KEY {
        if out.archive.is_some()
            || value.len == 0
            || value.len > abi::MAX_SAVED_DATA_BYTES
            || value.ptr.is_null()
        {
            out.recipe.invalid = true;
            return;
        }
        // SAFETY: the module lends the bounded replacement archive until return.
        out.archive = Some(unsafe { value.bytes() }.to_vec());
    } else {
        let sink = out.recipe.sink();
        // SAFETY: this reuses the same bounded exact-result collector as native crafting.
        unsafe { (sink.put)(sink.ctx, key, value) };
    }
}

fn plan_take(
    player: &Player,
    recipe: &str,
    width: u8,
    height: u8,
    grid: &[ItemStack],
    archive: Option<&[u8]>,
    planner: abi::PaidCraftingPlanFn,
) -> Option<paid_crafting::Step> {
    let saved: Vec<_> = grid.iter().map(encode_grid_stack).collect::<Option<_>>()?;
    let views: Vec<_> = saved.iter().map(|bytes| Str::new(bytes)).collect();
    let request = abi::PaidCraftingRequest {
        recipe: recipe.into(),
        player: *player.gameprofile.id.as_bytes(),
        width,
        height,
        grid: views.as_ptr(),
        archive: Str::new(archive.unwrap_or_default()),
    };
    let mut out = PaidResult {
        recipe: CraftResultSink::new(grid.len()),
        archive: None,
    };
    let sink = abi::Sink {
        ctx: std::ptr::from_mut(&mut out).cast(),
        put: collect_paid,
    };
    // SAFETY: every source and the collector are borrowed only until this pure callback returns.
    if !unsafe { planner(&raw const request, sink) } || out.recipe.invalid {
        return None;
    }
    Some(paid_crafting::Step {
        output: out.recipe.output?,
        remainders: out.recipe.remainders,
        archive: out.archive?,
    })
}
