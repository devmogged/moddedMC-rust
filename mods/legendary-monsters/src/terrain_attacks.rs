use std::f64::consts::{PI, TAU};

use moddedmc_api::{
    Pos,
    content::World,
    effects::ParticleOption,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityView},
    interaction::{UseOnBlock, UseResult},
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
const CLUB_RING_SPAWNER: u8 = 5;
const CLUB_SHOCKWAVE: u8 = 6;
const CLUB_SPAWNER_LIFETIME: u8 = 9;
const CLUB_COOLDOWN: u32 = 70;

pub const DINOSAUR_BONE_CLUB: &str = "legendary_monsters:dinosaur_bone_club";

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
        (attack <= CLUB_SHOCKWAVE && age <= COLUMN_LIFETIME + MAX_WARMUP && warmup <= MAX_WARMUP)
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
        SHOCKWAVE | CLUB_RING_SPAWNER | CLUB_SHOCKWAVE => (1.0, 1.0),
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

fn floor_at(world: World<'_>, x: i32, z: i32, min_y: f64, max_y: f64) -> Option<f64> {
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

pub fn shockwave(world: World<'_>, owner: [u8; 16], origin: [f64; 3], [x, z]: [f64; 2]) {
    let Some(y) = floor_at(world, x as i32, z as i32, origin[1], origin[1] + 1.0) else {
        return;
    };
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

pub fn use_club(context: &UseOnBlock<'_>) -> UseResult {
    let (Some(player), Some(mobs), Some(effects)) = (context.player, MOBS.get(), EFFECTS.get())
    else {
        return UseResult::Fail;
    };
    let (Some(view), Some(owner)) = (player.view(), mobs.uuid(player)) else {
        return UseResult::Fail;
    };
    if !player.player_item_ready(DINOSAUR_BONE_CLUB, CLUB_COOLDOWN) {
        return UseResult::Consume;
    }
    let world = context.world;
    effects.play_sound(
        world,
        view.position,
        "minecraft:entity.dragon_fireball.explode",
        7,
        2.0,
        1.0,
    );
    effects.camera_impulse(world, player.id(), view.position, 15.0, 0.1, 15);
    let Pos { x, y, z } = context.position;
    let min_y = view.position[1].min(f64::from(y) + 1.0);
    if let Some(ground) = floor_at(world, x, z, min_y, f64::from(y)) {
        spawn(
            world,
            [f64::from(x), ground, f64::from(z)],
            Fire {
                owner,
                attack: CLUB_RING_SPAWNER,
                age: 0,
                warmup: 0,
            },
        );
    }
    UseResult::Success
}

fn tick_club_ring(world: World<'_>, origin: [f64; 3], fire: Fire) {
    let (count, radius, angle, steps, delay) = match fire.age {
        3 => (2, 1.5, 4.0 * PI / 3.0, 1.5, 0),
        6 => (6, 2.5, 2.0 * PI / 5.0, 6.0, 0),
        9 => (11, 3.5, PI / 5.0, 11.0, 2),
        _ => return,
    };
    for point in 0..count {
        let theta = angle + f64::from(point) * TAU / steps;
        let x = origin[0] + theta.cos() * radius;
        let z = origin[2] + theta.sin() * radius;
        let Some(y) = floor_at(world, x as i32, z as i32, origin[1], origin[1] + 1.0) else {
            continue;
        };
        let at = [x, y, z];
        hit_club_wave(world, at, fire.owner, true);
        spawn(
            world,
            at,
            Fire {
                owner: fire.owner,
                attack: CLUB_SHOCKWAVE,
                warmup: delay,
                age: 0,
            },
        );
    }
}

fn hit_club_wave(world: World<'_>, [x, y, z]: [f64; 3], caster: [u8; 16], emerging: bool) {
    let (Some(mobs), Some(entities), Some(effects)) = (MOBS.get(), ENTITIES.get(), EFFECTS.get())
    else {
        return;
    };
    let Some(owner) = mobs.by_uuid(world, &caster) else {
        return;
    };
    entities.with_entity(world, owner, |source| {
        for id in entities.entities_matching(
            world,
            [x - 0.7, y, z - 0.7],
            [x + 0.7, y + 1.0, z + 0.7],
            owner,
            0,
        ) {
            entities.with_entity(world, id, |victim| {
                if living(victim) {
                    if emerging {
                        effects.play_sound(
                            world,
                            [x, y, z],
                            "minecraft:block.stone.break",
                            5,
                            1.0,
                            0.5,
                        );
                    }
                    if !mobs.allied(source, victim) && mobs.pet_owner(victim) != Some(caster) {
                        victim.hurt_by(owner, "minecraft:mob_attack", 7.0);
                    }
                }
            });
        }
    });
}

fn tick_club_wave(world: World<'_>, [x, y, z]: [f64; 3], fire: Fire) {
    if fire.age == 5 {
        hit_club_wave(world, [x, y, z], fire.owner, false);
    }
    let floor = Pos {
        x: x.floor() as i32,
        y: y.floor() as i32 - 1,
        z: z.floor() as i32,
    };
    let mut state = [0];
    if let Some(effects) = EFFECTS.get()
        && world.read(&[floor], &mut state)
    {
        effects.particles_with_options(
            world,
            "minecraft:block",
            [x, y + 0.5, z],
            [0.5, 0.0, 0.5],
            0.25,
            20,
            ParticleOption::Block(state[0]),
            None,
        );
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
        CLUB_RING_SPAWNER => {
            if let Some(view) = actor.view() {
                tick_club_ring(event.world, view.position, fire);
            }
            fire.age <= CLUB_SPAWNER_LIFETIME
        }
        CLUB_SHOCKWAVE => {
            if let Some(view) = actor.view() {
                tick_club_wave(event.world, view.position, fire);
            }
            fire.age <= SHOCKWAVE_LIFETIME + fire.warmup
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
        "minecraft:cloud",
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
        for id in entities.entities_matching(world, min, max, owner, 0) {
            entities.with_entity(world, id, |victim| {
                if living(victim) && !mobs.allied(source, victim) {
                    effects.play_sound(
                        world,
                        own.position,
                        "minecraft:block.stone.break",
                        5,
                        1.0,
                        0.5,
                    );
                    victim.hurt_by(owner, "minecraft:mob_attack", 17.0);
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
    for id in entities.entities_matching(world, min, max, actor.id(), 0) {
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
    for id in entities.entities_matching(world, min, max, source.id(), 0) {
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
