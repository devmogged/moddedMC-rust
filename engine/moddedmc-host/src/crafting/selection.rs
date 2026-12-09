//! Recipe choices for live furnace and smithing menus.

use moddedmc_api::abi::{self, PlayerRef, Sink, Str};
use pumpkin_core::block::entities::{
    BlockEntity, blasting_furnace::BlastingFurnaceBlockEntity, furnace::FurnaceBlockEntity,
    furnace_like_block_entity::CookingBlockEntityBase, smoker::SmokerBlockEntity,
};
use pumpkin_data::{item_stack::ItemStack, recipes::CookingRecipeKind};
use pumpkin_inventory::{
    Inventory, crafting::recipe_provider::RecipeProvider,
    furnace_like::furnace_like_screen_handler::FurnaceLikeScreenHandler,
    smithing_table_screen_handler::SmithingTableScreenHandler,
};

use super::saved_stack;

pub(crate) static RECIPE_SELECTION: abi::RecipeSelectionV1 = abi::RecipeSelectionV1 {
    size: size_of::<abi::RecipeSelectionV1>(),
    selected_recipe,
};

unsafe extern "C" fn selected_recipe(raw: PlayerRef, out: Sink) -> bool {
    // SAFETY: the caller borrows a live player for the synchronous query.
    let Some(player) = (unsafe { crate::native::player(raw) }) else {
        return false;
    };
    if player.is_spectator() {
        return false;
    }
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let revision = server.recipe_manager.recipe_revision();
    let active = crate::lock(&player.current_screen_handler);
    let screen = crate::lock(&active);
    let menu = screen.as_any();
    let selected = if let Some(crafting) = menu.downcast_ref::<super::CraftingTableScreenHandler>()
    {
        crafting.selected_recipe_id()
    } else if let Some(crafting) = menu.downcast_ref::<super::PlayerScreenHandler>() {
        crafting.selected_recipe_id()
    } else if let Some(smithing) = menu.downcast_ref::<SmithingTableScreenHandler>() {
        smithing.selected_recipe_id()
    } else if let Some(crafter) = menu.downcast_ref::<super::CrafterScreenHandler>() {
        let Some(entity) = crafter
            .container
            .as_any()
            .downcast_ref::<super::CrafterBlockEntity>()
        else {
            return false;
        };
        if crafter.is_spectator
            || !world
                .get_block_entity(&entity.get_position())
                .is_some_and(|live| {
                    std::ptr::addr_eq(
                        std::ptr::from_ref(live.as_any()),
                        std::ptr::from_ref(entity),
                    )
                })
        {
            return false;
        }
        crafter.selected_recipe_id()
    } else if let Some(cooking) = menu.downcast_ref::<FurnaceLikeScreenHandler>() {
        let Some((furnace, _)) = cooking_machine(cooking.inventory.as_ref()) else {
            return false;
        };
        if !world
            .get_block_entity(&furnace.get_position())
            .is_some_and(|live| {
                std::ptr::addr_eq(
                    std::ptr::from_ref(live.as_any()),
                    std::ptr::from_ref(BlockEntity::as_any(furnace)),
                )
            })
        {
            return false;
        }
        furnace.selected_cooking_recipe_id(&server)
    } else {
        None
    };
    let Some(selected) = selected else {
        return false;
    };
    if revision != server.recipe_manager.recipe_revision() {
        return false;
    }
    // SAFETY: the sink consumes the borrowed ID before returning.
    unsafe { (out.put)(out.ctx, 0, Str::from(selected.as_str())) };
    true
}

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
