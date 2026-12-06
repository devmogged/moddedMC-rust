use std::{num::NonZeroU32, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    effects::SOUND_PLAYERS,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    stacks::{self, ItemStacks},
};

use crate::{EFFECTS, dune_bomb};

const ID: &str = "legendary_monsters:sand_cannon";
const USE_DURATION: NonZeroU32 = NonZeroU32::new(72_000).unwrap();
const MIN_DRAW_TICKS: u32 = 16;
const COOLDOWN_TICKS: u16 = 130;
static STACKS: OnceLock<ItemStacks> = OnceLock::new();

pub fn cooldown_component() -> Value {
    crate::equipment::compound([
        ("seconds", Value::Float(f32::from(COOLDOWN_TICKS) / 20.0)),
        ("cooldown_group", Value::String(ID.to_owned())),
    ])
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    let _ = STACKS.set(stacks);
    Ok(())
}

pub fn use_control(context: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    if context.item != ID {
        return ItemUseControl::Pass;
    }
    match context.phase {
        ItemUseStagePhase::Start
            if context
                .player
                .is_some_and(|player| player.player_item_ready(ID, 0)) =>
        {
            return ItemUseControl::Start(USE_DURATION);
        }
        ItemUseStagePhase::Release if elapsed >= MIN_DRAW_TICKS => fire(context),
        _ => {}
    }
    ItemUseControl::Handled
}

fn fire(context: &mut ItemUse<'_, ItemUseStagePhase>) {
    let (Some(player), Some(stacks), Some(effects)) = (context.player, STACKS.get(), EFFECTS.get())
    else {
        return;
    };
    let (Some(view), Some(eye_height)) = (player.view(), player.eye_height()) else {
        return;
    };
    let mut origin = view.position;
    origin[1] += eye_height;
    let (sin_yaw, cos_yaw) = f64::from(view.yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(view.pitch).to_radians().sin_cos();
    let direction = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch];
    let world = context.world;
    if !dune_bomb::shoot(world, player, origin, direction, 1.0, 1.0) {
        return;
    }

    if !context.creative
        && let Some(worn) = context
            .stack
            .read()
            .and_then(|stack| stacks.damage(&stack, 1))
    {
        context.stack.write(&worn);
    }
    player.player_item_ready(ID, u32::from(COOLDOWN_TICKS));
    let position = view.position.map(|value| value.floor() + 0.5);
    effects.play_sound(
        world,
        position,
        "legendary_monsters:cannon_shoot_1",
        SOUND_PLAYERS,
        2.0,
        1.0,
    );
    let second = if world.random_int(2) == Some(0) {
        "legendary_monsters:cannon_shoot_2"
    } else {
        "legendary_monsters:cannon_shoot_3"
    };
    effects.play_sound(world, position, second, SOUND_PLAYERS, 2.0, 1.0);
}
