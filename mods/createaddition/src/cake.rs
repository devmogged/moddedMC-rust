//! Chocolate and honey cake, including the seven released bite states.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, Place, Placement, State, World,
        WorldExtension,
    },
    interaction::{self, BlockUseResult, PlayerFood, UseBlock},
};
use std::{collections::HashMap, sync::OnceLock};

const CAKES: [(&str, &str); 2] = [
    ("chocolate_cake", "Chocolate Cake"),
    ("honey_cake", "Honey Cake"),
];
static CONTENT: OnceLock<Content> = OnceLock::new();
static FOOD: OnceLock<PlayerFood> = OnceLock::new();
static EFFECTS: OnceLock<moddedmc_api::effects::Effects> = OnceLock::new();
static MOBS: OnceLock<moddedmc_api::mobs::Mobs> = OnceLock::new();
static TAGS: OnceLock<moddedmc_api::tags::Tags> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, (usize, u8)>> = OnceLock::new();

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    moddedmc_api::block_physics::require()?;
    content.require_comparator_output()?;
    content.require_extension(WorldExtension::Survival)?;
    content.require_can_survive()?;
    let _ = CONTENT.set(content);
    let _ = FOOD.set(interaction::require_player_food()?);
    let effects = moddedmc_api::effects::require()?;
    effects.require_game_events()?;
    let _ = EFFECTS.set(effects);
    let _ = MOBS.set(moddedmc_api::mobs::require()?);
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    Ok(())
}

fn selector(kind: usize, bites: u8) -> Option<String> {
    let properties = crate::release_models::bites_domain::property(bites)?;
    Some(format!("createaddition:{}[{properties}]", CAKES[kind].0))
}

fn states() -> &'static HashMap<u32, (usize, u8)> {
    STATES.get_or_init(|| {
        (0..CAKES.len())
            .flat_map(|kind| {
                crate::release_models::bites_domain::VALUES
                    .into_iter()
                    .filter_map(move |bites| {
                        let id = CONTENT.get()?.state(&selector(kind, bites)?)?;
                        Some((id, (kind, bites)))
                    })
            })
            .collect()
    })
}

pub fn handles_state(state: u32) -> bool {
    states().contains_key(&state)
}

pub fn place(args: Placement<'_>) -> Option<u32> {
    let (kind, _) = *states().get(&args.state)?;
    let content = CONTENT.get()?;
    let vanilla = content.state("minecraft:cake[bites=0]")?;
    (args.world.can_survive(args.position, vanilla) == Some(true))
        .then(|| content.state(&selector(kind, 0)?))
        .flatten()
}

// CACakeBlock inherits vanilla CakeBlock's support rule. The host invokes
// this predicate for the final placement candidate before consuming the item,
// and again during synchronous neighbor updates.
fn can_survive(world: World<'_>, position: Pos, state: u32) -> bool {
    if !handles_state(state) {
        return true;
    }
    CONTENT
        .get()
        .and_then(|api| api.state("minecraft:cake[bites=0]"))
        .and_then(|vanilla| world.can_survive(position, vanilla))
        != Some(false)
}

fn comparator(bites: u8) -> u8 {
    (7 - bites) * 2
}

pub fn register(reg: &mut Registry<'_>, placement: Place) -> Result<(), RegistrationError> {
    let api = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    api.on_can_survive(reg, can_survive)?;
    for (kind, &(name, title)) in CAKES.iter().enumerate() {
        let id = format!("createaddition:{name}");
        let item_model = format!("createaddition:item/{name}");
        let props: Vec<_> = crate::release_models::bites_domain::VALUES
            .into_iter()
            .map(crate::release_models::bites_domain::property)
            .collect::<Option<_>>()
            .ok_or(RegistrationError::InvalidDefinition)?;
        let physical: Vec<_> = props
            .iter()
            .map(|properties| format!("minecraft:cake[{properties}]"))
            .collect();
        let states: Vec<_> = props
            .iter()
            .zip(&physical)
            .map(|(&properties, physical)| {
                Some(State {
                    properties,
                    physical,
                    model: crate::release_models::model(&id, properties)?,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                })
            })
            .collect::<Option<_>>()
            .ok_or(RegistrationError::InvalidDefinition)?;
        api.add_block(
            reg,
            &Block {
                id: &id,
                display_name: title,
                entity: "",
                item_model: &item_model,
                states: &states,
            },
            Some(placement),
        )?;
        // The release starts with vanilla cake and overrides sound to wool and strength to 0.5.
        moddedmc_api::block_physics::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .set(reg, &id, 0.5, 0.5, false, "minecraft:white_wool")?;
        for bites in crate::release_models::bites_domain::VALUES {
            let selector = selector(kind, bites).ok_or(RegistrationError::InvalidDefinition)?;
            api.set_comparator_output(reg, &selector, comparator(bites))?;
        }
    }
    Ok(())
}

pub fn use_block(args: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let &(kind, bites) = states().get(&args.state)?;
    let api = CONTENT.get()?;
    let mut current = [content::UNLOADED_STATE];
    if !args.world.read(&[args.position], &mut current) || current[0] != args.state {
        return Some(BlockUseResult::Fail);
    }
    if args.with_item {
        // Inherited CakeBlock.useItemOn converts a full cake with a candle
        // into its vanilla candle-cake block, before the normal eating path.
        if bites == 0
            && let Some(bytes) = args.stack.read()
            && let Ok(stack) = fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(&bytes)
            && let Some(fastnbt::Value::String(item)) = stack.get("id")
            && TAGS.get()?.contains("item", "minecraft:candles", item)
            && let Some(state) = api.state(&format!("{item}_cake[lit=false]"))
            && let Some(player) = args.player
        {
            if args.world.write(&[BlockUpdate {
                position: args.position,
                state,
                flags: content::UPDATE_ALL,
            }]) != 1
            {
                return Some(BlockUseResult::Fail);
            }
            if !args.creative {
                args.stack.shrink(1);
            }
            let p = args.position;
            let pos = [
                f64::from(p.x) + 0.5,
                f64::from(p.y) + 0.5,
                f64::from(p.z) + 0.5,
            ];
            if let Some(effects) = EFFECTS.get() {
                effects.play_sound(
                    args.world,
                    pos,
                    "minecraft:block.cake.add_candle",
                    moddedmc_api::effects::SOUND_BLOCKS,
                    1.0,
                    1.0,
                );
                effects.emit_game_event(
                    args.world,
                    "minecraft:block_change",
                    pos,
                    Some(player.id()),
                );
            }
            if let Some(mobs) = MOBS.get() {
                mobs.award_stat(player, "minecraft:used", item, 1);
            }
            return Some(BlockUseResult::Success);
        }
        return Some(BlockUseResult::TryEmptyHand);
    }
    let player = args.player?;
    let next = if bites == 6 {
        api.state("minecraft:air")?
    } else {
        api.state(&selector(kind, bites + 1)?)?
    };
    // CACakeBlock.eat has no game event or sound; it awards the cake-slice
    // statistic and adds 3 food and 0.3 saturation modifier before advancing.
    if !FOOD
        .get()?
        .eat(player, 3, 0.3, false, Some("minecraft:eat_cake_slice"))
    {
        return Some(BlockUseResult::Pass);
    }
    let changed = args.world.write(&[BlockUpdate {
        position: args.position,
        state: next,
        flags: content::UPDATE_ALL,
    }]) == 1;
    if !changed {
        moddedmc_api::error("createaddition cake bite state change failed");
    }
    Some(if changed {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Some(api) = CONTENT.get() else {
        return;
    };
    static CAKE_STATES: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    let Some((vanilla, air)) = *CAKE_STATES.get_or_init(|| {
        api.state("minecraft:cake[bites=0]")
            .zip(api.state("minecraft:air"))
    }) else {
        return;
    };
    for event in events {
        // Neighbor changes are handled synchronously by can_survive. Keep
        // the load-time check for worlds saved before the support rule existed.
        if event.reason != content::LOADED || !handles_state(event.state) {
            continue;
        }
        let mut state = [content::UNLOADED_STATE];
        if world.read(&[event.position], &mut state)
            && handles_state(state[0])
            && world.can_survive(event.position, vanilla) == Some(false)
        {
            world.write(&[BlockUpdate {
                position: event.position,
                state: air,
                flags: content::UPDATE_ALL,
            }]);
        }
    }
}
