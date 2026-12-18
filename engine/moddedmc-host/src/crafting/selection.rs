//! Recipe choices for live furnace and smithing menus.

use moddedmc_api::abi::{self, PlayerRef, Sink, Str};
use pumpkin_core::block::entities::{BlockEntity, furnace_like_block_entity::cooking_machine};
use pumpkin_data::{item_stack::ItemStack, recipes::CookingRecipeKind};
use pumpkin_inventory::{
    crafting::recipe_provider::RecipeProvider,
    furnace_like::furnace_like_screen_handler::FurnaceLikeScreenHandler,
    smithing_table_screen_handler::SmithingTableScreenHandler,
};

use super::{MachineChoice, saved_stack};

pub static RECIPE_SELECTION: abi::RecipeSelectionV1 = abi::RecipeSelectionV1 {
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

const fn cooking_serializer(kind: &CookingRecipeKind) -> &'static str {
    match kind {
        CookingRecipeKind::Smelting => "minecraft:smelting",
        CookingRecipeKind::Blasting => "minecraft:blasting",
        CookingRecipeKind::Smoking => "minecraft:smoking",
        CookingRecipeKind::CampfireCooking => "minecraft:campfire_cooking",
    }
}

type MachineFields = Vec<(u64, Vec<u8>)>;

fn stage_machine_results(
    recipes: impl IntoIterator<Item = (ItemStack, String, &'static str)>,
    limit: u16,
) -> Option<(u16, MachineFields)> {
    let mut count = 0;
    let mut fields = Vec::new();
    for (stack, id, serializer) in recipes {
        if count == limit {
            return Some((count | 0xc000, fields));
        }
        let result = saved_stack(&stack).filter(|data| data.len() <= abi::MAX_STACK_BYTES)?;
        let key = u64::from(count) * 3;
        fields.push((key, result));
        fields.push((key + 1, id.into_bytes()));
        fields.push((key + 2, serializer.as_bytes().to_vec()));
        count += 1;
    }
    Some((count | 0x4000, fields))
}

fn publish_machine_results(
    before: super::PlacementVersions,
    after: super::PlacementVersions,
    result: Option<(u16, MachineFields)>,
    out: &Sink,
) -> u16 {
    let Some((flags, fields)) = result else {
        return 0;
    };
    if super::emit_placement_if_current(before, after, fields, out) {
        flags
    } else {
        0
    }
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
        let provider = smith.recipe_provider.as_deref();
        let before = super::placement_versions(provider, None);
        let result = stage_machine_results(
            smith
                .recipe_choices(capacity)
                .into_iter()
                .map(|choice| (choice.result, choice.id, choice.serializer)),
            limit,
        );
        // Native smithing reads dynamic recipes before blocked vanilla
        // filters. Rejoin the recipe publication lock before accepting that pair.
        let after = super::versions_after_recipe_visit(provider, None);
        drop(screen);
        if !std::sync::Arc::ptr_eq(&handle, &crate::lock(&player.current_screen_handler)) {
            return Some(0);
        }
        return Some(publish_machine_results(before, after, result, out));
    }
    let menu = screen.as_any().downcast_ref::<FurnaceLikeScreenHandler>()?;
    let (furnace, kind) = cooking_machine(menu.inventory.as_ref())?;
    let world = player.world();
    let server = world.server.upgrade()?;
    let provider = server.recipe_manager.as_ref();
    let before = super::placement_versions(Some(provider), None);
    let input = furnace.get_input_item();
    let recipes = provider.cooking_choices(input.item, &kind, capacity);
    let result = stage_machine_results(
        recipes.into_iter().map(|recipe| {
            (
                ItemStack::new(recipe.count, recipe.result),
                recipe.id.into_owned(),
                cooking_serializer(&kind),
            )
        }),
        limit,
    );
    let after = super::placement_versions(Some(provider), None);
    drop(screen);
    if !std::sync::Arc::ptr_eq(&handle, &crate::lock(&player.current_screen_handler)) {
        return Some(0);
    }
    Some(publish_machine_results(before, after, result, out))
}

pub(super) fn select_other_machine(
    player: &pumpkin_core::entity::player::Player,
    choice: MachineChoice<'_>,
) -> Option<bool> {
    if player.is_spectator() {
        return Some(false);
    }
    let handle = crate::lock(&player.current_screen_handler);
    let mut screen = crate::lock(&handle);
    if !choice.accepts(screen.sync_id()) {
        return Some(false);
    }
    if let Some(smith) = screen.as_any().downcast_ref::<SmithingTableScreenHandler>() {
        let changed = match choice {
            MachineChoice::Index(index) => smith.select_recipe(index),
            MachineChoice::Transfer { recipe, .. } => smith.select_recipe_by_id(recipe),
        };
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
    Some(match choice {
        MachineChoice::Index(index) => furnace.select_cooking_recipe(&server, index),
        MachineChoice::Transfer { recipe, .. } => {
            furnace.select_cooking_recipe_by_id(&server, recipe)
        }
    })
}

#[cfg(test)]
#[test]
fn machine_choices_publish_complete_native_answers_only_at_one_revision() {
    use pumpkin_core::server::recipe::RecipeManager;
    use pumpkin_data::item::Item;
    use std::collections::HashSet;

    unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, value: Str) {
        // SAFETY: the test owns the vec and the host lends the field until this call returns.
        let fields = unsafe { &mut *ctx.cast::<MachineFields>() };
        // SAFETY: the synchronous sink borrows the field until return.
        fields.push((key, unsafe { value.bytes() }.to_vec()));
    }

    let provider = RecipeManager::new();
    let make = || {
        stage_machine_results(
            [
                (
                    ItemStack::new(1, &Item::IRON_INGOT),
                    "test:iron".into(),
                    "minecraft:smelting",
                ),
                (
                    ItemStack::new(1, &Item::GOLD_INGOT),
                    "test:gold".into(),
                    "minecraft:blasting",
                ),
            ],
            1,
        )
    };
    let before = super::placement_versions(Some(&provider), None);
    let stale = make();
    provider.set_datapack_recipes(Vec::new(), HashSet::new());
    let after = super::placement_versions(Some(&provider), None);
    let mut captured = MachineFields::new();
    let sink = Sink {
        ctx: std::ptr::from_mut(&mut captured).cast(),
        put: collect,
    };
    assert_eq!(publish_machine_results(before, after, stale, &sink), 0);
    assert!(captured.is_empty());
    assert_eq!(publish_machine_results(after, after, make(), &sink), 0xc001);
    assert_eq!(captured.len(), 3);
    assert_eq!(captured[0].0, 0);
    assert_eq!(captured[1], (1, b"test:iron".to_vec()));
    assert_eq!(captured[2], (2, b"minecraft:smelting".to_vec()));
    assert_eq!(
        crate::stacks::read_exact_stack(Str::new(&captured[0].1)).map(|stack| stack.item.id),
        Some(Item::IRON_INGOT.id),
    );
}
