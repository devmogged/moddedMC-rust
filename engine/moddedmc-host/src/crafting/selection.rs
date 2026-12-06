//! Recipe choices for live furnace and smithing menus.

use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_core::block::entities::{
    BlockEntity, blasting_furnace::BlastingFurnaceBlockEntity, furnace::FurnaceBlockEntity,
    furnace_like_block_entity::CookingBlockEntityBase, smoker::SmokerBlockEntity,
};
use pumpkin_data::{item_stack::ItemStack, recipes::CookingRecipeKind};
use pumpkin_inventory::{
    Inventory, furnace_like::furnace_like_screen_handler::FurnaceLikeScreenHandler,
    smithing_table_screen_handler::SmithingTableScreenHandler,
};

use super::saved_stack;

fn cooking_machine(
    inventory: &dyn Inventory,
) -> Option<(&dyn CookingBlockEntityBase, CookingRecipeKind)> {
    let inventory = inventory.as_any();
    if let Some(furnace) = inventory.downcast_ref::<FurnaceBlockEntity>() {
        return Some((furnace, CookingRecipeKind::Smelting));
    }
    if let Some(furnace) = inventory.downcast_ref::<BlastingFurnaceBlockEntity>() {
        return Some((furnace, CookingRecipeKind::Blasting));
    }
    inventory
        .downcast_ref::<SmokerBlockEntity>()
        .map(|furnace| {
            (
                furnace as &dyn CookingBlockEntityBase,
                CookingRecipeKind::Smoking,
            )
        })
}

const fn cooking_serializer(kind: &CookingRecipeKind) -> &'static str {
    match kind {
        CookingRecipeKind::Smelting => "minecraft:smelting",
        CookingRecipeKind::Blasting => "minecraft:blasting",
        CookingRecipeKind::Smoking => "minecraft:smoking",
        CookingRecipeKind::CampfireCooking => "minecraft:campfire_cooking",
    }
}

fn emit_machine_results(
    recipes: impl IntoIterator<Item = (ItemStack, String, &'static str)>,
    limit: u16,
    out: &Sink,
) -> u16 {
    let mut count = 0;
    for (stack, id, serializer) in recipes {
        if count == limit {
            return count | 0xc000;
        }
        let Some(result) = saved_stack(&stack).filter(|data| data.len() <= abi::MAX_STACK_BYTES)
        else {
            return 0;
        };
        let key = u64::from(count) * 3;
        // SAFETY: the bytes are borrowed for this synchronous sink call.
        unsafe { (out.put)(out.ctx, key, Str::new(&result)) };
        // SAFETY: the ID remains live until the sink returns.
        unsafe { (out.put)(out.ctx, key + 1, Str::from(id.as_str())) };
        // SAFETY: the serializer is a static string.
        unsafe { (out.put)(out.ctx, key + 2, Str::from(serializer)) };
        count += 1;
    }
    count | 0x4000
}

pub(super) fn other_machine_choices(
    player: &pumpkin_core::entity::player::Player,
    limit: u16,
    out: &Sink,
) -> Option<u16> {
    let handle = crate::lock(&player.current_screen_handler).clone();
    let screen = crate::lock(&handle);
    let capacity = usize::from(limit) + 1;
    if let Some(smith) = screen.as_any().downcast_ref::<SmithingTableScreenHandler>() {
        return Some(emit_machine_results(
            smith
                .recipe_choices(capacity)
                .into_iter()
                .map(|choice| (choice.result, choice.id, choice.serializer)),
            limit,
            out,
        ));
    }
    let menu = screen.as_any().downcast_ref::<FurnaceLikeScreenHandler>()?;
    let (furnace, kind) = cooking_machine(menu.inventory.as_ref())?;
    let server = player.world().server.upgrade()?;
    let input = furnace.get_input_item();
    let recipes = server
        .recipe_manager
        .cooking_choices(input.item, &kind, capacity);
    Some(emit_machine_results(
        recipes.into_iter().map(|recipe| {
            (
                ItemStack::new(recipe.count, recipe.result),
                recipe.id.into_owned(),
                cooking_serializer(&kind),
            )
        }),
        limit,
        out,
    ))
}

pub(super) fn select_other_machine(
    player: &pumpkin_core::entity::player::Player,
    ordinal: usize,
) -> Option<bool> {
    if player.is_spectator() {
        return Some(false);
    }
    let handle = crate::lock(&player.current_screen_handler).clone();
    let mut screen = crate::lock(&handle);
    if let Some(smith) = screen.as_any().downcast_ref::<SmithingTableScreenHandler>() {
        let changed = smith.select_recipe(ordinal);
        if changed {
            screen.send_content_updates();
        }
        return Some(changed);
    }
    let menu = screen.as_any().downcast_ref::<FurnaceLikeScreenHandler>()?;
    let (furnace, _) = cooking_machine(menu.inventory.as_ref())?;
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return Some(false);
    };
    let Some(live) = world.get_block_entity(&furnace.get_position()) else {
        return Some(false);
    };
    if !std::ptr::addr_eq(
        std::ptr::from_ref(live.as_any()),
        std::ptr::from_ref(BlockEntity::as_any(furnace)),
    ) {
        return Some(false);
    }
    Some(furnace.select_cooking_recipe(&server, ordinal))
}
