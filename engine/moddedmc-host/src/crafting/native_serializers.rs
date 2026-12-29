//! Native crafting serializer registration and matching.

use std::{
    cell::Cell,
    collections::HashMap,
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Str};
use pumpkin_data::item::Item;
use pumpkin_inventory::crafting::{
    crafting_screen_handler::{RecipeResult, match_crafting_recipe},
    recipes::RecipeInputInventory,
};

use super::{CraftResultSink, encode_grid_stack, paid};

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeRecipeMode {
    Regular,
    ExactRemainders,
    Fallback,
}

pub struct NativeRegistration {
    pub(super) serializer: String,
    anchor: String,
    callback: abi::CraftingMatchFn,
    mode: NativeRecipeMode,
}

static NATIVE_SERIALIZERS: LazyLock<RwLock<HashMap<String, NativeRegistration>>> =
    LazyLock::new(RwLock::default);

pub(super) unsafe extern "C" fn register_native_serializer(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
) -> i32 {
    // SAFETY: the registration and both strings are borrowed for the call.
    unsafe { stage_native_serializer(reg, serializer, anchor, callback, NativeRecipeMode::Regular) }
}

pub(super) unsafe extern "C" fn register_native_serializer_exact(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
) -> i32 {
    // SAFETY: the registration and both strings are borrowed for the call.
    unsafe {
        stage_native_serializer(
            reg,
            serializer,
            anchor,
            callback,
            NativeRecipeMode::ExactRemainders,
        )
    }
}

pub(super) unsafe extern "C" fn register_fallback_serializer(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
) -> i32 {
    // SAFETY: the registration and both strings are borrowed for the call.
    unsafe {
        stage_native_serializer(
            reg,
            serializer,
            anchor,
            callback,
            NativeRecipeMode::Fallback,
        )
    }
}

unsafe fn stage_native_serializer(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
    mode: NativeRecipeMode,
) -> i32 {
    if serializer.len > 256 || anchor.len > 256 {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: the caller lends the staging handle and strings for this call.
    let (staging, serializer, anchor) = unsafe {
        (
            crate::native::staging(reg),
            std::str::from_utf8(serializer.bytes()),
            std::str::from_utf8(anchor.bytes()),
        )
    };
    let (Ok(serializer), Ok(anchor)) = (serializer, anchor) else {
        return abi::code::INVALID_DEFINITION;
    };
    let Some((namespace, _)) = serializer.split_once(':') else {
        return abi::code::INVALID_DEFINITION;
    };
    let owns_anchor = anchor
        .split_once(':')
        .is_some_and(|(owner, _)| owner == namespace)
        && crate::content::staged_item(staging, anchor);
    if namespace == "minecraft"
        || !crate::valid_resource_id(serializer)
        || (!anchor.is_empty()
            && (!crate::valid_resource_id(anchor) || !crate::content::known_item(staging, anchor)))
        || (!owns_anchor
            && crate::module(staging.mod_idx).is_none_or(|module| module.id != namespace))
    {
        return abi::code::INVALID_DEFINITION;
    }
    if staging
        .native_crafting
        .iter()
        .any(|entry| entry.serializer == serializer)
        || native_serializer_registered(serializer)
    {
        return abi::code::DUPLICATE_ID;
    }
    staging.native_crafting.push(NativeRegistration {
        serializer: serializer.into(),
        anchor: anchor.into(),
        callback,
        mode,
    });
    abi::code::OK
}

fn native_serializer_registered(serializer: &str) -> bool {
    paid::recipe_registered(serializer) || regular_serializer_registered(serializer)
}

pub(super) fn regular_serializer_registered(serializer: &str) -> bool {
    NATIVE_SERIALIZERS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(serializer)
}

pub fn register_native_serializers(registrations: Vec<NativeRegistration>) {
    if registrations.is_empty() {
        return;
    }
    install_native_matcher();
    let mut serializers = NATIVE_SERIALIZERS
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    for entry in registrations {
        serializers.insert(entry.serializer.clone(), entry);
    }
}

pub(super) fn install_native_matcher() {
    let _ = pumpkin_inventory::crafting::crafting_screen_handler::set_native_crafting_matcher(
        native_serializer_registered,
        match_native,
    );
}

fn match_native(
    serializer: &str,
    recipe: &str,
    inventory: &dyn RecipeInputInventory,
) -> Option<RecipeResult> {
    let (width, height) = (inventory.get_width(), inventory.get_height());
    if !(1..=usize::from(abi::MAX_CRAFTING_SIDE)).contains(&width)
        || !(1..=usize::from(abi::MAX_CRAFTING_SIDE)).contains(&height)
        || width * height != inventory.size()
    {
        return None;
    }
    if paid::recipe_registered(serializer) {
        return (serializer == recipe)
            .then(|| paid::preview(recipe, inventory))
            .flatten();
    }
    let (anchor, callback, mode) = {
        let serializers = NATIVE_SERIALIZERS
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = serializers.get(serializer)?;
        let anchor = if entry.anchor.is_empty() {
            None
        } else {
            Some(Item::from_registry_key(&entry.anchor)?)
        };
        (anchor, entry.callback, entry.mode)
    };
    if mode == NativeRecipeMode::Fallback && CHECKING_REGULAR_RECIPES.get() {
        return None;
    }
    let grid: Vec<_> = (0..inventory.size())
        .map(|slot| inventory.get_stack(slot))
        .collect();
    if anchor.is_some_and(|item| {
        !grid
            .iter()
            .any(|stack| !stack.is_empty() && stack.item == item)
    }) {
        return None;
    }
    let saved: Vec<_> = grid.iter().map(encode_grid_stack).collect::<Option<_>>()?;
    let views: Vec<_> = saved.iter().map(|bytes| Str::new(bytes)).collect();
    let mut out = CraftResultSink::new(grid.len());
    // SAFETY: input and output views last through the synchronous callback.
    unsafe {
        callback(
            serializer.into(),
            recipe.into(),
            width as u8,
            height as u8,
            views.as_ptr(),
            out.sink(),
        )
    }
    .then_some(())?;
    let result = out.finish(mode == NativeRecipeMode::ExactRemainders)?;
    if mode == NativeRecipeMode::Fallback {
        let server = crate::native::SERVER.get()?;
        if CHECKING_REGULAR_RECIPES.with(|checking| {
            checking.set(true);
            let found = match_crafting_recipe(inventory, Some(server.recipe_manager.as_ref()));
            checking.set(false);
            found.is_some()
        }) {
            return None;
        }
    }
    Some(result)
}

thread_local! {
    static CHECKING_REGULAR_RECIPES: Cell<bool> = const { Cell::new(false) };
}
