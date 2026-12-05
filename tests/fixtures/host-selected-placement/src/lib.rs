use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    crafting::{self, RecipeMatch},
    entities::{self, EntitiesExtension, Entity},
};
use std::sync::Mutex;

struct Fixture;
static SELECTED: Mutex<Option<RecipeMatch>> = Mutex::new(None);

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        let crafting = crafting::require()?;
        crafting.require_selected_placement()?;
        crafting.require_discover_recipe()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("placement_probe", "Check selected recipe placement", 0)?;
        reg.add_command("placement_stale", "Check removed recipe placement", 1)?;
        reg.add_command("discovery_probe", "Check live recipe discovery", 2)?;
        reg.add_command("discovery_stale", "Check removed recipe discovery", 3)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .as_ref()
            .and_then(|player| {
                player.with_entity_context(|world, entity| {
                    if tag >= 2 {
                        discovery(tag, world, entity)
                    } else {
                        check(tag, world, entity)
                    }
                })
            })
            .flatten()
            .unwrap_or(false);
        moddedmc_api::info(&format!("selected placement tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn discovery(tag: u64, world: World<'_>, entity: Entity<'_>) -> Option<bool> {
    let crafting = crafting::require().ok()?;
    crafting.require_discover_recipe().ok()?;
    let inputs = (0..6)
        .map(|i| entity.player_inventory_stack(i))
        .collect::<Option<Vec<_>>>()?;
    let query = |output, inputs: &[Vec<u8>], filter, suffix| {
        crafting.discover_recipe(world, output, inputs, filter, suffix)
    };
    if tag == 3 {
        return Some(query("minecraft:amethyst_shard", &inputs[2..4], "", "").is_none());
    }
    let shaped = query("minecraft:amethyst_shard", &inputs[2..4], "", "")?;
    let shapeless = query("minecraft:gold_ingot", &inputs[..2], "", "")?;
    // Vanilla sticks use the planks tag and repeat the same representative.
    let vanilla = query("minecraft:stick", &inputs[5..6], "", "")?;
    let output: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(&shaped.recipe.result).ok()?;
    let count = matches!(
        output.get("count"),
        Some(fastnbt::Value::Int(3) | fastnbt::Value::Byte(3))
    );
    Some(
        shaped.recipe.id.as_deref() == Some("placement_test:03_discovery")
            && shaped.recipe.serializer == "minecraft:crafting_shaped"
            && (shaped.width, shaped.height, shaped.shaped) == (2, 2, true)
            && shaped.cells == [inputs[2].clone(), vec![], vec![], inputs[3].clone()]
            && count
            && shapeless.recipe.id.as_deref() == Some("placement_test:01_first")
            && (shapeless.width, shapeless.height, shapeless.shaped) == (2, 1, false)
            && shapeless.cells == inputs[..2]
            && vanilla.recipe.serializer == "minecraft:crafting_shaped"
            && (vanilla.width, vanilla.height, vanilla.shaped) == (1, 2, true)
            && vanilla.cells == [inputs[5].clone(), inputs[5].clone()]
            && query("minecraft:stick", &inputs[5..6], "", "stick").is_none()
            && query("minecraft:amethyst_shard", &inputs[2..4], "", "_discovery").is_none()
            && query("minecraft:amethyst_shard", &inputs[2..5], "", "").is_none()
            && query(
                "minecraft:amethyst_shard",
                &[inputs[2].clone(), inputs[3].clone(), inputs[2].clone()],
                "",
                "",
            )
            .is_some_and(|recipe| recipe.cells == shaped.cells)
            && query(
                "minecraft:gold_ingot",
                &inputs[..2],
                "placement_test:excluded",
                "",
            )
            .is_none()
            && query("minecraft:amethyst_shard", &inputs, "", "").is_none()
            && query("minecraft:amethyst_shard", &inputs[2..3], "", "").is_none()
            && inputs.iter().enumerate().all(|(i, expected)| {
                entity.player_inventory_stack(i as u32).as_ref() == Some(expected)
            }),
    )
}

fn check(tag: u64, world: World<'_>, entity: Entity<'_>) -> Option<bool> {
    let crafting = crafting::require().ok()?;
    let mut grid = vec![Vec::new(); 9];
    grid[4] = entity.player_inventory_stack(0)?;
    grid[8] = entity.player_inventory_stack(1)?;
    let mut selected = SELECTED.lock().ok()?;
    if tag == 1 {
        return Some(
            crafting
                .match_selected_placement(world, 3, 3, &grid, selected.as_ref()?)
                .is_none(),
        );
    }
    let first = crafting.match_placement(world, 3, 3, &grid)?;
    let choices = crafting.enumerate_recipes(world, 3, 3, &grid, 64)?;
    let expected_alternatives = |id: &str| match id {
        "placement_test:01_first" => Some(["minecraft:diamond", "minecraft:emerald"]),
        "placement_test:02_selected" => Some(["minecraft:diamond", "minecraft:coal"]),
        _ => None,
    };
    // Filesystem recipe enumeration order is not specified. Require the actual
    // non-first choice, whichever of the two fixture definitions it is.
    if choices.truncated || choices.matches.len() != 2 || choices.matches[0].id != first.recipe.id {
        return Some(false);
    }
    let choice = choices.matches.into_iter().nth(1)?;
    let first_alternatives = expected_alternatives(first.recipe.id.as_deref()?)?;
    let chosen_alternatives = expected_alternatives(choice.id.as_deref()?)?;
    let placement = crafting.match_selected_placement(world, 3, 3, &grid, &choice)?;
    let remainder: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(placement.cells[8].remainder.as_deref()?).ok()?;
    let passed = first.recipe.id != choice.id
        && first.cells[4].alternatives == first_alternatives
        && placement.recipe.id == choice.id
        && placement.recipe.result == choice.result
        && placement.cells[4].alternatives == chosen_alternatives
        && placement.cells[8].alternatives == ["minecraft:milk_bucket"]
        && remainder.get("id") == Some(&fastnbt::Value::String("minecraft:bucket".into()))
        && placement.cells.iter().enumerate().all(|(i, cell)| {
            [4, 8].contains(&i) || (cell.alternatives.is_empty() && cell.remainder.is_none())
        })
        && entity.player_inventory_stack(0)? == grid[4]
        && entity.player_inventory_stack(1)? == grid[8];
    *selected = Some(choice);
    Some(passed)
}

moddedmc_api::export_mod!(Fixture, id = "placement_probe");
