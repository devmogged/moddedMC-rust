use std::f64::consts::TAU;

use moddedmc_api::{
    Pos,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityView},
    native_entity::{Event, Phase, Spawn},
};

use crate::{EFFECTS, ENTITIES, MOBS, actors, ancient_guardian::combat};

const COLUMN_WIDTH: f32 = 0.75;
const COLUMN_HEIGHT: f32 = 0.5;
const COLUMN_LIFETIME: u8 = 60;
const BREATH_LIFETIME: u8 = 50;
const BREATH_RANGE: f64 = 10.0;
const BREATH_HALF_ARC: f64 = 22.5;
const SPIKE_WIDTH: f32 = 0.6;
const SPIKE_HEIGHT: f32 = 1.95;
const SPIKE_LIFETIME: u8 = 34;
const SHOCKWAVE_LIFETIME: u8 = 3;
const MAX_WARMUP: u8 = 16;
const COLUMN: u8 = 0;
const BREATH: u8 = 1;
const ICE_SPIKE: u8 = 2;
const SHOCKWAVE: u8 = 3;
const BOOT_COLUMN: u8 = 4;
const BOOT_COLUMN_LIFETIME: u8 = 40;
const POISON_SPAWNER: u8 = 5;
const POISON_SHOCKWAVE: u8 = 6;
const POISON_LIFETIME: u8 = 9;

pub const PAYLOAD: &[u8; 5] = b"LMTA\x01";

#[derive(Clone, Copy)]
struct Fire {
    owner: [u8; 16],
    attack: u8,
    age: u8,
    warmup: u8,
}

impl Fire {
    fn encode(self) -> [u8; 24] {
        let mut bytes = [0; 24];
        bytes[..5].copy_from_slice(PAYLOAD);
        bytes[5..21].copy_from_slice(&self.owner);
        bytes[21..].copy_from_slice(&[self.attack, self.age, self.warmup]);
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (owner, &[attack, age, warmup]) = bytes.get(5..)?.split_last_chunk::<3>()?;
        (attack <= POISON_SHOCKWAVE && age <= COLUMN_LIFETIME + MAX_WARMUP && warmup <= MAX_WARMUP)
            .then_some(Self {
                owner: owner.try_into().ok()?,
                attack,
                age,
                warmup,
            })
    }
}

fn spawn(world: World<'_>, position: [f64; 3], fire: Fire) {
    let (width, height) = match fire.attack {
        ICE_SPIKE => (SPIKE_WIDTH, SPIKE_HEIGHT),
        SHOCKWAVE | POISON_SPAWNER | POISON_SHOCKWAVE => (1.0, 1.0),
        _ => (COLUMN_WIDTH, COLUMN_HEIGHT),
    };
    actors::spawn(
        world,
        &Spawn {
            uuid: actors::uuid(),
            position,
            width,
            height,
            physics: false,
            data: &fire.encode(),
        },
    );
}

pub fn fire_strike(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) {
    let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    for direction in 0..10 {
        let facing = f64::from(direction) * TAU / 10.0;
        for step in 1..=8 {
            let distance = 1.25 * 1.15 * f64::from(step);
            let x = at[0] + facing.cos() * distance;
            let z = at[2] + facing.sin() * distance;
            let Some(y) = floor_at(world, x as i32, z as i32, at[1], at[1] + 2.0) else {
                continue;
            };
            spawn(
                world,
                [x, y, z],
                Fire {
                    owner,
                    attack: COLUMN,
                    age: 0,
                    warmup: step / 2,
                },
            );
        }
    }
}

pub fn boot_column(world: World<'_>, wearer: Entity<'_>) {
    let (Some(owner), Some(view)) = (MOBS.get().and_then(|mobs| mobs.uuid(wearer)), wearer.view())
    else {
        return;
    };
    let [x, y, z] = view.position;
    let Some(ground) = floor_at(world, x as i32, z as i32, y, y) else {
        return;
    };
    spawn(
        world,
        [x, ground, z],
        Fire {
            owner,
            attack: BOOT_COLUMN,
            age: 0,
            warmup: 0,
        },
    );
}

pub fn mossy_spawner(world: World<'_>, wearer: Entity<'_>) {
    let (Some(owner), Some(view)) = (MOBS.get().and_then(|mobs| mobs.uuid(wearer)), wearer.view())
    else {
        return;
    };
    let [x, y, z] = view.position;
    if let Some(ground) = floor_at(world, x as i32, z as i32, y, y) {
        spawn(
            world,
            [x, ground, z],
            Fire {
                owner,
                attack: POISON_SPAWNER,
                age: 0,
                warmup: 0,
            },
        );
    }
}

pub(super) fn floor_at(world: World<'_>, x: i32, z: i32, min_y: f64, max_y: f64) -> Option<f64> {
    let pos = Pos { x, y: 0, z };
    for y in ((min_y.floor() as i32 - 1)..=max_y.floor() as i32).rev() {
        if world.face_sturdy(Pos { y: y - 1, ..pos }, 1) {
            let shape = world.collision_shape(Pos { y, ..pos })?;
            let surface = shape.iter().map(|aabb| aabb.max[1]).fold(0.0, f64::max);
            return Some(f64::from(y) + surface);
        }
    }
    None
}

pub fn breath(world: World<'_>, mob: Entity<'_>, mut at: [f64; 3]) {
    if let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) {
        at[1] += 1.0;
        spawn(
            world,
            at,
            Fire {
                owner,
                attack: BREATH,
                age: 0,
                warmup: 0,
            },
        );
    }
}

pub fn ice_spike(
    world: World<'_>,
    owner: [u8; 16],
    x: f64,
    z: f64,
    height: [f64; 2],
    warmup: u8,
    floor_coordinates: bool,
) {
    let (block_x, block_z) = if floor_coordinates {
        (x.floor() as i32, z.floor() as i32)
    } else {
        (x as i32, z as i32)
    };
    let Some(y) = floor_at(world, block_x, block_z, height[0], height[1]) else {
        return;
    };
    spawn(
        world,
        [x, y, z],
        Fire {
            owner,
            attack: ICE_SPIKE,
            age: 0,
            warmup,
        },
    );
}

pub fn shockwave_ring(
    world: World<'_>,
    mob: Entity<'_>,
    origin: [f64; 3],
    radius: f64,
    count: u8,
    offset: f64,
) {
    let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    for index in 0..count {
        let angle = f64::from(index) * TAU / f64::from(count) + offset;
        let x = origin[0] + angle.cos() * radius;
        let z = origin[2] + angle.sin() * radius;
        if let Some(y) = floor_at(world, x as i32, z as i32, origin[1], origin[1] + 1.0) {
            spawn(
                world,
                [x, y, z],
                Fire {
                    owner,
                    attack: SHOCKWAVE,
                    age: 0,
                    warmup: 0,
                },
            );
        }
    }
}

pub fn tick(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let actor = event.actor.entity;
    let Some(mut fire) = Fire::decode(data) else {
        actor.discard();
        return false;
    };
    fire.age += 1;
    let live = match fire.attack {
        COLUMN => {
            tick_ground_attack(&event, fire);
            fire.age <= COLUMN_LIFETIME + fire.warmup
        }
        BOOT_COLUMN => {
            tick_ground_attack(&event, fire);
            fire.age <= BOOT_COLUMN_LIFETIME
        }
        ICE_SPIKE => {
            tick_ground_attack(&event, fire);
            fire.age <= SPIKE_LIFETIME + fire.warmup
        }
        SHOCKWAVE => {
            tick_shockwave(&event, fire);
            fire.age <= SHOCKWAVE_LIFETIME
        }
        POISON_SPAWNER => {
            tick_poison_spawner(&event, fire);
            fire.age <= POISON_LIFETIME
        }
        POISON_SHOCKWAVE => {
            tick_shockwave(&event, fire);
            fire.age <= POISON_LIFETIME + fire.warmup
        }
        _ => tick_breath(&event, fire) && fire.age <= BREATH_LIFETIME,
    };
    if live {
        event.actor.set_data(&fire.encode());
    } else {
        actor.discard();
    }
    false
}

fn tick_poison_spawner(event: &Event<'_>, fire: Fire) {
    tick_shockwave(event, fire);
    let (radius, sectors, count, offset, warmup) = match fire.age {
        3 => (1.5, 1.5, 2, 2.0 * TAU / 3.0, 0),
        6 => (2.5, 6.0, 6, TAU / 5.0, 0),
        9 => (3.5, 11.0, 11, TAU / 10.0, 2),
        _ => return,
    };
    let Some(view) = event.actor.entity.view() else {
        return;
    };
    let [x, y, z] = view.position;
    for index in 0..count {
        let angle = f64::from(index) * TAU / sectors + offset;
        let x = x + angle.cos() * radius;
        let z = z + angle.sin() * radius;
        if let Some(ground) = floor_at(event.world, x as i32, z as i32, y, y + 1.0) {
            spawn(
                event.world,
                [x, ground, z],
                Fire {
                    owner: fire.owner,
                    attack: POISON_SHOCKWAVE,
                    age: 0,
                    warmup,
                },
            );
        }
    }
}

fn tick_shockwave(event: &Event<'_>, fire: Fire) {
    let actor = event.actor.entity;
    let (Some(mobs), Some(entities), Some(effects), Some(body), Some(own)) = (
        MOBS.get(),
        ENTITIES.get(),
        EFFECTS.get(),
        actor.body(),
        actor.view(),
    ) else {
        return;
    };
    let world = event.world;
    effects.particles(
        world,
        if fire.attack == POISON_SHOCKWAVE {
            "minecraft:happy_villager"
        } else {
            "minecraft:cloud"
        },
        own.position,
        [0.3, 0.4, 0.3],
        0.02,
        1,
    );
    if fire.age != 1 {
        return;
    }
    let Some(owner) = mobs.by_uuid(world, &fire.owner) else {
        return;
    };
    let min = [body.min[0] - 0.2, body.min[1], body.min[2] - 0.2];
    let max = [body.max[0] + 0.2, body.max[1], body.max[2] + 0.2];
    entities.with_entity(world, owner, |source| {
        let skeloraptor = mobs.kind(source) == Some(crate::companions::SKELORAPTOR);
        let riders = skeloraptor.then(|| mobs.passengers(source));
        let damage = match fire.attack {
            POISON_SPAWNER => 8.0,
            POISON_SHOCKWAVE => 5.0,
            _ if skeloraptor => 4.0,
            _ => 17.0,
        };
        for id in entities.entities_matching(
            world,
            min,
            max,
            owner,
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING,
        ) {
            entities.with_entity(world, id, |victim| {
                if living(victim)
                    && !mobs.allied(source, victim)
                    && !riders.as_ref().is_some_and(|riders| {
                        riders.contains(&id) || crate::skeloraptor::allied(source, victim)
                    })
                {
                    effects.play_sound(
                        world,
                        own.position,
                        "minecraft:block.stone.break",
                        5,
                        1.0,
                        0.5,
                    );
                    if fire.attack == POISON_SHOCKWAVE {
                        victim.add_effect("minecraft:poison", 80, 2, false, true);
                        source.add_effect("minecraft:regeneration", 100, 2, false, true);
                    }
                    victim.hurt_by(owner, "minecraft:mob_attack", damage);
                }
            });
        }
    });
}

fn tick_ground_attack(event: &Event<'_>, fire: Fire) {
    let actor = event.actor.entity;
    let (Some(mobs), Some(entities), Some(effects), Some(body), Some(view)) = (
        MOBS.get(),
        ENTITIES.get(),
        EFFECTS.get(),
        actor.body(),
        actor.view(),
    ) else {
        return;
    };
    let world = event.world;
    let ice = fire.attack == ICE_SPIKE;
    let active_age = fire.age.saturating_sub(fire.warmup);
    if ice {
        if active_age == 3 {
            let pitch = 0.85 + world.random_float().unwrap_or_default() * 0.2;
            effects.play_sound(
                world,
                view.position,
                "legendary_monsters:ice_spike_emerge",
                5,
                0.5,
                pitch,
            );
        }
        if active_age != 0 {
            effects.particles(
                world,
                "minecraft:snowflake",
                view.position,
                [0.14, 0.5, 0.14],
                0.05,
                4,
            );
        }
    } else {
        effects.particles(
            world,
            "minecraft:flame",
            view.position,
            [0.07, 0.2, 0.07],
            0.025,
            1,
        );
    }
    if !fire.age.is_multiple_of(5) || ice && !(11..30).contains(&active_age) {
        return;
    }
    let owner = mobs.by_uuid(world, &fire.owner);
    let min = [body.min[0] - 0.2, body.min[1], body.min[2] - 0.2];
    let max = [body.max[0] + 0.2, body.max[1], body.max[2] + 0.2];
    for id in entities.entities_matching(
        world,
        min,
        max,
        actor.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        if owner == Some(id) {
            continue;
        }
        entities.with_entity(world, id, |victim| {
            if !living(victim)
                || owner.is_some_and(|owner| {
                    entities.with_entity(world, owner, |source| mobs.allied(source, victim))
                        == Some(true)
                })
            {
                return;
            }
            if ice {
                victim.hurt_by(
                    owner.unwrap_or(actor.id()),
                    "minecraft:mob_attack",
                    if owner.is_some() { 5.0 } else { 3.0 },
                );
                victim.add_effect(crate::frostbitten_golem::FREEZE, 60, 0, false, true);
            } else {
                let damage = if fire.attack == BOOT_COLUMN && owner.is_some() {
                    2.0
                } else {
                    10.0
                };
                victim.hurt_by(actor.id(), "minecraft:mob_attack", damage);
                mobs.set_on_fire(victim, 80);
            }
        });
    }
}

fn tick_breath(event: &Event<'_>, fire: Fire) -> bool {
    let (Some(entities), Some(owner)) = (
        ENTITIES.get(),
        MOBS.get()
            .and_then(|mobs| mobs.by_uuid(event.world, &fire.owner)),
    ) else {
        return true;
    };
    entities
        .with_entity(event.world, owner, |source| {
            if source.flags() & ENTITY_ALIVE == 0 {
                return false;
            }
            if let Some(mut view) = source.view() {
                view.position[1] += 1.0;
                event.actor.entity.set_position(view.position);
                breathe(event.world, source, view, fire.age);
            }
            true
        })
        .unwrap_or(true)
}

fn breathe(world: World<'_>, source: Entity<'_>, view: EntityView, age: u8) {
    let (Some(mobs), Some(entities), Some(effects)) = (MOBS.get(), ENTITIES.get(), EFFECTS.get())
    else {
        return;
    };
    let from = view.position;
    let yaw = f64::from(view.head_yaw);
    let pitch = -f64::from(view.pitch);
    let yaw_rad = yaw.to_radians();
    let pitch_rad = pitch.to_radians();
    let direction = [
        -yaw_rad.sin() * pitch_rad.cos(),
        pitch_rad.sin(),
        yaw_rad.cos() * pitch_rad.cos(),
    ];
    effects.particles(
        world,
        "minecraft:flame",
        std::array::from_fn(|axis| from[axis] + direction[axis]),
        direction,
        0.56,
        0,
    );
    if !age.is_multiple_of(3) {
        return;
    }
    let min = from.map(|axis| axis - BREATH_RANGE);
    let max = from.map(|axis| axis + BREATH_RANGE);
    for id in entities.entities_matching(
        world,
        min,
        max,
        source.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |victim| {
            let Some(body) = victim.body() else { return };
            let Some(view) = victim.view() else { return };
            if !living(victim) || mobs.allied(source, victim) {
                return;
            }
            let x = view.position[0] - from[0];
            let z = view.position[2] - from[2];
            let y = (body.max[1] + body.min[1]) * 0.5 - from[1];
            let flat = x.hypot(z);
            let distance = flat.hypot(y);
            let reach = f64::from(age / 2) + 1.0;
            if distance > 2.0
                && (distance > reach.min(BREATH_RANGE)
                    || !in_cone(z.atan2(x).to_degrees() - 90.0, yaw)
                    || !in_cone(y.atan2(flat).to_degrees(), pitch))
            {
                return;
            }
            if victim.hurt_by(source.id(), "minecraft:mob_attack", 11.0) == Some(true) {
                mobs.set_on_fire(victim, 60);
                combat::motion(
                    victim,
                    [view.motion[0] * 0.25, view.motion[1], view.motion[2] * 0.25],
                );
            }
        });
    }
}

fn living(entity: Entity<'_>) -> bool {
    entity.flags() & ENTITY_ALIVE != 0
        && entity
            .view()
            .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
}

fn in_cone(actual: f64, facing: f64) -> bool {
    ((actual - facing + 180.0).rem_euclid(360.0) - 180.0).abs() <= BREATH_HALF_ARC
}
