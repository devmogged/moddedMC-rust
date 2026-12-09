use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::SOUND_BLOCKS,
    block_ticks::{self, ScheduledBlock},
    content::{Content, World, WorldExtension},
    effects,
    interaction::{self, BlockUseResult, InteractionExtension, RedstoneQuery, UseBlock},
};

use crate::CONTENT;

const IRON: &str = "quark:iron_button";
const GOLD: &str = "quark:gold_button";

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CompareState)?;
    content.require_extension(WorldExtension::FaceSturdy)?;
    content.require_extension(WorldExtension::Signal)?;
    block_ticks::require()?.require_neighbor()?;
    interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
    effects::require()?.require_game_events()
}

pub fn register(registry: &mut Registry<'_>, id: &str) -> Result<(), RegistrationError> {
    if press_ticks(id).is_some() {
        block_ticks::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register::<ButtonTick>(registry, id)?;
    }
    Ok(())
}

fn press_ticks(id: &str) -> Option<u32> {
    match id {
        IRON => Some(100),
        GOLD => Some(4),
        _ => None,
    }
}

struct Button {
    selector: String,
    facing: u8,
    powered: bool,
    ticks: u32,
}

impl Button {
    fn from_state(state: u32) -> Option<Self> {
        let description = CONTENT.get()?.describe_state(state)?;
        let (id, properties) = description.split_once('[')?;
        let ticks = press_ticks(id)?;
        let (face, properties) = properties.strip_prefix("face=")?.split_once(",facing=")?;
        let (facing, powered) = properties.split_once(",powered=")?;
        let facing = match (face, facing) {
            ("ceiling", _) => 0,
            ("floor", _) => 1,
            ("wall", "north") => 2,
            ("wall", "south") => 3,
            ("wall", "west") => 4,
            ("wall", "east") => 5,
            _ => return None,
        };
        let selector = description.rsplit_once("powered=")?.0.to_owned();
        Some(Self {
            selector,
            facing,
            powered: powered == "true]",
            ticks,
        })
    }

    const fn support(&self, mut pos: Pos) -> Pos {
        match self.facing {
            0 => pos.y += 1,
            1 => pos.y -= 1,
            2 => pos.z += 1,
            3 => pos.z -= 1,
            4 => pos.x += 1,
            5 => pos.x -= 1,
            _ => {}
        }
        pos
    }

    fn set_powered(&self, world: World<'_>, pos: Pos, state: u32, powered: bool) -> bool {
        let Some(next) = CONTENT
            .get()
            .and_then(|content| content.state(&format!("{}powered={powered}]", self.selector)))
        else {
            return false;
        };
        if !world.compare_state(pos, state, next) {
            return false;
        }
        world.update_neighbors(self.support(pos));
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        let (sound, event, pitch) = if powered {
            (
                "minecraft:block.stone_button.click_on",
                "minecraft:block_activate",
                0.6,
            )
        } else {
            (
                "minecraft:block.stone_button.click_off",
                "minecraft:block_deactivate",
                0.5,
            )
        };
        if let Ok(effects) = effects::require() {
            effects.play_sound(world, center, sound, SOUND_BLOCKS, 0.3, pitch);
        }
        world.emit_game_event(event, center, None);
        true
    }
}

pub fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    Button::from_state(state)
        .is_none_or(|button| world.face_sturdy(button.support(pos), button.facing))
}

pub fn is_button(state: u32) -> bool {
    Button::from_state(state).is_some()
}

pub fn output(query: &RedstoneQuery<'_>) -> Option<u8> {
    let button = Button::from_state(query.state)?;
    Some(
        if button.powered && (!query.direct || query.direction == button.facing) {
            15
        } else {
            0
        },
    )
}

pub fn use_block(event: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let button = Button::from_state(event.state)?;
    if event.with_item {
        return Some(BlockUseResult::TryEmptyHand);
    }
    if button.powered {
        return Some(BlockUseResult::Consume);
    }
    if block_ticks::require()
        .is_ok_and(|ticks| ticks.schedule(event.world, event.position, button.ticks))
        && button.set_powered(event.world, event.position, event.state, true)
    {
        return Some(BlockUseResult::Success);
    }
    Some(BlockUseResult::Pass)
}

struct ButtonTick;

impl ScheduledBlock for ButtonTick {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(|world, pos, state| {
        let Some(button) = Button::from_state(state) else {
            return;
        };
        let support = button.support(pos);
        let mut current = [moddedmc_api::abi::UNLOADED_STATE];
        if world.read(&[support], &mut current)
            && current[0] != moddedmc_api::abi::UNLOADED_STATE
            && !world.face_sturdy(support, button.facing)
        {
            world.destroy(pos, true);
        }
    });

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        if let Some(button) = Button::from_state(state)
            && button.powered
        {
            button.set_powered(world, pos, state, false);
        }
    }
}
