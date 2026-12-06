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
    projectile_world,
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
    #[serde(default)]
    owner: Option<[u8; 16]>,
    #[serde(default)]
    payload: Option<Vec<u8>>,
    #[serde(default)]
    left_owner: bool,
}

type Nbt = std::collections::HashMap<String, fastnbt::Value>;

fn explosion_payload(stack: &[u8]) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let root: Nbt = fastnbt::from_bytes(stack).ok()?;
    let Value::Compound(components) = root.get("components")? else {
        return None;
    };
    let Value::Compound(fireworks) = components.get("minecraft:fireworks")? else {
        return None;
    };
    let Value::List(stars) = fireworks.get("explosions")? else {
        return None;
    };
    if !(1..=256).contains(&stars.len()) {
        return None;
    }
    fastnbt::to_bytes(&Nbt::from([
        (
            "id".into(),
            Value::String("minecraft:firework_rocket".into()),
        ),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(Nbt::from([(
                "minecraft:fireworks".into(),
                Value::Compound(fireworks.clone()),
            )])),
        ),
    ]))
    .ok()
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

pub(super) fn dispense(world: World<'_>, at: [f64; 3], motion: [f64; 3], stack: &[u8]) -> bool {
    spawn(world, at, motion, None, false, stack)
}

fn spawn(
    world: World<'_>,
    at: [f64; 3],
    motion: [f64; 3],
    owner: Option<Entity<'_>>,
    attached: bool,
    stack: &[u8],
) -> bool {
    let rocket_lifetime = lifetime(super::random(14));
    let owner_uuid = owner.and_then(|p| mobs::require().ok()?.uuid(p));
    let rocket = Rocket {
        rocket_lifetime,
        age: 0,
        motion,
        owner: owner_uuid,
        attached: owner_uuid.filter(|_| attached),
        payload: explosion_payload(stack),
        left_owner: false,
    };
    if !serde_json::to_vec(&rocket).is_ok_and(|data| {
        super::gust::spawn_projectile(world, "alexsmobs:enderiophage_rocket", at, &data)
    }) {
        return false;
    }
    if attached && let Some(player) = owner {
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
    if ctx.stack.count() == 0
        || !ctx.stack.read().is_some_and(|stack| {
            spawn(
                ctx.world,
                at,
                hand_launch_motion(),
                ctx.player,
                false,
                &stack,
            )
        })
    {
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
        || !ctx.stack.read().is_some_and(|stack| {
            spawn(
                ctx.world,
                view.position,
                hand_launch_motion(),
                Some(player),
                true,
                &stack,
            )
        })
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
    let owner = rocket
        .owner
        .or(rocket.attached)
        .and_then(|uuid| m.by_uuid(event.world, &uuid));
    let attached = rocket.attached.and(owner);
    let mut burst = false;
    if rocket.attached.is_some() {
        if let Some(Some(v)) = attached.and_then(|id| {
            es.with_entity(event.world, id, |p| {
                p.player_fall_flying()
                    .unwrap_or(false)
                    .then(|| p.view())
                    .flatten()
            })
        }) {
            at = v.position;
            rocket.motion = v.motion;
        }
    } else {
        rocket.accelerate();
        if let Some((target, block, fraction)) = super::hemolymph::impact_contact(
            event.world,
            actor,
            at,
            rocket.motion,
            &mut rocket.left_owner,
            owner,
            Some(0.5),
            |_| true,
        ) {
            burst = target.is_some() || (block && rocket.payload.is_some());
            // Keep the blast just outside solid collision shapes.
            let fraction = if block {
                (fraction - 1e-6).max(0.)
            } else {
                fraction
            };
            at = std::array::from_fn(|i| at[i] + rocket.motion[i] * fraction);
            if block {
                rocket.motion = [0.; 3];
            }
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
    if burst || rocket.expired() {
        if let Some(payload) = &rocket.payload
            && let Ok(projectiles) = projectile_world::require()
        {
            projectiles.firework_payload(event.world, actor.id(), owner, attached, payload);
        }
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
    fn firework_stars_survive_actor_reload_and_plain_rockets_stay_inert() {
        use fastnbt::Value;
        let mut stack = Nbt::from([("id".into(), Value::String(ITEM.into()))]);
        assert!(explosion_payload(&fastnbt::to_bytes(&stack).unwrap()).is_none());

        let fireworks = Value::Compound(Nbt::from([
            ("flight_duration".into(), Value::Int(3)),
            (
                "explosions".into(),
                Value::List(vec![Value::Compound(Nbt::from([(
                    "shape".into(),
                    Value::String("star".into()),
                )]))]),
            ),
        ]));
        let components = Value::Compound(Nbt::from([("minecraft:fireworks".into(), fireworks)]));
        stack.insert("components".into(), components.clone());
        let payload = explosion_payload(&fastnbt::to_bytes(&stack).unwrap()).unwrap();
        let mut rocket: Rocket = serde_json::from_str(
            r#"{"rocket_lifetime":25,"age":0,"motion":[0.0,0.05,0.0],"attached":null}"#,
        )
        .unwrap();
        assert!(rocket.payload.is_none());
        rocket.payload = Some(payload);
        let reloaded: Rocket =
            serde_json::from_slice(&serde_json::to_vec(&rocket).unwrap()).unwrap();
        let saved: Nbt = fastnbt::from_bytes(&reloaded.payload.unwrap()).unwrap();
        assert_eq!(saved["components"], components);
        assert_eq!(reloaded.rocket_lifetime, 25);
    }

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
            owner: None,
            payload: None,
            left_owner: false,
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
