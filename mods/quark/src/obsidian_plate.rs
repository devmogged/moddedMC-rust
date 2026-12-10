//! ObsidianPressurePlateBlock: the stone plate's timing and support, with player-only detection.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::SOUND_BLOCKS,
    block_ticks::{self, ScheduledBlock},
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, ENTITY_PLAYER, EntitiesExtension, Entity},
    interaction::RedstoneQuery,
};

use crate::CONTENT;

pub(crate) const ID: &str = "quark:obsidian_pressure_plate";
const RELEASE_TICKS: u32 = 20;
static STATES: OnceLock<Option<[u32; 2]>> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if crate::module_enabled("obsidian-plate.json") {
        content.require_extension(WorldExtension::SupportFaces)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::Pickable)?;
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Plate>(reg, ID)
}

fn states() -> Option<[u32; 2]> {
    *STATES.get_or_init(|| {
        let content = CONTENT.get()?;
        Some([
            content.state("quark:obsidian_pressure_plate[powered=false]")?,
            content.state("quark:obsidian_pressure_plate[powered=true]")?,
        ])
    })
}

pub(crate) fn powered(state: u32) -> Option<bool> {
    let [off, on] = states()?;
    if state == off {
        Some(false)
    } else if state == on {
        Some(true)
    } else {
        None
    }
}

fn support(pos: Pos) -> Pos {
    Pos {
        y: pos.y - 1,
        ..pos
    }
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    powered(state).is_none()
        || world.face_sturdy(support(pos), 1)
        || world.can_support_center(support(pos), 1) == Some(true)
}

pub(crate) fn output(query: &RedstoneQuery<'_>) -> Option<u8> {
    powered(query.state).map(|on| {
        if on && (!query.direct || query.direction == 1) {
            15
        } else {
            0
        }
    })
}

fn eligible(actor: Entity<'_>) -> bool {
    actor
        .view()
        .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
        && actor.is_pickable() == Some(true)
}

fn occupied(world: World<'_>, pos: Pos) -> bool {
    let Ok(entities) = entities::require() else {
        return false;
    };
    let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
    entities
        .entities_matching(
            world,
            [x + 1.0 / 16.0, y, z + 1.0 / 16.0],
            [x + 15.0 / 16.0, y + 0.25, z + 15.0 / 16.0],
            -1,
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .any(|id| entities.with_entity(world, id, eligible) == Some(true))
}

fn refresh(world: World<'_>, pos: Pos, state: u32) {
    let Some(was_on) = powered(state) else { return };
    let Some([off, on]) = states() else { return };
    let pressed = occupied(world, pos);
    if pressed != was_on && world.compare_state(pos, state, if pressed { on } else { off }) {
        world.update_neighbors(support(pos));
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        let (sound, event, pitch) = if pressed {
            (
                "minecraft:block.stone_pressure_plate.click_on",
                "minecraft:block_activate",
                0.6,
            )
        } else {
            (
                "minecraft:block.stone_pressure_plate.click_off",
                "minecraft:block_deactivate",
                0.5,
            )
        };
        if let Ok(effects) = effects::require() {
            effects.play_sound(world, center, sound, SOUND_BLOCKS, 0.3, pitch);
        }
        world.emit_game_event(event, center, None);
    }
    if pressed && let Ok(ticks) = block_ticks::require() {
        ticks.schedule(world, pos, RELEASE_TICKS);
    }
}

pub(crate) fn entity_inside(world: World<'_>, pos: Pos, state: u32, actor: Entity<'_>) {
    if powered(state) == Some(false) && eligible(actor) {
        refresh(world, pos, state);
    }
}

struct Plate;

impl ScheduledBlock for Plate {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(|world, pos, state| {
        let mut below = [moddedmc_api::abi::UNLOADED_STATE];
        if world.read(&[support(pos)], &mut below)
            && below[0] != moddedmc_api::abi::UNLOADED_STATE
            && !can_survive(world, pos, state)
        {
            world.destroy(pos, true);
            world.update_neighbors(support(pos));
        }
    });

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        if powered(state) == Some(true) {
            refresh(world, pos, state);
        }
    }
}
