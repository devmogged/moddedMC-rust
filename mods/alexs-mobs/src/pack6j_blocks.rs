//! Bison fur blocks and the seasonal sea-bear protection circles.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, ContentEvent, State, World, WorldExtension},
    effects,
    interaction::{self, InteractionExtension, UseOnBlock, UseResult},
};

const FUR: &str = "alexsmobs:bison_fur_block";
const CARPET: &str = "alexsmobs:bison_carpet";
const SAND: &str = "alexsmobs:sand_circle";
const RED: &str = "alexsmobs:red_sand_circle";

fn circle(block: &str) -> Option<&'static str> {
    match block {
        "minecraft:sand" => Some(SAND),
        "minecraft:red_sand" => Some(RED),
        _ => None,
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    c.require_block_material()?;
    for extension in [
        WorldExtension::CompareState,
        WorldExtension::DescribeState,
        WorldExtension::Destroy,
        WorldExtension::FallingBlock,
    ] {
        c.require_extension(extension)?;
    }
    interaction::require()?.require_extension(InteractionExtension::VanillaItemUse)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let c = content::require().map_err(missing)?;
    for (id, name, physical, model, hardness, color) in [
        (
            FUR,
            "Bison Fur Block",
            "minecraft:brown_wool",
            "minecraft:block/brown_wool",
            0.6,
            "color_brown",
        ),
        (
            CARPET,
            "Bison Carpet",
            "minecraft:brown_carpet",
            "minecraft:block/brown_carpet",
            0.6,
            "color_brown",
        ),
        (
            SAND,
            "Sand Circle",
            "minecraft:sand",
            "minecraft:block/sand",
            0.5,
            "sand",
        ),
        (
            RED,
            "Red Sand Circle",
            "minecraft:red_sand",
            "minecraft:block/red_sand",
            0.5,
            "color_orange",
        ),
    ] {
        // shortcut: original circle and fur textures require the release assets;
        // vanilla state templates supply the underlying physical shape.
        c.add_block(
            reg,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: model,
                states: &[State {
                    properties: "",
                    physical,
                    model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        c.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template: physical,
                hardness: Some(hardness),
                map_color: Some(color),
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .on_vanilla_use_on_block(reg, use_stick)
}

fn use_stick(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.item != "minecraft:stick" || !super::config::seasons().april_fools {
        return UseResult::Pass;
    }
    let (Some(player), Ok(c)) = (ctx.player, content::require()) else {
        return UseResult::Pass;
    };
    if !player.player_item_ready(ctx.item, 0) {
        return UseResult::Pass;
    }
    let mut state = [0];
    if !ctx.world.read(&[ctx.position], &mut state) {
        return UseResult::Pass;
    }
    let Some(next) = c
        .describe_state(state[0])
        .as_deref()
        .and_then(circle)
        .and_then(|id| c.state(id))
    else {
        return UseResult::Pass;
    };
    if !super::replace_block(ctx.world, ctx.position, state[0], next) {
        return UseResult::Pass;
    }
    ctx.cooldown(30);
    if let (Ok(fx), Some(view)) = (effects::require(), player.view()) {
        fx.play_sound(
            ctx.world,
            view.position,
            "minecraft:block.sand.break",
            effects::SOUND_PLAYERS,
            1.,
            1.,
        );
        fx.emit_game_event(
            ctx.world,
            "minecraft:block_place",
            view.position,
            Some(player.id()),
        );
    }
    UseResult::Success
}

fn air(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

fn fall_through(id: &str) -> bool {
    air(id)
        || matches!(
            id.split('[').next(),
            Some("minecraft:water" | "minecraft:lava" | "minecraft:fire" | "minecraft:soul_fire")
        )
}

static WATCHED_STATES: std::sync::OnceLock<[Option<u32>; 3]> = std::sync::OnceLock::new();

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(c) = content::require() else { return };
    let [carpet, sand, red] =
        *WATCHED_STATES.get_or_init(|| [c.state(CARPET), c.state(SAND), c.state(RED)]);
    for event in events {
        if event.reason == content::UNLOADED {
            continue;
        }
        let id = if Some(event.state) == carpet {
            CARPET
        } else if Some(event.state) == sand {
            SAND
        } else if Some(event.state) == red {
            RED
        } else {
            continue;
        };
        let below = Pos {
            y: event.position.y - 1,
            ..event.position
        };
        let mut states = [0; 2];
        if !world.read(&[event.position, below], &mut states) || states[0] != event.state {
            continue;
        }
        let Some(support) = c.describe_state(states[1]) else {
            continue;
        };
        if id == CARPET && air(&support) {
            world.destroy(event.position, true);
        } else if id != CARPET && fall_through(&support) {
            world.fall_block(event.position, event.state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circles_only_replace_matching_sand_and_fall_through_fluids() {
        assert_eq!(circle("minecraft:sand"), Some(SAND));
        assert_eq!(circle("minecraft:red_sand"), Some(RED));
        assert_eq!(circle(SAND), None);
        assert!(fall_through("minecraft:water[level=3]"));
        assert!(fall_through("minecraft:cave_air"));
        assert!(!fall_through("minecraft:stone"));
    }

    #[test]
    fn fur_recipes_and_circle_drops_match_release() {
        let parse = |s| serde_json::from_str::<serde_json::Value>(s).unwrap();
        let block = parse(include_str!(
            "../resources/data/alexsmobs/recipe/bison_fur_block.json"
        ));
        let fur = parse(include_str!(
            "../resources/data/alexsmobs/recipe/bison_fur_from_block.json"
        ));
        let carpet = parse(include_str!(
            "../resources/data/alexsmobs/recipe/bison_carpet.json"
        ));
        assert_eq!(block["pattern"], serde_json::json!(["FFF", "FFF", "FFF"]));
        assert_eq!(block["result"]["id"], FUR);
        assert_eq!(fur["result"]["count"], 9);
        assert_eq!(carpet["result"]["id"], CARPET);
        assert_eq!(carpet["result"]["count"], 3);
        for (data, drop) in [
            (
                include_str!("../resources/data/alexsmobs/loot_table/blocks/sand_circle.json"),
                "minecraft:sand",
            ),
            (
                include_str!("../resources/data/alexsmobs/loot_table/blocks/red_sand_circle.json"),
                "minecraft:red_sand",
            ),
        ] {
            assert_eq!(parse(data)["pools"][0]["entries"][0]["name"], drop);
        }
    }
}
