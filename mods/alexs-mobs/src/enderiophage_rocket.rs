//! Enderiophage Rocket, Alex's Mobs 1.22.9.
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{UseItem, UseOnBlock, UseResult},
    items::{self, Item},
    mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

pub(super) const ITEM: &str = "alexsmobs:enderiophage_rocket";

pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&Rocket::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Rocket {
    rocket_lifetime: u8,
    age: u8,
    motion: [f64; 3],
    attached: Option<[u8; 16]>,
}

fn lifetime(roll: u64) -> u8 {
    18 + roll as u8
}

fn gaussian() -> f64 {
    let unit = || super::random(1 << 24) as f64 / f64::from(1 << 24);
    (-2. * (1. - unit()).ln()).sqrt() * (std::f64::consts::TAU * unit()).cos()
}

fn launch_position(block: [i32; 3], hit: [f32; 3], face: u8) -> Option<[f64; 3]> {
    let direction = [
        [0., -1., 0.],
        [0., 1., 0.],
        [0., 0., -1.],
        [0., 0., 1.],
        [-1., 0., 0.],
        [1., 0., 0.],
    ]
    .get(usize::from(face))?;
    Some(std::array::from_fn(|i| {
        f64::from(block[i]) + f64::from(hit[i]) + 0.15 * direction[i]
    }))
}

fn hand_launch_motion() -> [f64; 3] {
    [gaussian() * 0.001, 0.05, gaussian() * 0.001]
}

pub(super) fn dispense(world: World<'_>, at: [f64; 3], motion: [f64; 3]) -> bool {
    spawn(world, at, motion, None)
}

fn spawn(world: World<'_>, at: [f64; 3], motion: [f64; 3], attached: Option<Entity<'_>>) -> bool {
    let rocket_lifetime = lifetime(super::random(14));
    let attached_uuid = attached.and_then(|p| mobs::require().ok()?.uuid(p));
    if attached.is_some() && attached_uuid.is_none() {
        return false;
    }
    let rocket = Rocket {
        rocket_lifetime,
        age: 0,
        motion,
        attached: attached_uuid,
    };
    if !serde_json::to_vec(&rocket).is_ok_and(|data| {
        super::gust::spawn_projectile(world, "alexsmobs:enderiophage_rocket", at, &data)
    }) {
        return false;
    }
    if let Some(player) = attached {
        // Companion flight boost sends the same continuous elytra acceleration.
        player.player_flight_boost(u32::from(rocket_lifetime) + 1);
    }
    true
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    items::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: ITEM,
                display_name: "Enderiophage Rocket",
                carrier: "minecraft:paper",
                model: "minecraft:item/firework_rocket",
            },
        )
}

pub(super) fn use_on_block(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let p = ctx.position;
    let Some(at) = launch_position([p.x, p.y, p.z], ctx.hit, ctx.face) else {
        return UseResult::Fail;
    };
    if ctx.stack.count() == 0 || !spawn(ctx.world, at, hand_launch_motion(), None) {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    UseResult::Success
}

pub(super) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    let (Some(player), Ok(m)) = (ctx.player, mobs::require()) else {
        return UseResult::Pass;
    };
    if player.player_fall_flying() != Some(true) {
        return UseResult::Pass;
    }
    let (Some(view), Some(mode)) = (player.view(), m.game_mode(player)) else {
        return UseResult::Fail;
    };
    if ctx.stack.count() == 0
        || !spawn(ctx.world, view.position, hand_launch_motion(), Some(player))
    {
        return UseResult::Fail;
    }
    if mode != 1 {
        ctx.stack.shrink(1);
    }
    UseResult::Success
}

impl Rocket {
    fn advance(&mut self) {
        self.age += 1;
    }
    fn expired(&self) -> bool {
        self.age > self.rocket_lifetime
    }
    fn accelerate(&mut self) {
        self.motion[0] *= 1.15;
        self.motion[1] += 0.04;
        self.motion[2] *= 1.15;
    }
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Ok(mut rocket) = serde_json::from_slice::<Rocket>(data) else {
        return false;
    };
    let actor = event.actor.entity;
    let (Some(view), Ok(fx), Ok(m), Ok(es)) = (
        actor.view(),
        effects::require(),
        mobs::require(),
        entities::require(),
    ) else {
        return false;
    };
    let mut at = view.position;
    if rocket.age == 0 {
        fx.play_sound(
            event.world,
            at,
            "minecraft:entity.firework_rocket.launch",
            5,
            3.,
            1.,
        );
    }
    if let Some(owner) = rocket.attached {
        if let Some(Some(v)) = m
            .by_uuid(event.world, &owner)
            .and_then(|id| es.with_entity(event.world, id, |p| p.view()))
        {
            at = v.position;
            rocket.motion = v.motion;
        }
    } else {
        rocket.accelerate();
        let next = std::array::from_fn(|i| at[i] + rocket.motion[i]);
        if event
            .world
            .raycast(at, next, Some(actor.id()))
            .is_some_and(|(block, _)| block.is_none())
        {
            at = next;
        } else {
            // The ordinary rocket stops against a collider; no explosion payload is present.
            rocket.motion = [0.; 3];
        }
    }
    actor.set_position(at);
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: rocket.motion,
        ..Default::default()
    });
    rocket.advance();
    fx.particles(
        event.world,
        "minecraft:end_rod",
        [at[0], at[1] - 0.3, at[2]],
        [0.05, 0.05, 0.05],
        0.1,
        1,
    );
    if rocket.expired() {
        // shortcut: the custom DNA particle and firework explosion payload need host/client support.
        fx.particles(event.world, "minecraft:explosion", at, [0.; 3], 0., 1);
        fx.particles(
            event.world,
            "minecraft:end_rod",
            at,
            [0.15; 3],
            0.15,
            15 + super::random(15) as u32,
        );
        fx.play_sound(
            event.world,
            at,
            "minecraft:entity.firework_rocket.blast",
            5,
            20.,
            0.95 + super::random(1000) as f32 * 0.0001,
        );
        actor.discard();
    } else if let Ok(data) = serde_json::to_vec(&rocket) {
        event.actor.set_data(&data);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_lifetime_and_launch_offsets() {
        assert_eq!(lifetime(0), 18);
        assert_eq!(lifetime(13), 31);
        assert_eq!(
            launch_position([1, 2, 3], [0.5, 1., 0.5], 1),
            Some([1.5, 3.15, 3.5])
        );
        assert!(launch_position([1, 2, 3], [0.; 3], 6).is_none());
        let mut rocket = Rocket {
            rocket_lifetime: 18,
            age: 0,
            motion: [0., 0.05, 0.],
            attached: None,
        };
        for _ in 0..18 {
            rocket.advance();
            rocket.accelerate();
            assert!(!rocket.expired());
        }
        rocket.advance();
        assert!(rocket.expired());
        assert!((rocket.motion[1] - 0.77).abs() < 1e-9);
    }
}
