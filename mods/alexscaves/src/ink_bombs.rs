//! Released player ink throws, settled with the native selected-hand projectile transaction.

use moddedmc_api::{
    InterfaceUnavailable,
    effects::{self, SOUND_PLAYERS},
    entities::Entity,
    interaction::{UseItem, UseResult},
    projectile_world::{self, VanillaSpawn},
};

pub(crate) const ID: &str = "alexscaves:ink_bomb";
pub(crate) const GLOW_ID: &str = "alexscaves:glow_ink_bomb";
const PAYLOAD: &str = "alexscaves:thrown_ink";
const THROW_SOUND: &str = "minecraft:entity.snowball.throw";

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct InkPayload {
    #[serde(rename = "GlowingBomb")]
    pub(crate) glowing: bool,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    projectile_world::require_journaled_vanilla_launch()?;
    effects::require()?.require_registered_cloud_group()
}

pub(crate) fn payload(projectile: Entity<'_>) -> Option<InkPayload> {
    fastnbt::from_bytes(&projectile.data(PAYLOAD)?).ok()
}

pub(crate) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    let (glowing, Some(player), Ok(launch), Ok(fx)) = (
        ctx.item == GLOW_ID,
        ctx.player,
        projectile_world::require_journaled_vanilla_launch(),
        effects::require(),
    ) else {
        return UseResult::Fail;
    };
    let (Some(view), Some(eye)) = (player.view(), player.eye_height()) else {
        return UseResult::Fail;
    };
    let Ok(data) = fastnbt::to_bytes(&InkPayload { glowing }) else {
        return UseResult::Fail;
    };
    let [x, y, z] = view.position;
    let yaw = f64::from(ctx.yaw.to_radians());
    let pitch = f64::from(ctx.pitch.to_radians());
    let release_pitch = f64::from((ctx.pitch - 20.).to_radians());
    let direction = [
        -yaw.sin() * pitch.cos(),
        -release_pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let Some(mut velocity) =
        crate::abyssal_water_bolt::shot_velocity(ctx.world, direction, 0.65, 0.9)
    else {
        return UseResult::Fail;
    };
    velocity[0] += view.motion[0];
    velocity[2] += view.motion[2];
    if !view.on_ground {
        velocity[1] += view.motion[1];
    }
    let shot = VanillaSpawn {
        kind: "minecraft:snowball",
        position: [x, y + eye - f64::from(0.1_f32), z],
        velocity,
        data: Some((PAYLOAD, &data)),
    };
    if !launch.consume_hand(ctx.world, player, &mut ctx.stack, 1, &shot) {
        return UseResult::Fail;
    }
    let roll = ctx.world.random_double().unwrap_or(0.5) as f32;
    fx.play_sound(
        ctx.world,
        view.position,
        THROW_SOUND,
        SOUND_PLAYERS,
        0.5,
        (roll * 0.7 + 0.25) * 0.5,
    );
    UseResult::Consume
}
