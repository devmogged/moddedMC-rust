use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_ticks::{self, BlockTicks, ScheduledBlock},
    content::{BlockUpdate, UPDATE_CLIENTS, World},
    effects::SOUND_BLOCKS,
    entities::{EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_YAW},
};

use crate::{CONTENT, EFFECTS, ENTITIES, MOBS, companions::SKELORAPTOR};

const EGG: &str = "legendary_monsters:skeletosaurus_egg";
const HATCH: [&str; 3] = [
    "legendary_monsters:skeletosaurus_egg[hatch=0]",
    "legendary_monsters:skeletosaurus_egg[hatch=1]",
    "legendary_monsters:skeletosaurus_egg[hatch=2]",
];
const REGULAR_HATCH_TIME_TICKS: u32 = 24_000;
const BOOSTED_HATCH_TIME_TICKS: u32 = 12_000;
const HATCH_OFFSET_BOUND: i32 = 30;
const BABY_START_AGE: i32 = -24_000;

static TICKS: OnceLock<BlockTicks> = OnceLock::new();

struct Egg;

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = TICKS.set(block_ticks::require()?);
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    TICKS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register::<Egg>(registry, EGG)
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5)
}

fn schedule(world: World<'_>, pos: Pos) {
    let (Some(content), Some(ticks)) = (CONTENT.get(), TICKS.get()) else {
        return;
    };
    let mut substrate = [0];
    let boosted = world.read(
        &[Pos {
            y: pos.y - 1,
            ..pos
        }],
        &mut substrate,
    ) && content.state("minecraft:soul_sand") == Some(substrate[0]);
    let duration = if boosted {
        BOOSTED_HATCH_TIME_TICKS
    } else {
        REGULAR_HATCH_TIME_TICKS
    };
    let offset = world.random_int(HATCH_OFFSET_BOUND).unwrap_or_default() as u32;
    world.emit_game_event("minecraft:block_place", center(pos), None);
    ticks.schedule(world, pos, duration / HATCH.len() as u32 + offset);
}

impl ScheduledBlock for Egg {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(|world, pos, _| schedule(world, pos));

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let (Some(content), Some(effects)) = (CONTENT.get(), EFFECTS.get()) else {
            return;
        };
        let Some(stage) = HATCH
            .iter()
            .position(|selector| content.state(selector) == Some(state))
        else {
            return;
        };
        let next = HATCH.get(stage + 1);
        let sound = if next.is_some() {
            "minecraft:block.sniffer_egg.crack"
        } else {
            "minecraft:block.sniffer_egg.hatch"
        };
        let at = center(pos);
        let pitch = 0.9 + world.random_double().unwrap_or_default() as f32 * 0.2;
        effects.play_sound(world, at, sound, SOUND_BLOCKS, 0.7, pitch);
        if let Some(next) = next {
            let Some(next) = content.state(next) else {
                return;
            };
            if world.write(&[BlockUpdate {
                position: pos,
                state: next,
                flags: UPDATE_CLIENTS,
            }]) == 1
            {
                // Pumpkin calls placed() only when the block type changes.
                schedule(world, pos);
            }
        } else if world.destroy(pos, false) {
            spawn_hatchling(world, at);
        }
    }
}

fn spawn_hatchling(world: World<'_>, at: [f64; 3]) {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let Some(id) = mobs.spawn(world, SKELORAPTOR, at) else {
        return;
    };
    let yaw = world.random_double().unwrap_or_default() as f32 * 360.0;
    let yaw = if yaw >= 180.0 { yaw - 360.0 } else { yaw };
    entities.with_entity(world, id, |mob| {
        mobs.set_age(mob, BABY_START_AGE);
        mobs.make_persistent(mob);
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            ..Default::default()
        });
    });
}
