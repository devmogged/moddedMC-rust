//! Anaconda, Komodo dragon, warped toad, tarantula hawk and bone serpent
//! from the official 1.22.9 release.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange, SET_MOTION},
    interaction::{self, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

pub const ANACONDA: &str = "alexsmobs:anaconda";
pub const KOMODO: &str = "alexsmobs:komodo_dragon";
pub const TOAD: &str = "alexsmobs:warped_toad";
pub const HAWK: &str = "alexsmobs:tarantula_hawk";
pub const SERPENT: &str = "alexsmobs:bone_serpent";
pub const ANACONDA_MELEE: u64 = 5001;
pub const ANACONDA_PREY: u64 = 5002;
pub const ANACONDA_RETALIATION: u64 = 5003;
pub const TOAD_TONGUE: u64 = 5005;
pub const TOAD_PREY: u64 = 5006;
pub const TOAD_RETALIATION: u64 = 5007;
pub const KOMODO_BREED: u64 = 5008;
pub const KOMODO_SIT: u64 = 5009;
pub const KOMODO_FOLLOW: u64 = 5010;
pub const TOAD_LEAP: u64 = 5011;
pub const ANACONDA_BREED: u64 = 5012;
pub const TOAD_SIT: u64 = 5013;
pub const TOAD_FOLLOW: u64 = 5014;
pub const HAWK_SIT: u64 = 5015;
pub const HAWK_FOLLOW: u64 = 5016;
pub const HAWK_MELEE: u64 = 5018;
pub const HAWK_PREY: u64 = 5019;
pub const HAWK_RETALIATION: u64 = 5020;
pub const HAWK_BREED: u64 = 5021;
pub const HAWK_ROAM: u64 = 5022;
pub const HAWK_FLEE: u64 = 5023;
pub const HAWK_BURY_GOAL: u64 = 5024;
pub const KOMODO_FOOD: u64 = 5028;
pub const TOAD_FOOD: u64 = 5029;
const HAWK_STING: &str = "alexsmobs:debilitating_sting";
const HAWK_BROOD: &str = "alexsmobs:hawk_brood";
const HAWK_FLIGHT: &str = "alexsmobs:hawk_flight";
const HAWK_ATTACK: &str = "alexsmobs:hawk_attack";
const HAWK_NETHER: &str = "alexsmobs:hawk_nether";
const HAWK_ROAM_TARGET: &str = "alexsmobs:hawk_roam";
const HAWK_FEAR: &str = "alexsmobs:hawk_fear";
const HAWK_BURY: &str = "alexsmobs:hawk_bury";

fn hawk_sting_duration(arthropod: bool) -> i32 {
    if arthropod { 2400 } else { 600 }
}

fn hawk_sting_tick(world: World<'_>, victim: Entity<'_>, effect: effects::EffectInstance) -> bool {
    let Ok(mobs) = mobs::require() else {
        return true;
    };
    let kind = super::mob_type::logical_kind(mobs, victim);
    if !super::mob_type::arthropod(kind, victim) {
        if mobs.health(victim).is_some_and(|(hp, max)| hp > max * 0.5) {
            victim.hurt("minecraft:magic", 1.);
        }
    } else if effect.duration == 1 {
        let view = victim.view();
        victim.set_mob_collision_disabled(false);
        mobs.set_no_gravity(victim, false);
        victim.hurt("minecraft:magic", (f32::from(effect.amplifier) + 1.) * 30.);
        if effect.amplifier > 0
            && let Some(view) = view
        {
            let mut at = view.position;
            while at[1] < 256. {
                let pos = Pos {
                    x: at[0].floor() as i32,
                    y: at[1].floor() as i32,
                    z: at[2].floor() as i32,
                };
                if block_at(world, pos).is_some_and(|id| id == "minecraft:air") {
                    break;
                }
                at[1] += 1.;
            }
            at[1] = at[1].floor() + 0.1;
            if let (Some(id), Ok(entities)) = (mobs.spawn(world, HAWK, at), entities::require()) {
                entities.with_entity(world, id, |baby| mobs.set_age(baby, -24000));
            }
        }
    } else {
        let buried = victim.flags() & moddedmc_api::abi::ENTITY_NO_PHYSICS != 0
            || victim.in_wall() == Some(true);
        if buried {
            motion(victim, [0.; 3]);
            victim.set_mob_collision_disabled(true);
        }
        mobs.set_no_gravity(victim, buried);
        // A short refresh expires naturally even if the sting is removed early.
        // The host cannot attach a conditional attribute modifier to a custom effect.
        if let Ok(fx) = effects::require() {
            fx.add_effect_with_flags(victim, "minecraft:slowness", 2, 6, false, false, false);
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HawkBurial {
    victim: [u8; 16],
    sand: Pos,
    stage: [f64; 3],
    ticks: u32,
}

impl HawkBurial {
    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 56 {
            return None;
        }
        let integer =
            |offset: usize| i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let stage = std::array::from_fn(|i| {
            let offset = 28 + i * 8;
            f64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
        });
        let ticks = u32::from_le_bytes(bytes[52..56].try_into().ok()?);
        if !stage.into_iter().all(f64::is_finite) || ticks > 200 {
            return None;
        }
        Some(Self {
            victim: bytes[..16].try_into().ok()?,
            sand: Pos {
                x: integer(16),
                y: integer(20),
                z: integer(24),
            },
            stage,
            ticks,
        })
    }

    fn encode(self) -> [u8; 56] {
        let mut bytes = [0; 56];
        bytes[..16].copy_from_slice(&self.victim);
        for (i, value) in [self.sand.x, self.sand.y, self.sand.z]
            .into_iter()
            .enumerate()
        {
            let offset = 16 + i * 4;
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (i, value) in self.stage.into_iter().enumerate() {
            let offset = 28 + i * 8;
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[52..].copy_from_slice(&self.ticks.to_le_bytes());
        bytes
    }

    fn depth(self) -> f64 {
        (f64::from(self.ticks) * 0.05).min(3.)
    }
}

fn hawk_sand(world: World<'_>, pos: Pos) -> bool {
    floor_tag(world, pos, "minecraft:sand")
}

fn hawk_sand_near(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> Option<Pos> {
    let [x, y, z] = at.map(|value| value.floor() as i32);
    for _ in 0..15 {
        let mut pos = Pos {
            x: x + mob.world_random_int(24)? - 12,
            y: y - 5,
            z: z + mob.world_random_int(24)? - 12,
        };
        while pos.y < 255 {
            let Some(id) = block_at(world, pos) else {
                break;
            };
            if matches!(
                id.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            ) {
                pos.y -= 1;
                if hawk_sand(world, pos) {
                    return Some(pos);
                }
                break;
            }
            pos.y += 1;
        }
    }
    None
}

fn hawk_bury(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Ok(fx)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        effects::require(),
    ) else {
        return false;
    };
    let Some(mut burial) = read_bytes(mob, HAWK_BURY).and_then(|b| HawkBurial::decode(&b)) else {
        return false;
    };
    let valid = burial.ticks < 200
        && hawk_sand(world, burial.sand)
        && entities.with_entity_uuid(world, burial.victim, |target_world, target| {
            target_world.id() == world.id()
                && target.flags() & entities::ENTITY_ALIVE != 0
                && fx.effect_instance(target, HAWK_STING).is_some()
                && (burial.ticks != 0 || target.vehicle() == Some(mob.id()))
        }) == Some(true);
    if phase == goal_phase::STOP || !valid {
        entities.with_entity_uuid(world, burial.victim, |target_world, target| {
            if target_world.id() == world.id() && target.vehicle() == Some(mob.id()) {
                target.stop_riding();
            }
            if burial.ticks > 0 && fx.effect_instance(target, HAWK_STING).is_none() {
                target.set_mob_collision_disabled(false);
                mobs.set_no_gravity(target, false);
            }
        });
        mob.set_data(HAWK_BURY, &[]);
        ai.set_target(world, mob, None);
        ai.stop(mob);
        return false;
    }
    if matches!(
        phase,
        goal_phase::CAN_START | goal_phase::CONTINUE | goal_phase::START
    ) {
        return true;
    }
    if phase != goal_phase::TICK {
        return false;
    }
    entities
        .with_entity_uuid(world, burial.victim, |_, target| {
            let (Some(view), Some(other)) = (mob.view(), target.view()) else {
                return false;
            };
            hawk_land(mob);
            let at = [
                f64::from(burial.sand.x) + 0.5,
                f64::from(burial.sand.y) + 0.5,
                f64::from(burial.sand.z) + 0.5,
            ];
            if burial.ticks == 0 && super::pack2_items::distance(view.position, at) < 3. {
                burial.stage = other.position;
                if target.set_mob_collision_disabled(true) != Some(true) {
                    return false;
                }
                target.stop_riding();
                burial.ticks = 1;
            } else if burial.ticks != 0 {
                burial.ticks += 1;
            }
            if burial.ticks == 0 {
                if let Some(body) = target.body() {
                    mobs.set_seat_offset(
                        mob,
                        0,
                        [0., 0., -(1. + (body.max[0] - body.min[0]) * 0.5)],
                    );
                }
                ai.walk_to(mob, [at[0], at[1] + 0.5, at[2]], 0.5);
            } else {
                let mut position = burial.stage;
                position[1] -= burial.depth();
                target.set_mob_collision_disabled(true);
                mobs.set_no_gravity(target, true);
                motion(target, [0.; 3]);
                target.set_position(position);
                ai.walk_to(mob, burial.stage, 0.85);
            }
            write_bytes(mob, HAWK_BURY, &burial.encode());
            false
        })
        .unwrap_or(false)
}

fn hawk_fly(mob: Entity<'_>, at: [f64; 3], speed: f64) {
    let (Ok(mobs), Some(view)) = (mobs::require(), mob.view()) else {
        return;
    };
    if mobs.age(mob).is_some_and(|age| age < 0) {
        return;
    }
    if counter(mob, HAWK_FLIGHT) == 0 {
        set_counter(mob, HAWK_FLIGHT, 1);
    }
    mobs.set_no_gravity(mob, true);
    mob.reset_fall_distance();
    let delta = std::array::from_fn::<_, 3, _>(|i| at[i] - view.position[i]);
    let distance = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
    let motion = if distance < 1. {
        view.motion.map(|v| v * 0.5)
    } else {
        let angle = (f64::from(view.body_yaw) + 90.).to_radians();
        let sway =
            (f64::from(mob.age().unwrap_or(0)) * 0.2).sin() * 2. * 0.003 * distance.min(100.);
        [
            view.motion[0] + delta[0] * speed * 0.05 / distance - sway * angle.sin(),
            view.motion[1] + delta[1] * speed * 0.05 / distance,
            view.motion[2] + delta[2] * speed * 0.05 / distance + sway * angle.cos(),
        ]
    };
    let yaw = -delta[0].atan2(delta[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}

fn hawk_land(mob: Entity<'_>) {
    if counter(mob, HAWK_FLIGHT) != 0 {
        set_counter(mob, HAWK_FLIGHT, 0);
    }
    if let Ok(mobs) = mobs::require() {
        mobs.set_no_gravity(mob, false);
    }
}

fn hawk_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Some(view), Some(age)) = (mobs::require(), mob.view(), mob.age()) else {
        return;
    };
    if age == 1
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        use mob_ai::native_goal_kind as native;
        goals.add(mob, native::SWIM, 0, 1., "");
        goals.add(mob, native::LOOK_AT_ENTITY, 9, 6., "minecraft:player");
        goals.add(mob, native::LOOK_AROUND, 10, 1., "");
    }
    if counter(mob, HAWK_NETHER) == 0 {
        let pos = Pos {
            x: view.position[0].floor() as i32,
            y: view.position[1].floor() as i32,
            z: view.position[2].floor() as i32,
        };
        if let Some(nether) = world.in_biome(pos, "#alexsmobs:spawns_nether_tarantula_hawks") {
            set_counter(mob, HAWK_NETHER, if nether { 2 } else { 1 });
        }
    }
    if age > 0 && age % 300 == 0 {
        mobs.heal(mob, 1.);
    }
    let mut flying = counter(mob, HAWK_FLIGHT);
    if flying > 0 {
        if pet(mob).is_some_and(|p| p.command == 2)
            || mob.vehicle().is_some()
            || mobs.is_in_love(mob) == Some(true)
            || mobs.age(mob).is_some_and(|age| age < 0)
        {
            hawk_land(mob);
            flying = 0;
        } else {
            if (flying - 1).is_multiple_of(25)
                && let Ok(fx) = effects::require()
            {
                fx.play_sound(
                    world,
                    view.position,
                    "alexsmobs:tarantula_hawk_wing",
                    effects::SOUND_NEUTRAL,
                    1.,
                    1.,
                );
            }
            set_counter(mob, HAWK_FLIGHT, flying.saturating_add(1));
        }
    }
    mobs.set_no_gravity(mob, flying > 0);
    if let Ok(presentation) = mobs::require_presentation() {
        let pose = if pet(mob).is_some_and(|p| p.command == 2) {
            "sit"
        } else if let Some(burial) = read_bytes(mob, HAWK_BURY).and_then(|b| HawkBurial::decode(&b))
        {
            if burial.ticks == 0 { "drag" } else { "dig" }
        } else if read_bytes(mob, HAWK_ATTACK).is_some_and(|b| {
            let state = AttackState::decode(&b);
            state.victim.is_some() && state.started != 0 && state.last_damage_tick == 0
        }) {
            "sting"
        } else if flying > 0 {
            "fly"
        } else {
            ""
        };
        let baby = mobs.age(mob).is_some_and(|age| age < 0);
        let nether = counter(mob, HAWK_NETHER) == 2;
        let angry = !baby
            && pet(mob).is_none()
            && mob_ai::require()
                .ok()
                .and_then(|ai| ai.target(mob))
                .is_some_and(|id| {
                    entities::require().is_ok_and(|es| {
                        es.with_entity(world, id, |target| target.as_player().is_some())
                            == Some(true)
                    })
                });
        let variant = match (baby, nether, angry) {
            (true, _, _) => "baby",
            (_, true, true) => "nether_angry",
            (_, true, false) => "nether",
            (_, false, true) => "angry",
            _ => "",
        };
        presentation.set(world, mob, pose, variant);
        let mut adult = mobs::MobPart::new("root");
        adult.visible = !baby;
        adult.scale = [0.9; 3];
        let mut larva = mobs::MobPart::new("baby_root");
        larva.visible = baby;
        larva.scale = [0.5; 3];
        let mut left = mobs::MobPart::new("wing_left");
        let mut right = mobs::MobPart::new("wing_right");
        let mut body = mobs::MobPart::new("body");
        if flying > 0 {
            let angle = (age as f32 * 1.75).cos() * 0.6 + 0.1;
            left.rotation = [0., 35_f32.to_radians(), -angle];
            right.rotation = [0., -35_f32.to_radians(), angle];
            body.translation = [0., -3., -2.];
        } else {
            let angle = 20_f32.to_radians();
            left.rotation = [angle, -angle, angle];
            right.rotation = [angle, angle, -angle];
        }
        presentation.set_parts(world, mob, &[adult, larva, left, right, body]);
    }
}

// EntityTarantulaHawk.AIWalkIdle chooses between ground and air destinations.
// Store the chosen destination so the controller does not select a new one every tick.
fn hawk_roam(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Some(view)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(HAWK_ROAM_TARGET, &[]);
        ai.stop(mob);
        hawk_land(mob);
        return false;
    }
    if pet(mob).is_some_and(|p| p.command != 0)
        || ai.target(mob).is_some()
        || mob.vehicle().is_some()
        || !mobs.passengers(mob).is_empty()
    {
        return false;
    }
    let flight = counter(mob, HAWK_FLIGHT);
    if phase == goal_phase::CAN_START {
        if flight == 0 && super::random(30) != 0 {
            return false;
        }
        let adult = mobs.age(mob).is_some_and(|age| age >= 0);
        let wet = mob.water_contact().is_some_and(|(water, _, _)| water);
        let fly = adult
            && (wet
                || if view.on_ground {
                    super::random(2) == 0
                } else {
                    super::random(5) != 0 && flight < 200
                });
        let radius = if fly {
            9.45 + super::random(24) as f64
        } else {
            2. + super::random(9) as f64
        };
        let angle = super::random(360) as f64 * std::f64::consts::PI / 180.;
        let x = (view.position[0] + radius * angle.sin()).floor() as i32;
        let z = (view.position[2] + radius * angle.cos()).floor() as i32;
        let Some(ground) = world.surface_height(
            x,
            z,
            moddedmc_api::abi::heightmap::MOTION_BLOCKING_NO_LEAVES,
        ) else {
            return false;
        };
        let height = if fly && (flight < 50 || wet) {
            ground + 1 + super::random(16) as i32
        } else {
            ground
        };
        let at = [f64::from(x) + 0.5, f64::from(height), f64::from(z) + 0.5];
        if fly {
            let mut eye = view.position;
            eye[1] += mob.eye_height().unwrap_or(0.8);
            if !world
                .raycast(eye, at, Some(mob.id()))
                .is_some_and(|(block, _)| block.is_none())
            {
                return false;
            }
        }
        let mut bytes = vec![u8::from(fly)];
        for coordinate in at {
            bytes.extend_from_slice(&coordinate.to_le_bytes());
        }
        return write_bytes(mob, HAWK_ROAM_TARGET, &bytes);
    }
    let Some(bytes) = read_bytes(mob, HAWK_ROAM_TARGET).filter(|b| b.len() == 25) else {
        return false;
    };
    let at: [f64; 3] = std::array::from_fn(|i| {
        f64::from_le_bytes(bytes[1 + i * 8..9 + i * 8].try_into().unwrap())
    });
    let distance = (0..3)
        .map(|i| (at[i] - view.position[i]).powi(2))
        .sum::<f64>();
    if phase == goal_phase::CONTINUE {
        return distance > 2. && mob.horizontal_collision() != Some(true);
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        if bytes[0] != 0 {
            hawk_fly(mob, at, 1.);
        } else {
            hawk_land(mob);
            ai.walk_to(mob, at, 1.);
        }
    }
    false
}

fn hawk_flee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(es), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(HAWK_FEAR, &[]);
        ai.stop(mob);
        hawk_land(mob);
        return false;
    }
    if pet(mob).is_some_and(|p| p.command == 2) {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if super::random(150) != 0 {
            return false;
        }
        let min = [
            view.position[0] - 15.,
            view.position[1] - 32.,
            view.position[2] - 15.,
        ];
        let max = [
            view.position[0] + 15.,
            view.position[1] + 32.,
            view.position[2] + 15.,
        ];
        let mut nearest = None;
        let mut distance = f64::INFINITY;
        for id in es.entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ) {
            es.with_entity(world, id, |other| {
                if mobs.kind(other) == Some(super::desert::ROADRUNNER)
                    && other.flags() & entities::ENTITY_ALIVE != 0
                    && let (Some(other), Some(uuid)) = (other.view(), mobs.uuid(other))
                {
                    let d = (0..3)
                        .map(|i| (view.position[i] - other.position[i]).powi(2))
                        .sum::<f64>();
                    if d < distance {
                        distance = d;
                        nearest = Some(uuid);
                    }
                }
            });
        }
        return nearest.is_some_and(|uuid| write_bytes(mob, HAWK_FEAR, &uuid));
    }
    let Some(uuid) = read_bytes(mob, HAWK_FEAR).and_then(|b| <[u8; 16]>::try_from(b).ok()) else {
        return false;
    };
    let Some(id) = mobs.by_uuid(world, &uuid) else {
        return false;
    };
    es.with_entity(world, id, |other| {
        let Some(other_view) = other.view() else {
            return false;
        };
        let dx = view.position[0] - other_view.position[0];
        let dz = view.position[2] - other_view.position[2];
        let dy = view.position[1] - other_view.position[1];
        let distance = dx * dx + dy * dy + dz * dz;
        if phase == goal_phase::CONTINUE {
            return distance < 32. * 32. && other.flags() & entities::ENTITY_ALIVE != 0;
        }
        if phase == goal_phase::TICK {
            let horizontal = dx.hypot(dz).max(0.01);
            let at = [
                view.position[0] + dx * 12. / horizontal,
                view.position[1] + 4.,
                view.position[2] + dz * 12. / horizontal,
            ];
            if mobs.age(mob).is_some_and(|age| age < 0) {
                ai.walk_to(mob, at, 1.1);
            } else {
                hawk_fly(mob, at, 1.1);
            }
        }
        false
    })
    .unwrap_or(false)
}

pub(super) fn hawk_hurt(mob: Entity<'_>, damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:cactus")
        && (!(counter(mob, HAWK_NETHER) == 2 || super::config::fireproof_tarantula_hawk())
            || !matches!(
                damage,
                "minecraft:in_fire"
                    | "minecraft:on_fire"
                    | "minecraft:lava"
                    | "minecraft:hot_floor"
            ))
}

fn hawk_melee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Ok(fx), Some(view), Some(now)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        effects::require(),
        mob.view(),
        world.game_time(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(HAWK_ATTACK, &[]);
        set_counter(mob, HAWK_BROOD, 0);
        hawk_land(mob);
        ai.stop(mob);
        return false;
    }
    if mobs.age(mob).is_some_and(|age| age < 0) || pet(mob).is_some_and(|p| p.command == 2) {
        return false;
    }
    if read_bytes(mob, HAWK_BURY)
        .and_then(|b| HawkBurial::decode(&b))
        .is_some()
    {
        return false;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    entities
        .with_entity(world, id, |target| {
            let (Some(other), Some(uuid), Some(body)) =
                (target.view(), mobs.uuid(target), target.body())
            else {
                return false;
            };
            if !valid_target(mobs, mob, target)
                || target.vehicle().is_some()
                || target.flags() & moddedmc_api::abi::ENTITY_NO_PHYSICS != 0
                || pet(mob).is_some_and(|p| mobs.uuid(target) == Some(p.owner))
            {
                return false;
            }
            if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
                return true;
            }
            if phase != goal_phase::TICK {
                return false;
            }
            let mut state = read_bytes(mob, HAWK_ATTACK)
                .map_or_else(AttackState::default, |b| AttackState::decode(&b));
            if state.victim != Some(uuid) {
                state = AttackState {
                    victim: Some(uuid),
                    ..Default::default()
                };
            }
            let kind = super::mob_type::logical_kind(mobs, target);
            let arthropod = super::mob_type::arthropod(kind, target);
            let distance = (0..3)
                .map(|i| (other.position[i] - view.position[i]).powi(2))
                .sum::<f64>()
                .sqrt();
            let mut eye = other.position;
            eye[1] += target.eye_height().unwrap_or(0.);
            if now < state.next_bite {
                let angle = now as f64 * 2_f64.to_radians();
                hawk_fly(
                    mob,
                    [
                        eye[0] + 10. * angle.sin(),
                        eye[1] + 4.,
                        eye[2] + 10. * angle.cos(),
                    ],
                    1.,
                );
            } else if let Some(effect) =
                fx.effect_instance(target, HAWK_STING).filter(|_| arthropod)
                && (pet(mob).is_none() || effect.amplifier > 0 && counter(mob, HAWK_BROOD) != 0)
                && let Some(sand) = hawk_sand_near(world, mob, other.position)
            {
                if view.on_ground {
                    hawk_land(mob);
                    ai.walk_to(mob, other.position, 1.);
                } else {
                    hawk_fly(mob, other.position, 1.);
                }
                if distance < body.max[0] - body.min[0] + 1.5 {
                    hawk_land(mob);
                    if target.start_riding(mob.id(), true) {
                        mobs.set_seat_offset(
                            mob,
                            0,
                            [0., 0., -(1. + (body.max[0] - body.min[0]) * 0.5)],
                        );
                        let burial = HawkBurial {
                            victim: uuid,
                            sand,
                            stage: other.position,
                            ticks: 0,
                        };
                        if !write_bytes(mob, HAWK_BURY, &burial.encode()) {
                            target.stop_riding();
                        }
                    }
                }
            } else if fx
                .effect_instance(target, HAWK_STING)
                .is_some_and(|effect| arthropod && effect.amplifier > 0)
            {
                // The release does not sting a victim already carrying offspring.
            } else {
                if distance < 10. && view.on_ground {
                    hawk_land(mob);
                    ai.walk_to(mob, other.position, 1.);
                } else {
                    hawk_fly(mob, eye, 1.);
                }
                ai.look_at(mob, eye);
                if distance < body.max[0] - body.min[0] + 2.5 {
                    if state.started == 0 || state.last_damage_tick != 0 {
                        state.started = now.max(1);
                        state.last_damage_tick = 0;
                    } else if now.saturating_sub(state.started) >= 5 {
                        let damage =
                            mob.attribute_value("minecraft:attack_damage").unwrap_or(5.) as f32;
                        ai.attack(world, mob, id, damage);
                        let brood = counter(mob, HAWK_BROOD) != 0;
                        if brood && mobs.health(target).is_some_and(|(hp, _)| hp <= 1.) {
                            mobs.heal(target, 5.);
                        }
                        target.add_effect(
                            HAWK_STING,
                            hawk_sting_duration(arthropod),
                            u8::from(brood),
                            false,
                            true,
                        );
                        state.next_bite = now
                            + if arthropod {
                                200 + super::random(200) as i64
                            } else {
                                10 + super::random(20) as i64
                            };
                        state.last_damage_tick = now.max(1);
                    }
                } else {
                    state.started = 0;
                }
            }
            write_bytes(mob, HAWK_ATTACK, &state.encode());
            false
        })
        .unwrap_or(false)
}
pub const ANACONDA_PLAYER: u64 = 5017;

fn toad_immune(damage: &str) -> bool {
    matches!(
        damage,
        "minecraft:fall"
            | "minecraft:drown"
            | "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
    )
}

pub(super) fn toad_hurt(mob: Entity<'_>, damage: &str) -> bool {
    if toad_immune(damage) {
        return false;
    }
    if let Some(mut state) = pet(mob)
        && state.command == 2
    {
        state.command = 0;
        state.save(mob);
    }
    true
}

fn spit_interval() -> u32 {
    24000 + super::random(12000) as u32
}

fn advance_spit_timer(
    remaining: u32,
    attempt: impl FnOnce() -> bool,
    reset: impl FnOnce() -> u32,
) -> u32 {
    if remaining <= 1 {
        // EntityKomodoDragon resets the timer even if spawnAtLocation fails.
        let _ = attempt();
        reset()
    } else {
        remaining - 1
    }
}

// Count only ticks spent loaded and adult, like EntityKomodoDragon.tick.
fn spit_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Some(view)) = (mobs::require(), mob.view()) else {
        return;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 || mobs.age(mob).is_none_or(|age| age < 0) {
        return;
    }
    let saved = mobs.state(mob).unwrap_or_default();
    // Accept the previous goal-based timer's prefix when loading older saves.
    let remaining = saved
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .map_or_else(spit_interval, u32::from_le_bytes);
    let remaining = advance_spit_timer(
        remaining,
        || {
            let stack = super::MobNbt::from([
                (
                    "id".into(),
                    fastnbt::Value::String("alexsmobs:komodo_spit".into()),
                ),
                ("count".into(), fastnbt::Value::Int(1)),
            ]);
            match (moddedmc_api::stacks::require(), fastnbt::to_bytes(&stack)) {
                (Ok(api), Ok(bytes)) => api.spawn(world, view.position, [0.; 3], &bytes).is_some(),
                _ => false,
            }
        },
        spit_interval,
    );
    mobs.set_state(mob, &remaining.to_le_bytes());
}

// Target identity is persisted with the timer so a reused runtime ID cannot
// inherit a constriction or an unfinished targeting decision.
#[derive(Clone, Copy, Default)]
struct AttackState {
    victim: Option<[u8; 16]>,
    started: i64,
    next_bite: i64,
    last_damage_tick: i64,
}

impl AttackState {
    fn decode(bytes: &[u8]) -> Self {
        if bytes.len() != 41 || bytes[0] > 1 {
            return Self::default();
        }
        Self {
            victim: (bytes[0] == 1).then(|| bytes[1..17].try_into().unwrap()),
            started: i64::from_le_bytes(bytes[17..25].try_into().unwrap()),
            next_bite: i64::from_le_bytes(bytes[25..33].try_into().unwrap()),
            last_damage_tick: i64::from_le_bytes(bytes[33..41].try_into().unwrap()),
        }
    }

    fn encode(self) -> [u8; 41] {
        let mut bytes = [0; 41];
        if let Some(victim) = self.victim {
            bytes[0] = 1;
            bytes[1..17].copy_from_slice(&victim);
        }
        bytes[17..25].copy_from_slice(&self.started.to_le_bytes());
        bytes[25..33].copy_from_slice(&self.next_bite.to_le_bytes());
        bytes[33..41].copy_from_slice(&self.last_damage_tick.to_le_bytes());
        bytes
    }

    fn clear(&mut self) {
        self.victim = None;
        self.started = 0;
        self.last_damage_tick = 0;
    }
}

fn constriction_damage(max_health: f32) -> f32 {
    (0.25 * max_health.clamp(4., 50.)).max(4.)
}

fn constriction_due(state: &AttackState, now: i64) -> bool {
    let elapsed = now.saturating_sub(state.started);
    elapsed >= 40 && elapsed % 20 == 0 && state.last_damage_tick != now
}

fn anaconda_hunts_players(age: Option<i32>, passive: u32, in_love: bool, peaceful: bool) -> bool {
    age.is_some_and(|age| age >= 0) && passive == 0 && !in_love && !peaceful
}

fn motion(entity: Entity<'_>, motion: [f64; 3]) {
    entity.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn valid_target(mobs: mobs::Mobs, mob: Entity<'_>, target: Entity<'_>) -> bool {
    target.is_attackable() == Some(true)
        && !matches!(mobs.game_mode(target), Some(1 | 3))
        && !mobs.allied(mob, target)
        && (mobs.kind(mob) != Some(ANACONDA)
            || target.registry_id() != "minecraft:player"
            || counter(mob, PASSIVE) == 0
            || mob_ai::require()
                .ok()
                .and_then(|ai| ai.last_hurt_by(mob))
                .is_some_and(|(id, _)| id == target.id()))
        && pet(mob).is_none_or(|owner| {
            mobs.uuid(target) != Some(owner.owner)
                && pet(target).is_none_or(|other| other.owner != owner.owner)
                && mobs.pet_owner(target) != Some(owner.owner)
        })
}

fn read_bytes(mob: Entity<'_>, key: &str) -> Option<Vec<u8>> {
    let data: super::MobNbt = fastnbt::from_bytes(&mob.data(key)?).ok()?;
    match data.get("Bytes")? {
        fastnbt::Value::ByteArray(bytes) => Some(bytes.iter().map(|b| *b as u8).collect()),
        _ => None,
    }
}

fn write_bytes(mob: Entity<'_>, key: &str, bytes: &[u8]) -> bool {
    let data = super::MobNbt::from([(
        "Bytes".into(),
        fastnbt::Value::ByteArray(fastnbt::ByteArray::new(
            bytes.iter().map(|b| *b as i8).collect(),
        )),
    )]);
    fastnbt::to_bytes(&data).is_ok_and(|nbt| mob.set_data(key, &nbt))
}

const PET: &str = "alexsmobs:pack5_pet";
const KOMODO_RIDER_SPEED: &str = "alexsmobs:komodo_rider_speed";
const BREED: &str = "alexsmobs:komodo_breed";
const KOMODO_RIDER_BITE: &str = "alexsmobs:komodo_rider_bite";
const PASSIVE: &str = "alexsmobs:anaconda_passive";

fn counter(mob: Entity<'_>, key: &str) -> u32 {
    read_bytes(mob, key)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map_or(0, u32::from_le_bytes)
}

fn set_counter(mob: Entity<'_>, key: &str, count: u32) -> bool {
    write_bytes(mob, key, &count.to_le_bytes())
}

pub(super) fn fed_baby_age(age: i32) -> i32 {
    // Animal.mobInteract converts the remaining age to whole seconds, takes
    // ten percent, then converts that integer back to ticks.
    age.saturating_add((age.saturating_neg() / 20 / 10) * 20)
        .min(0)
}

fn use_anaconda(
    click: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    item: &str,
) -> UseResult {
    let (Ok(mobs), Ok(tags), Ok(ai)) = (mobs::require(), tags::require(), mob_ai::require()) else {
        return UseResult::Fail;
    };
    if !tags.contains("item", crate::release_diets::food::ANACONDA, item) {
        // Suppress the ocelot carrier's unrelated fish/trust interaction.
        return UseResult::Consume;
    }
    if !set_counter(mob, PASSIVE, 3600 + super::random(3600) as u32) {
        return UseResult::Fail;
    }
    ai.set_target(click.world, mob, None);
    ai.stop(mob);
    if mobs.feed_breeding(mob, player, &mut click.stack) {
        UseResult::Success
    } else {
        UseResult::Consume
    }
}

#[derive(Clone, Copy)]
struct Pet {
    owner: [u8; 16],
    command: u8,
    saddled: bool,
}

impl Pet {
    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 18 || bytes[16] > 2 || bytes[17] > 1 {
            return None;
        }
        Some(Self {
            owner: bytes[..16].try_into().ok()?,
            command: bytes[16],
            saddled: bytes[17] != 0,
        })
    }

    fn save(self, mob: Entity<'_>) -> bool {
        let mut bytes = [0; 18];
        bytes[..16].copy_from_slice(&self.owner);
        bytes[16] = self.command;
        bytes[17] = u8::from(self.saddled);
        if !write_bytes(mob, PET, &bytes) {
            return false;
        }
        if let Ok(mobs) = mobs::require() {
            mobs.update_native_pet(mob, self.owner, self.command == 2);
        }
        true
    }
}

fn pet(mob: Entity<'_>) -> Option<Pet> {
    Pet::decode(&read_bytes(mob, PET)?)
}

pub(crate) fn is_tamed(mob: Entity<'_>) -> bool {
    pet(mob).is_some()
}

pub(super) fn drop_komodo_saddle(world: World<'_>, mob: Entity<'_>) -> bool {
    let stack = super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:saddle".into()),
        ),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    let (Ok(stacks), Ok(bytes), Some(view)) = (
        moddedmc_api::stacks::require(),
        fastnbt::to_bytes(&stack),
        mob.view(),
    ) else {
        return false;
    };
    stacks
        .spawn(world, view.position, [0.; 3], &bytes)
        .is_some()
}

pub(super) fn komodo_death(world: World<'_>, mob: Entity<'_>) {
    if mobs::require().is_ok_and(|mobs| mobs.kind(mob) == Some(super::pack6a::ENDERGRADE)) {
        super::pack6a::endergrade_death(world, mob);
        return;
    }
    if let Some(mut state) = pet(mob).filter(|state| state.saddled) {
        state.saddled = false;
        if state.save(mob) && !drop_komodo_saddle(world, mob) {
            state.saddled = true;
            state.save(mob);
        }
    }
}

fn komodo_rider(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Ok(entities), Ok(modifiers)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mobs::require_attribute_modifiers(),
    ) else {
        return;
    };
    let state = pet(mob);
    publish_komodo_rig(world, mob, state);
    let Some(state) = state else { return };
    mobs.update_native_pet(mob, state.owner, state.command == 2);
    let has_modifier = mob.opaque_data(KOMODO_RIDER_SPEED).is_some();
    let rider = mobs.passengers(mob).first().copied().filter(|&id| {
        entities.with_entity(world, id, |player| {
            player.as_player().is_some() && mobs.uuid(player) == Some(state.owner)
        }) == Some(true)
    });
    let speed = "minecraft:movement_speed";
    if rider.is_none() {
        if has_modifier {
            modifiers.remove(mob, speed, KOMODO_RIDER_SPEED);
            ai.set_sprinting(mob, false);
            mob.set_opaque_data(KOMODO_RIDER_SPEED, &[]);
        }
        return;
    }
    if (!has_modifier || mob.age() == Some(1))
        && modifiers.set(
            mob,
            speed,
            KOMODO_RIDER_SPEED,
            1.,
            mobs::AttributeOperation::AddMultipliedTotal,
            false,
        )
    {
        mob.set_opaque_data(KOMODO_RIDER_SPEED, &[1]);
    }
    let (Some(rider), Some(now), Some(view), Some(body)) =
        (rider, world.game_time(), mob.view(), mob.body())
    else {
        return;
    };
    if let Some([strafe, _, forward]) =
        super::pack3_elephant::rider_movement(world, mob, state.owner, true)
        && (strafe != 0. || forward != 0.)
        && let Some(heading) = mob.view()
    {
        // With the navigator stopped the carrier's move control leaves its speed at zero.
        // Apply the same forward and strafe inputs using the released ridden attribute speed.
        let (sin, cos) = f64::from(heading.yaw).to_radians().sin_cos();
        let ridden_speed = mob.attribute_value(speed).unwrap_or(0.46);
        mob.change(&entities::EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                (strafe * cos - forward * sin) * ridden_speed,
                view.motion[1],
                (forward * cos + strafe * sin) * ridden_speed,
            ],
            ..Default::default()
        });
    }
    let until = mob
        .opaque_data(KOMODO_RIDER_BITE)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(0, i64::from_le_bytes);
    if now < until {
        return;
    }
    let victim = entities
        .with_entity(world, rider, |rider| {
            mobs.last_hurt_mob(rider).map(|(target, _)| target)
        })
        .flatten();
    if let Some(victim) = victim
        && entities.with_entity(world, victim, |target| {
            target.id() != mob.id()
                && !mobs.allied(mob, target)
                && mobs.uuid(target) != Some(state.owner)
                && mobs.pet_owner(target) != Some(state.owner)
                && pet(target).is_none_or(|other| other.owner != state.owner)
                && target.is_attackable() == Some(true)
                && target.view().is_some_and(|v| {
                    super::pack2_items::distance(view.position, v.position)
                        < body.max[0] - body.min[0] + 3.
                })
        }) == Some(true)
    {
        let damage = mob.attribute_value("minecraft:attack_damage").unwrap_or(4.) as f32;
        if ai.attack(world, mob, victim, damage) {
            entities.with_entity(world, victim, |target| komodo_poison(world, target));
        }
        mob.set_opaque_data(KOMODO_RIDER_BITE, &(now + 20).to_le_bytes());
    }
}

pub(super) fn komodo_poison(world: World<'_>, victim: Entity<'_>) {
    let duration = match world.difficulty() {
        Some(content::Difficulty::Hard) => 400,
        Some(content::Difficulty::Normal) => 200,
        _ => 100,
    };
    victim.add_effect("minecraft:poison", duration, 0, false, true);
}

fn komodo_tames(count: u32, roll: u64) -> bool {
    u64::from(count) > 58 + roll
}

fn hawk_tames(feedings: u32, roll: u64) -> bool {
    feedings > 25 || (feedings >= 15 && roll == 0)
}

const HAWK_FEEDINGS: &str = "alexsmobs:hawk_feedings";

fn hawk_feed_feedback(world: World<'_>, mob: Entity<'_>) {
    if let (Ok(fx), Some(view)) = (effects::require(), mob.view()) {
        fx.emit_game_event(world, "minecraft:eat", view.position, Some(mob.id()));
        fx.play_sound(
            world,
            view.position,
            "minecraft:entity.strider.eat",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
}

fn use_toad_or_hawk(
    click: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    uuid: [u8; 16],
    item: &str,
    kind: &str,
) -> UseResult {
    let (Ok(mobs), Ok(tags), Ok(ai)) = (mobs::require(), tags::require(), mob_ai::require()) else {
        return UseResult::Fail;
    };
    let (tame, food, breed) = if kind == TOAD {
        (
            "alexsmobs:warped_toad_tameables",
            "alexsmobs:warped_toad_foodstuffs",
            "alexsmobs:warped_toad_breedables",
        )
    } else {
        (
            "alexsmobs:tarantula_hawk_tameables",
            "alexsmobs:tarantula_hawk_foodstuffs",
            "alexsmobs:tarantula_hawk_breedables",
        )
    };
    let state = pet(mob);
    if state.is_none() && tags.contains("item", tame, item) {
        let success = if kind == TOAD {
            super::random(3) == 0
        } else {
            let feedings = counter(mob, HAWK_FEEDINGS).saturating_add(1);
            if !set_counter(mob, HAWK_FEEDINGS, feedings) {
                return UseResult::Fail;
            }
            hawk_tames(feedings, super::random(6))
        };
        if success {
            if !(Pet {
                owner: uuid,
                command: 0,
                saddled: false,
            })
            .save(mob)
            {
                return UseResult::Fail;
            }
            mobs.make_persistent(mob);
            ai.set_target(click.world, mob, None);
            ai.stop(mob);
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        if success {
            let advancement = if kind == TOAD {
                "alexsmobs:alexsmobs/tame_warped_toad"
            } else {
                "alexsmobs:alexsmobs/tame_tarantula_hawk"
            };
            mobs.award_advancement(player, advancement, "tame");
        }
        mobs.tame_effect(click.world, mob, success);
        if kind == HAWK {
            hawk_feed_feedback(click.world, mob);
        }
        return UseResult::Success;
    }
    let Some(mut state) = state else {
        return UseResult::Consume;
    };
    if tags.contains("item", breed, item) {
        if kind == TOAD {
            return if mobs.feed_breeding(mob, player, &mut click.stack) {
                UseResult::Success
            } else {
                UseResult::Consume
            };
        }
        let fed = match mobs.age(mob) {
            Some(age) if age < 0 => mobs.set_age(mob, fed_baby_age(age)),
            Some(0) if mobs.is_in_love(mob) == Some(false) => mobs.set_love_ticks(mob, 600),
            _ => false,
        };
        if fed {
            if !click.creative {
                click.stack.shrink(1);
            }
            return UseResult::Success;
        }
        return UseResult::Consume;
    }
    if tags.contains("item", food, item) {
        if mobs.health(mob).is_some_and(|(health, max)| health < max) && mobs.heal(mob, 5.) {
            if !click.creative {
                click.stack.shrink(1);
            }
            if kind == HAWK {
                hawk_feed_feedback(click.world, mob);
            }
            return UseResult::Success;
        }
        return UseResult::Consume;
    }
    if state.owner != uuid || (kind == HAWK && click.sneaking) {
        // Hawk sneak-use transfers a real equipment stack; don't cycle commands.
        return UseResult::Consume;
    }
    state.command = (state.command + 1) % 3;
    if !state.save(mob) {
        return UseResult::Fail;
    }
    if state.command == 2 {
        ai.stop(mob);
        ai.set_target(click.world, mob, None);
    }
    mobs.message(
        player,
        ["Roam", "Follow", "Sit"][usize::from(state.command)],
        true,
    );
    UseResult::Success
}

pub(super) fn use_pet(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(tags), Ok(ai)) = (
        click.mob,
        click.player,
        mobs::require(),
        tags::require(),
        mob_ai::require(),
    ) else {
        return UseResult::Pass;
    };
    let Some(uuid) = mobs.uuid(player) else {
        return UseResult::Fail;
    };
    let stack = click
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<super::MobNbt>(&b).ok());
    let item = stack
        .as_ref()
        .and_then(|nbt| match nbt.get("id") {
            Some(fastnbt::Value::String(id)) => Some(id.as_str()),
            _ => None,
        })
        .unwrap_or("");
    match mobs.kind(mob) {
        Some(super::pack6a::ENDERGRADE) => {
            return super::pack6a::use_endergrade(click, mob, player, item);
        }
        Some(ANACONDA) => return use_anaconda(click, mob, player, item),
        Some(kind @ (TOAD | HAWK)) => {
            return use_toad_or_hawk(click, mob, player, uuid, item, kind);
        }
        Some(KOMODO) => {}
        _ => return UseResult::Pass,
    }
    let state = pet(mob);
    // EntityKomodoDragon.mobInteract calls Animal first. Any player can feed
    // a tamed dragon, including a juvenile. Only the fallback requires its owner.
    let breed =
        state.is_some() && tags.contains("item", "alexsmobs:komodo_dragon_breedables", item);
    if breed && mobs.feed_breeding(mob, player, &mut click.stack) {
        return UseResult::Success;
    }
    if tags.contains("item", "alexsmobs:komodo_dragon_tameables", item) {
        if state.is_none() {
            let count = click.stack.count();
            let success = komodo_tames(count, super::random(16));
            if success {
                let owner = Pet {
                    owner: uuid,
                    command: 0,
                    saddled: false,
                };
                if !owner.save(mob) {
                    return UseResult::Fail;
                }
                mobs.make_persistent(mob);
                ai.stop(mob);
                ai.set_target(click.world, mob, None);
            }
            // The release consumes the entire offered stack, even on failure.
            click.stack.shrink(count);
            mobs.tame_effect(click.world, mob, success);
            return UseResult::Success;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        mobs.heal(mob, 10.);
        return UseResult::Success;
    }
    let Some(mut state) = state.filter(|owner| owner.owner == uuid) else {
        // Prevent the provisional wolf's unrelated feeding/taming interaction.
        return UseResult::Consume;
    };
    if breed {
        if !mobs.set_love_ticks(mob, 600) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    if item == "minecraft:saddle" && !state.saddled {
        state.saddled = true;
        if !state.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    if state.saddled && item == "minecraft:shears" {
        state.saddled = false;
        if !state.save(mob) {
            return UseResult::Fail;
        }
        if !drop_komodo_saddle(click.world, mob) {
            state.saddled = true;
            state.save(mob);
            return UseResult::Fail;
        }
        return UseResult::Success;
    }
    if state.saddled && !click.sneaking && mobs.age(mob).is_some_and(|age| age >= 0) {
        if let Some(body) = mob.body() {
            mobs.set_seat_offset(mob, 0, [0., body.max[1] - body.min[1] - 0.2, 0.]);
        }
        return if player.start_riding(mob.id(), false) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    state.command = (state.command + 1) % 3;
    if !state.save(mob) {
        return UseResult::Fail;
    }
    mobs.message(
        player,
        ["Roam", "Follow", "Sit"][usize::from(state.command)],
        true,
    );
    UseResult::Success
}

pub(super) fn breed(phase: u32, world: World<'_>, mob: Entity<'_>, kind: &str) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(view), Some(now)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
        world.game_time(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(BREED, &[]);
        ai.stop(mob);
        return false;
    }
    if pet(mob).is_some_and(|p| p.command == 2)
        || mobs.is_in_love(mob) != Some(true)
        || mobs.age(mob) != Some(0)
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        let mut partner = None;
        let mut nearest = 64.;
        for id in entities.entities_matching(
            world,
            view.position.map(|x| x - 8.),
            view.position.map(|x| x + 8.),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ) {
            entities.with_entity(world, id, |other| {
                if mobs.kind(other) != Some(kind)
                    || mobs.is_in_love(other) != Some(true)
                    || mobs.age(other) != Some(0)
                {
                    return;
                }
                if let (Some(other_view), Some(uuid)) = (other.view(), mobs.uuid(other)) {
                    let distance = view
                        .position
                        .into_iter()
                        .zip(other_view.position)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>();
                    if distance < nearest {
                        nearest = distance;
                        partner = Some(uuid);
                    }
                }
            });
        }
        if partner.is_none() && kind != KOMODO {
            return false;
        }
        let state = AttackState {
            victim: partner,
            started: now,
            ..Default::default()
        };
        return write_bytes(mob, BREED, &state.encode());
    }
    let Some(state) = read_bytes(mob, BREED).map(|b| AttackState::decode(&b)) else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return now.saturating_sub(state.started) <= 60;
    }
    if phase != goal_phase::TICK {
        return false;
    }
    let ready = now.saturating_sub(state.started) >= 59;
    if let Some(uuid) = state.victim {
        let Some(id) = mobs.by_uuid(world, &uuid) else {
            return false;
        };
        let partner_ready = entities
            .with_entity(world, id, |partner| {
                if mobs.kind(partner) != Some(kind)
                    || mobs.is_in_love(partner) != Some(true)
                    || mobs.age(partner) != Some(0)
                {
                    return false;
                }
                let Some(other) = partner.view() else {
                    return false;
                };
                ai.look_at(mob, other.position);
                if kind == super::pack6a::ENDERGRADE {
                    super::pack6a::endergrade_fly_toward(mob, view, other.position, true);
                } else {
                    ai.walk_to(mob, other.position, 1.);
                }
                let near = view
                    .position
                    .into_iter()
                    .zip(other.position)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    < 9.;
                ready && near && mobs.set_love_ticks(partner, 0) && mobs.set_age(partner, 6000)
            })
            .unwrap_or(false);
        if !partner_ready {
            return false;
        }
    } else {
        ai.stop(mob);
        if !ready {
            return false;
        }
    }
    if !mobs.set_love_ticks(mob, 0) || !mobs.set_age(mob, 6000) {
        return false;
    }
    if kind == HAWK {
        set_counter(mob, HAWK_BROOD, 1);
        mobs.tame_effect(world, mob, true);
        return false;
    }
    let offspring = if kind == KOMODO {
        2 + super::random(2)
    } else {
        1
    };
    for _ in 0..offspring {
        if let Some(id) = mobs.spawn(world, kind, view.position) {
            entities.with_entity(world, id, |baby| mobs.set_age(baby, -24000));
            if kind == ANACONDA {
                entities.with_entity(world, id, |baby| {
                    super::worm_parts::serpent_rigs::inherit(mob, baby);
                });
            }
        }
    }
    false
}

fn pet_order(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(state), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        pet(mob),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == HAWK_FOLLOW {
            hawk_land(mob);
        }
        return false;
    }
    if !mobs.passengers(mob).is_empty() {
        return false;
    }
    if matches!(key, KOMODO_SIT | TOAD_SIT | HAWK_SIT) {
        if phase == goal_phase::TICK {
            ai.stop(mob);
        }
        return state.command == 2;
    }
    if state.command != 1 || (key == HAWK_FOLLOW && ai.target(mob).is_some()) {
        return false;
    }
    let Some(id) = mobs.by_uuid(world, &state.owner) else {
        return false;
    };
    entities
        .with_entity(world, id, |owner| {
            let Some(other) = owner.view() else {
                return false;
            };
            if mobs.game_mode(owner) == Some(3) {
                return false;
            }
            let distance = view
                .position
                .into_iter()
                .zip(other.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>();
            let (start, stop, speed) = match key {
                TOAD_FOLLOW => (16., 4., 1.3),
                HAWK_FOLLOW => (100., 4., 1.),
                _ => (36., 9., 1.2),
            };
            match phase {
                goal_phase::CAN_START => distance >= start,
                goal_phase::CONTINUE => distance > stop,
                goal_phase::TICK => {
                    ai.look_at(mob, other.position);
                    if key == HAWK_FOLLOW && distance > 25. {
                        let mut at = other.position;
                        at[1] += owner.body().map_or(1.8, |body| body.max[1] - body.min[1]);
                        hawk_fly(mob, at, speed);
                    } else {
                        hawk_land_if_follow(key, mob);
                        ai.walk_to(mob, other.position, speed);
                    }
                    false
                }
                _ => false,
            }
        })
        .unwrap_or(false)
}

fn hawk_land_if_follow(key: u64, mob: Entity<'_>) {
    if key == HAWK_FOLLOW {
        hawk_land(mob);
    }
}

fn toad_leap(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(view), Some(eye)) = (mob_ai::require(), mob.view(), mob.eye_height()) else {
        return false;
    };
    const LEAP: &str = "alexsmobs:toad_leap";
    if phase == goal_phase::STOP {
        mob.set_data(LEAP, &[]);
        return false;
    }
    if phase == goal_phase::START {
        if let Some(bytes) = read_bytes(mob, LEAP).filter(|b| b.len() == 16) {
            let dx = f64::from_le_bytes(bytes[..8].try_into().unwrap());
            let dz = f64::from_le_bytes(bytes[8..].try_into().unwrap());
            motion(mob, [dx, 0.6, dz]);
            let yaw = (-dx.atan2(dz)).to_degrees() as f32;
            mob.change(&EntityChange {
                mask: entities::SET_YAW | entities::SET_HEAD_YAW | entities::SET_BODY_YAW,
                yaw,
                head_yaw: yaw,
                body_yaw: yaw,
                ..Default::default()
            });
        }
        mob.set_data(LEAP, &[]);
        return false;
    }
    if phase != goal_phase::CAN_START
        || !view.on_ground
        || ai.navigating(mob)
        || pet(mob).is_some_and(|p| p.command == 2)
        || super::random(50) != 0
    {
        return false;
    }
    let from = [view.position[0], view.position[1] + eye, view.position[2]];
    let origin = view.position.map(|n| n.floor() as i32);
    for _ in 0..10 {
        let d = std::array::from_fn::<_, 3, _>(|_| super::random(15) as i32 - 7);
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= 49 {
            continue;
        }
        let pos = Pos {
            x: origin[0] + d[0],
            y: origin[1] + d[1],
            z: origin[2] + d[2],
        };
        if !world.face_sturdy(
            Pos {
                y: pos.y - 1,
                ..pos
            },
            1,
        ) || world.block_solid(pos) != Some(false)
        {
            continue;
        }
        let to = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ];
        if !world
            .raycast(from, to, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
        {
            continue;
        }
        let dx = to[0] - view.position[0];
        let dz = to[2] - view.position[2];
        let length = dx.hypot(dz);
        if length > 1.0e-7 {
            let mut bytes = (0.9 * dx / length + view.motion[0] * 0.8)
                .to_le_bytes()
                .to_vec();
            bytes.extend_from_slice(&(0.9 * dz / length + view.motion[2] * 0.8).to_le_bytes());
            return write_bytes(mob, LEAP, &bytes);
        }
    }
    false
}

pub(super) fn strangling(mobs: mobs::Mobs, mob: Entity<'_>) -> bool {
    mobs.state(mob)
        .is_some_and(|bytes| AttackState::decode(&bytes).victim.is_some())
}

fn anaconda_combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities)) =
        (mobs::require(), mob_ai::require(), entities::require())
    else {
        return false;
    };
    let mut state = mobs
        .state(mob)
        .map_or_else(AttackState::default, |b| AttackState::decode(&b));
    if phase == goal_phase::STOP {
        ai.stop(mob);
        mobs.set_no_gravity(mob, false);
        state.clear();
        mobs.set_state(mob, &state.encode());
        return false;
    }
    let (Some(id), Some(view), Some(now)) = (ai.target(mob), mob.view(), world.game_time()) else {
        if state.victim.is_some() {
            state.clear();
            mobs.set_no_gravity(mob, false);
            mobs.set_state(mob, &state.encode());
        }
        return false;
    };
    let result = entities.with_entity(world, id, |target| {
        if !valid_target(mobs, mob, target) {
            return false;
        }
        let (Some(target_view), Some(body), Some(uuid)) =
            (target.view(), target.body(), mobs.uuid(target))
        else {
            return false;
        };
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return true;
        }
        if phase != goal_phase::TICK {
            return false;
        }
        let width = body.max[0] - body.min[0];
        let delta = std::array::from_fn::<_, 3, _>(|i| target_view.position[i] - view.position[i]);
        let distance = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
        if state.victim != Some(uuid) && state.victim.is_some() {
            state.clear();
            mobs.set_no_gravity(mob, false);
        }
        if state.victim.is_none() && now >= state.next_bite && distance < 1. + width {
            ai.attack(world, mob, id, 4.);
            if let Ok(fx) = effects::require() {
                fx.play_sound(world, view.position, "alexsmobs:anaconda_attack", 5, 1., 1.);
            }
            state.next_bite = now + 5 + super::random(5) as i64;
            if width <= 2.
                && mobs.kind(target) != Some(ANACONDA)
                && target.flags() & entities::ENTITY_ALIVE != 0
            {
                state.victim = Some(uuid);
                state.started = now;
            }
        }
        if state.victim.is_some() {
            ai.stop(mob);
            mob.set_pitch(0.);
            let angle = f64::from(target_view.body_yaw - 45.).to_radians();
            let radius = -0.5 * width;
            motion(
                mob,
                [
                    delta[0] + radius * (std::f64::consts::PI + angle).sin(),
                    body.max[1] - view.position[1],
                    delta[2] + radius * angle.cos(),
                ],
            );
            motion(
                target,
                [0., if target_view.on_ground { 0. } else { -0.08 }, 0.],
            );
            mob.reset_fall_distance();
            mobs.set_no_gravity(mob, true);
            if constriction_due(&state, now)
                && let Some((_, max)) = mobs.health(target)
            {
                ai.attack(world, mob, id, constriction_damage(max));
                state.last_damage_tick = now;
            }
            if target.flags() & entities::ENTITY_ALIVE == 0 {
                state.clear();
                mobs.set_no_gravity(mob, false);
            }
        } else {
            ai.walk_to(mob, target_view.position, 1.3);
        }
        mobs.set_state(mob, &state.encode());
        false
    });
    result.unwrap_or(false)
}

// The prey goal uses the release tag (including cross-mod species), without a
// visibility requirement. Player targeting waits for native difficulty/love
// and the food interaction's passive timer.
fn prey_target(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return false;
    };
    let pending_key = match key {
        ANACONDA_PREY => "alexsmobs:anaconda_prey",
        ANACONDA_PLAYER => "alexsmobs:anaconda_player",
        ANACONDA_RETALIATION => "alexsmobs:anaconda_retaliation",
        TOAD_PREY => "alexsmobs:toad_prey",
        TOAD_RETALIATION => "alexsmobs:toad_retaliation",
        HAWK_PREY => "alexsmobs:hawk_prey",
        HAWK_RETALIATION => "alexsmobs:hawk_retaliation",
        _ => return false,
    };
    let (prey_tag, chance, last_hit_key) = if matches!(key, TOAD_PREY | TOAD_RETALIATION) {
        (
            "alexsmobs:warped_toad_targets",
            50,
            "alexsmobs:toad_last_hit",
        )
    } else if matches!(key, HAWK_PREY | HAWK_RETALIATION) {
        if phase != goal_phase::STOP
            && (mobs.age(mob).is_some_and(|age| age < 0)
                || pet(mob).is_some_and(|p| p.command == 2))
        {
            return false;
        }
        ("", 15, "alexsmobs:hawk_last_hit")
    } else {
        (
            "alexsmobs:anaconda_targets",
            if key == ANACONDA_PLAYER { 55 } else { 100 },
            "alexsmobs:anaconda_last_hit",
        )
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(32.);
    if phase == goal_phase::CAN_START {
        let candidate = if matches!(key, ANACONDA_PREY | ANACONDA_PLAYER | TOAD_PREY | HAWK_PREY) {
            if key == ANACONDA_PLAYER
                && !anaconda_hunts_players(
                    mobs.age(mob),
                    counter(mob, PASSIVE),
                    mobs.is_in_love(mob).unwrap_or(false),
                    world.difficulty() == Some(content::Difficulty::Peaceful),
                )
            {
                return false;
            }
            if super::random(chance) != 0 {
                return false;
            }
            let Ok(tags) = tags::require() else {
                return false;
            };
            let mut nearest = None;
            let mut distance = range * range;
            for id in entities.entities_matching(
                world,
                view.position.map(|v| v - range),
                view.position.map(|v| v + range),
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                entities.with_entity(world, id, |target| {
                    let kind = mobs.kind(target).unwrap_or_else(|| target.registry_id());
                    let prey = if key == HAWK_PREY {
                        matches!(kind, "minecraft:spider" | "minecraft:cave_spider")
                            && ai.can_see(mob, target)
                    } else if key == ANACONDA_PLAYER {
                        target.registry_id() == "minecraft:player"
                    } else {
                        tags.contains("entity_type", prey_tag, kind)
                    };
                    if !valid_target(mobs, mob, target) || !prey {
                        return;
                    }
                    if let Some(other) = target.view() {
                        let d = view
                            .position
                            .into_iter()
                            .zip(other.position)
                            .map(|(a, b)| (a - b) * (a - b))
                            .sum::<f64>();
                        if d < distance {
                            distance = d;
                            nearest = Some(id);
                        }
                    }
                });
            }
            nearest.map(|id| (id, -1))
        } else {
            ai.last_hurt_by(mob).filter(|(_, tick)| {
                let last = read_bytes(mob, last_hit_key)
                    .and_then(|b| <[u8; 4]>::try_from(b).ok())
                    .map(i32::from_le_bytes);
                last != Some(*tick)
                    && mob
                        .age()
                        .is_some_and(|age| age.saturating_sub(*tick) <= 100)
            })
        };
        let Some((id, hit)) = candidate else {
            return false;
        };
        let Some(uuid) = entities
            .with_entity(world, id, |target| {
                valid_target(mobs, mob, target)
                    .then(|| mobs.uuid(target))
                    .flatten()
            })
            .flatten()
        else {
            return false;
        };
        let mut bytes = [0; 24];
        bytes[..4].copy_from_slice(&id.to_le_bytes());
        bytes[4..20].copy_from_slice(&uuid);
        bytes[20..].copy_from_slice(&hit.to_le_bytes());
        return write_bytes(mob, pending_key, &bytes);
    }
    let Some(bytes) = read_bytes(mob, pending_key).filter(|b| b.len() == 24) else {
        return false;
    };
    let id = i32::from_le_bytes(bytes[..4].try_into().unwrap());
    let uuid: [u8; 16] = bytes[4..20].try_into().unwrap();
    let hit = i32::from_le_bytes(bytes[20..].try_into().unwrap());
    if phase == goal_phase::STOP {
        if ai.target(mob) == Some(id) {
            ai.set_target(world, mob, None);
        }
        mob.set_data(pending_key, &[]);
        return false;
    }
    let valid = entities
        .with_entity(world, id, |target| {
            valid_target(mobs, mob, target)
                && mobs.uuid(target) == Some(uuid)
                && (!matches!(key, HAWK_PREY | HAWK_RETALIATION)
                    || !pet(mob).is_some_and(|p| p.owner == uuid))
                && target.view().is_some_and(|other| {
                    view.position
                        .into_iter()
                        .zip(other.position)
                        .map(|(a, b)| (a - b) * (a - b))
                        .sum::<f64>()
                        <= range * range
                })
        })
        .unwrap_or(false);
    if phase == goal_phase::START && valid && ai.set_target(world, mob, Some(id)) && hit >= 0 {
        write_bytes(mob, last_hit_key, &hit.to_le_bytes());
    }
    if matches!(key, TOAD_PREY | TOAD_RETALIATION)
        && valid
        && matches!(phase, goal_phase::CONTINUE | goal_phase::TICK)
    {
        return ai.set_target(world, mob, Some(id));
    }
    phase == goal_phase::CONTINUE && valid && ai.target(mob) == Some(id)
}

const TONGUE_STATE: &str = "alexsmobs:toad_tongue";

// Extension takes five ticks; retraction pulls the victim and hits once
// when the animation reaches half a unit. The UUID binds the entire attack.
fn toad_tongue(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(now), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    let saved = read_bytes(mob, TONGUE_STATE).unwrap_or_default();
    let mut state = saved
        .get(..41)
        .map_or_else(AttackState::default, AttackState::decode);
    let mut tongue_length = saved
        .get(41..49)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(1., f64::from_le_bytes);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        state.clear();
        state.next_bite = now + 20;
        write_bytes(mob, TONGUE_STATE, &state.encode());
        return false;
    }
    if !mobs.passengers(mob).is_empty() || pet(mob).is_some_and(|p| p.command == 2) {
        return false;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    entities
        .with_entity(world, id, |target| {
            if !valid_target(mobs, mob, target) {
                return false;
            }
            let (Some(other), Some(uuid), Some(eye), Some(other_eye), Some(body)) = (
                target.view(),
                mobs.uuid(target),
                mob.eye_height(),
                target.eye_height(),
                target.body(),
            ) else {
                return false;
            };
            if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
                return true;
            }
            if phase != goal_phase::TICK {
                return false;
            }
            let delta = std::array::from_fn::<_, 3, _>(|i| other.position[i] - view.position[i]);
            let distance = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
            let from = [view.position[0], view.position[1] + eye, view.position[2]];
            let to = [
                other.position[0],
                other.position[1] + other_eye,
                other.position[2],
            ];
            if state.victim.is_some_and(|victim| victim != uuid) {
                state.clear();
            }
            if state.victim.is_none()
                && now >= state.next_bite
                && distance < 8.
                && world
                    .raycast(from, to, Some(mob.id()))
                    .is_some_and(|(block, hit)| block.is_none() || hit == Some(id))
            {
                state.victim = Some(uuid);
                tongue_length = (distance + 2.).max(1.);
                state.started = now;
                state.next_bite = now + 10;
            }
            if state.victim == Some(uuid) {
                let elapsed = now.saturating_sub(state.started);
                if elapsed < 5 {
                    ai.look_at(mob, to);
                } else if elapsed <= 12 || state.last_damage_tick == 0 {
                    let progress = (4. - 0.5 * (elapsed - 5) as f64).max(0.5);
                    let radius = progress * 0.2 * 1.2 * tongue_length * 0.6;
                    let yaw = f64::from(view.body_yaw).to_radians();
                    motion(
                        target,
                        [
                            -delta[0] - radius * yaw.sin(),
                            -delta[1] + eye - (body.max[1] - body.min[1]),
                            -delta[2] + radius * yaw.cos(),
                        ],
                    );
                    if elapsed >= 12 && state.last_damage_tick == 0 {
                        let damage = if mobs.kind(target) == Some("alexsmobs:crimson_mosquito") {
                            f32::MAX
                        } else {
                            mob.attribute_value("minecraft:attack_damage").unwrap_or(2.) as f32
                        };
                        ai.attack(world, mob, id, damage);
                        state.last_damage_tick = now.max(1);
                    }
                } else {
                    state.clear();
                }
            }
            ai.walk_to(mob, other.position, 1.4);
            let mut bytes = state.encode().to_vec();
            bytes.extend_from_slice(&tongue_length.to_le_bytes());
            write_bytes(mob, TONGUE_STATE, &bytes);
            false
        })
        .unwrap_or(false)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        KOMODO_FOOD => super::dropped_food::komodo(phase, world, mob),
        TOAD_FOOD => super::dropped_food::warped_toad(phase, world, mob),
        KOMODO_BREED => breed(phase, world, mob, KOMODO),
        ANACONDA_BREED => breed(phase, world, mob, ANACONDA),
        HAWK_BREED => breed(phase, world, mob, HAWK),
        HAWK_MELEE => hawk_melee(phase, world, mob),
        HAWK_ROAM => hawk_roam(phase, world, mob),
        HAWK_FLEE => hawk_flee(phase, world, mob),
        HAWK_BURY_GOAL => hawk_bury(phase, world, mob),
        KOMODO_SIT | KOMODO_FOLLOW | TOAD_SIT | TOAD_FOLLOW | HAWK_SIT | HAWK_FOLLOW => {
            pet_order(phase, key, world, mob)
        }
        TOAD_LEAP => toad_leap(phase, world, mob),
        ANACONDA_MELEE => anaconda_combat(phase, world, mob),
        ANACONDA_PREY | ANACONDA_PLAYER | ANACONDA_RETALIATION | TOAD_PREY | TOAD_RETALIATION
        | HAWK_PREY | HAWK_RETALIATION => prey_target(phase, key, world, mob),
        TOAD_TONGUE => toad_tongue(phase, world, mob),
        _ => false,
    }
}

fn komodo_rig_keys(sitting: bool, saddled: bool, maid: bool) -> (&'static str, &'static str) {
    let pose = if sitting { "sit" } else { "" };
    // shortcut: the Companion currently selects one overlay per mob.
    let overlay = if saddled {
        "saddle"
    } else if maid {
        "maid"
    } else {
        ""
    };
    (pose, overlay)
}

fn publish_komodo_rig(world: World<'_>, mob: Entity<'_>, state: Option<Pet>) {
    let maid = mob.display_name().is_some_and(|name| {
        let lower = name.to_lowercase();
        lower.contains("maid") || lower.contains("coda")
    });
    let (pose, overlay) = komodo_rig_keys(
        state.is_some_and(|s| s.command == 2),
        state.is_some_and(|s| s.saddled),
        maid,
    );
    if let Ok(p) = mobs::require_presentation() {
        p.set(world, mob, pose, "");
    }
    if let Ok(client) = moddedmc_api::client_presentation::require() {
        client.set_mob_overlay(world, mob, overlay);
    }
}

fn publish_no_ai_komodo(world: World<'_>, mob: Entity<'_>) {
    publish_komodo_rig(world, mob, pet(mob));
}

type ReptilePublisher = for<'w, 'e> fn(World<'w>, Entity<'e>);

fn reptile_publisher(kind: &str) -> Option<ReptilePublisher> {
    match kind {
        super::pack2::CROCODILE => Some(super::crocodile::publish_no_ai_rig),
        super::alligator_snapping_turtle::KIND => {
            Some(super::alligator_snapping_turtle::publish_no_ai_rig)
        }
        KOMODO => Some(publish_no_ai_komodo),
        super::terrapin::KIND => Some(super::terrapin::publish_no_ai_rig),
        super::caiman::KIND => Some(super::caiman::publish_no_ai_rig),
        super::rain_frog::KIND => Some(super::rain_frog::publish_no_ai_rig),
        super::guster::KIND => Some(super::guster::publish_no_ai_rig),
        super::mudskipper::KIND => Some(super::mudskipper::publish_no_ai_rig),
        _ => None,
    }
}

#[test]
fn reviewed_reptile_presentation_is_species_local() {
    for kind in [
        super::pack2::CROCODILE,
        super::alligator_snapping_turtle::KIND,
        KOMODO,
        super::terrapin::KIND,
        super::caiman::KIND,
        super::rain_frog::KIND,
        super::guster::KIND,
        super::mudskipper::KIND,
    ] {
        assert!(reptile_publisher(kind).is_some());
    }
    for unrelated in [
        super::desert::RATTLESNAKE,
        super::pack6a::LOBSTER,
        super::moose::KIND,
        super::flying_fish::KIND,
        "minecraft:frog",
    ] {
        assert!(reptile_publisher(unrelated).is_none());
    }
    assert_eq!(komodo_rig_keys(false, false, false), ("", ""));
    assert_eq!(komodo_rig_keys(true, false, true), ("sit", "maid"));
    assert_eq!(komodo_rig_keys(true, true, true), ("sit", "saddle"));
}

pub(super) fn lifecycle_tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(mobs) = mobs::require() else {
        return;
    };
    let kind = mobs.kind(mob);
    if let Some(publish) = kind.and_then(reptile_publisher)
        && mobs::require_lifecycle().is_ok_and(|api| api.no_ai(mob) == Some(true))
    {
        publish(world, mob);
        return;
    }
    match kind {
        Some(kind @ (super::GAZELLE | super::desert::ROADRUNNER)) => {
            if kind == super::desert::ROADRUNNER {
                super::desert::roadrunner_tick(mob);
            }
            super::desert::present_no_ai(world, mob, mobs, kind);
        }
        Some(super::desert::RATTLESNAKE) => {
            super::desert::install_native_goals(mob, super::desert::RATTLESNAKE);
            super::desert::snake_tick(world, mob);
        }
        Some(super::jerboa::JERBOA) => super::jerboa::tick(world, mob),
        Some(ANACONDA) => {
            if mob.age() == Some(1)
                && let Ok(goals) = mob_ai::require_goal_control()
            {
                goals.remove(mob, mob_ai::native_goal_kind::WANDER, None);
                goals.remove(mob, mob_ai::native_goal_kind::SWIM, None);
            }
            super::worm_parts::ensure_anaconda(world, mob);
            super::anaconda_digestion::tick(world, mob);
            super::worm_parts::serpent_rigs::anaconda_head(world, mob);
            super::anaconda_water::tick(mob);
            let passive = counter(mob, PASSIVE);
            if passive > 0 {
                set_counter(mob, PASSIVE, passive - 1);
            }
        }
        Some(super::pack2::CROCODILE) => super::crocodile::tick(world, mob),
        Some(super::pack2::BEAR) => super::grizzly::tick(world, mob),
        Some(super::pack2::RACCOON) => super::raccoon::tick(world, mob),
        Some(super::pack2::CROW) => super::crow::tick(world, mob),
        Some(super::soul_vulture::KIND) => super::soul_vulture::tick(world, mob),
        Some(super::pack2::OCTOPUS) => super::mimic_octopus::tick(world, mob),
        Some(super::spectre::KIND) => super::spectre::tick(world, mob),
        Some(super::snow_leopard::KIND) => super::snow_leopard::tick(world, mob),
        Some(super::tiger::KIND) => super::tiger::tick(world, mob),
        Some(super::bison::KIND) => super::bison::tick(world, mob),
        Some(super::mimicube::KIND) => super::mimicube::tick(world, mob),
        Some(super::moose::KIND) => super::moose::tick(world, mob),
        Some(super::centipede::KIND) => super::centipede::tick(world, mob),
        Some(super::tusklin::KIND) => super::tusklin::tick(world, mob),
        Some(super::laviathan::KIND) => super::laviathan::tick(world, mob),
        Some(super::froststalker::KIND) => super::froststalker::tick(world, mob),
        Some(super::shoebill::KIND) => super::shoebill::tick(world, mob),
        Some(super::warped_mosco::KIND) => super::warped_mosco::tick(world, mob),
        Some(super::stradpole::KIND) => super::stradpole::tick(world, mob),
        Some(super::platypus::KIND) => super::platypus::tick(world, mob),
        Some(super::seal::KIND) => super::seal::tick(world, mob),
        Some(super::terrapin::KIND) => super::terrapin::tick(world, mob),
        Some(super::devils_hole_pupfish::KIND) => super::devils_hole_pupfish::tick(world, mob),
        Some(super::catfish::KIND) => super::catfish::tick(world, mob),
        Some(super::banana_slug::KIND) => super::banana_slug::tick(world, mob),
        Some(super::rocky_roller::KIND) => super::rocky_roller::tick(world, mob),
        Some(super::murmur::KIND | super::murmur::HEAD) => super::murmur::tick(world, mob),
        Some(super::potoo::KIND) => super::potoo::tick(world, mob),
        Some(super::rhinoceros::KIND) => super::rhinoceros::tick(world, mob),
        Some(super::farseer::KIND) => super::farseer::tick(world, mob),
        Some(super::underminer::KIND) => super::underminer::tick(world, mob),
        Some(super::cachalot_whale::KIND) => super::cachalot_whale::tick(world, mob),
        Some(super::tasmanian_devil::KIND) => super::tasmanian_devil::tick(world, mob),
        Some(super::straddler::KIND) => super::straddler::tick(world, mob),
        Some(super::dropbear::KIND) => super::dropbear::tick(world, mob),
        Some(super::enderiophage::KIND) => super::enderiophage::tick(world, mob),
        Some(super::bald_eagle::KIND) => super::bald_eagle::tick(world, mob),
        Some(super::seagull::KIND) => super::seagull::tick(world, mob),
        Some(super::toucan::KIND) => super::toucan::tick(world, mob),
        Some(super::blue_jay::KIND) => super::blue_jay::tick(world, mob),
        Some(super::anteater::KIND) => super::anteater::tick(world, mob),
        Some(super::cosmaw::KIND) => super::cosmaw::tick(world, mob),
        Some(super::gelada_monkey::KIND) => super::gelada_monkey::tick(world, mob),
        Some(super::cosmic_cod::KIND) => super::cosmic_cod::tick(world, mob),
        Some(super::flutter::KIND) => super::flutter::tick(world, mob),
        Some(super::maned_wolf::KIND) => super::maned_wolf::tick(world, mob),
        Some(super::frilled_shark::KIND) => super::frilled_shark::tick(world, mob),
        Some(super::giant_squid::KIND) => super::giant_squid::tick(world, mob),
        Some(super::caiman::KIND) => super::caiman::tick(world, mob),
        Some(super::sea_bear::KIND) => super::sea_bear::tick(world, mob),
        Some(super::skreecher::KIND) => super::skreecher::tick(world, mob),
        Some(super::sugar_glider::KIND) => super::sugar_glider::tick(world, mob),
        Some(super::skunk::KIND) => super::skunk::tick(world, mob),
        Some(super::triops::KIND) => super::triops::tick(world, mob),
        Some(super::skelewag::KIND) => super::skelewag::tick(world, mob),
        Some(super::rain_frog::KIND) => super::rain_frog::tick(world, mob),
        Some(super::comb_jelly::KIND) => super::comb_jelly::tick(world, mob),
        Some(super::blobfish::KIND) => super::blobfish::tick(world, mob),
        Some(super::pack6a::LOBSTER) => super::pack6a::lobster_tick(world, mob),
        Some(super::pack6a::SHARK) => {
            super::marine_rigs::publish(world, mob, "", "");
            super::pack6a_combat::shark_tick(mob);
        }
        Some(super::pack6a::ORCA) => super::pack6a_combat::orca_tick(world, mob),
        Some(super::pack6a::SUNBIRD) => super::pack6a::sunbird_tick(world, mob),
        Some(super::pack6a::ENDERGRADE) => super::pack6a::endergrade_tick(world, mob),
        Some(super::flying_fish::KIND) => super::flying_fish::tick(world, mob),
        Some(super::void_worm::KIND) => super::void_worm::tick(world, mob),
        Some(super::worm_parts::VOID | super::worm_parts::BONE | super::worm_parts::ANACONDA) => {
            super::worm_parts::tick(world, mob)
        }
        Some(SERPENT) => super::bone_serpent::tick(world, mob),
        Some(super::insects::FLY) => super::insects::fly_tick(world, mob),
        Some(super::insects::BIRD) => {
            super::insects::bird_tick(mob);
            super::aerial::hummingbird(world, mob);
        }
        Some(super::insects::ROACH) => super::insects::roach_geometry(world, mob),
        Some(super::insects::ANT) => super::insects::ant_tick(world, mob),
        Some("alexsmobs:crimson_mosquito") => super::warped_mosco::mosquito_tick(world, mob),
        Some(super::guster::KIND) => super::guster::tick(world, mob),
        Some(super::mantis_shrimp::KIND) => super::mantis_shrimp::tick(world, mob),
        Some(super::mudskipper::KIND) => super::mudskipper::tick(world, mob),
        Some(super::mungus::KIND) => super::mungus::tick(world, mob),
        Some(super::bunfungus::KIND) => super::bunfungus::tick(world, mob),
        Some(super::alligator_snapping_turtle::KIND) => {
            super::alligator_snapping_turtle::tick(world, mob)
        }
        Some(KOMODO) => {
            if mob.age() == Some(1)
                && let Ok(goals) = mob_ai::require_goal_control()
            {
                use mob_ai::native_goal_kind as native;
                for (kind, priority, speed) in [
                    (native::SWIM, 0, 1.),
                    (native::MELEE_ATTACK, 2, 1.5),
                    (native::WANDER, 7, 1.),
                    (native::LOOK_AROUND, 8, 1.),
                    (native::REVENGE, 1, 1.),
                ] {
                    goals.add(mob, kind, priority, speed, "");
                }
            }
            spit_tick(world, mob);
            komodo_rider(world, mob);
        }
        Some(TOAD) => {
            mob.set_step_height(1.);
            let wet = mob
                .water_contact()
                .is_some_and(|(water, _, lava)| water || lava);
            super::semi_aquatic::switch(mob, wet, 1.2, true);
            let state = pet(mob);
            if let Some(state) = state {
                mobs.update_native_pet(mob, state.owner, state.command == 2);
            }
            present_toad(
                world,
                mob,
                wet,
                state.is_some_and(|state| state.command == 2),
            );
        }
        Some(HAWK) => hawk_tick(world, mob),
        _ => super::pack3::lifecycle_tick(world, mob),
    }
}

fn toad_blink(age: i32) -> f32 {
    if age < 43 {
        return 0.;
    }
    match age.rem_euclid(50) {
        43..=49 => (age.rem_euclid(50) - 42).min(5) as f32,
        0..=3 => (4 - age.rem_euclid(50)) as f32,
        _ => 0.,
    }
}

fn toad_attack_sample(saved: &[u8], now: i64) -> Option<(f32, f32)> {
    let state = AttackState::decode(saved.get(..41)?);
    state.victim?;
    let elapsed = now.checked_sub(state.started)?;
    let progress = match elapsed {
        0..=4 => (elapsed + 1) as f32,
        5..=12 => (4. - 0.5 * (elapsed - 5) as f32).max(0.5),
        _ => return None,
    };
    let length = f64::from_le_bytes(saved.get(41..49)?.try_into().ok()?);
    if !length.is_finite() || !(1.0..=10.0).contains(&length) {
        return None;
    }
    Some((progress, length as f32))
}

fn present_toad(world: World<'_>, mob: Entity<'_>, wet: bool, sitting: bool) {
    let (Ok(p), Ok(lifecycle)) = (mobs::require_presentation(), mobs::require_lifecycle()) else {
        return;
    };
    let age = mob.age().unwrap_or_default();
    let (attack, length) = world
        .game_time()
        .and_then(|now| toad_attack_sample(&read_bytes(mob, TONGUE_STATE)?, now))
        .unwrap_or((0., 1.));
    let blink = toad_blink(age).max(attack);
    let based = lifecycle
        .name(mob)
        .is_some_and(|name| name.to_lowercase().contains("pepe"));
    let variant = match (based, blink > 1.) {
        (false, false) => "base",
        (false, true) => "blink",
        (true, false) => "pepe",
        (true, true) => "pepe_blink",
    };
    let pose = if attack > 0. {
        "attack"
    } else if sitting {
        "sit"
    } else if wet {
        "swim"
    } else if let Some(v) = mob.view()
        && !v.on_ground
    {
        if v.motion[1] > 0. { "jump" } else { "fall" }
    } else {
        "idle"
    };
    p.set(world, mob, pose, variant);
    let mut right = mobs::MobPart::new("right_eye");
    right.translation = [0.02 * blink, 0.3 * blink, 0.];
    let mut left = mobs::MobPart::new("left_eye");
    left.translation = [-0.02 * blink, 0.3 * blink, 0.];
    let mut head = mobs::MobPart::new("head");
    head.rotation[0] = (-9.0_f32).to_radians() * attack;
    head.translation[2] = -0.26 * attack;
    let mut tongue = mobs::MobPart::new("tongue");
    tongue.rotation[0] = (-1.0_f32).to_radians() * attack;
    tongue.scale = [
        1. - attack * 0.1,
        1. - attack * 0.1,
        1. + attack * 0.285 * length,
    ];
    let gland = 0.75 + ((age as f32 * 0.2).cos() + 1.) * 0.125 + attack * 0.1;
    let mut right_gland = mobs::MobPart::new("right_gland");
    right_gland.scale = [gland; 3];
    let mut left_gland = mobs::MobPart::new("left_gland");
    left_gland.scale = [gland; 3];
    p.set_parts(
        world,
        mob,
        &[right, left, head, tongue, right_gland, left_gland],
    );
}

pub(super) fn toad_water_travel(mob: Entity<'_>, input: [f64; 3]) -> bool {
    let sitting = pet(mob).is_some_and(|state| state.command == 2);
    super::semi_aquatic::travel(mob, input, sitting, false, true)
}

pub(super) fn lifecycle_travel(
    world: World<'_>,
    mob: Entity<'_>,
    _input: [f64; 3],
) -> Option<[f64; 3]> {
    let mobs = mobs::require().ok()?;
    match mobs.kind(mob)? {
        super::desert::RATTLESNAKE => super::desert::snake_travel(mob),
        super::insects::ROACH => super::insects::roach_travel(mob),
        super::jerboa::JERBOA => super::jerboa::travel(mob),
        super::pack3_elephant::KIND => super::pack3_elephant::travel(world, mob),
        super::pack2::CROCODILE => super::crocodile::travel(mob),
        super::pack2::BEAR => super::grizzly::travel(mob),
        super::pack2::RACCOON => super::raccoon::travel(mob),
        super::pack2::CROW => super::crow::travel(mob),
        super::soul_vulture::KIND => Some([0.; 3]),
        super::pack2::OCTOPUS => super::mimic_octopus::travel(mob),
        super::snow_leopard::KIND => super::snow_leopard::travel(mob),
        super::tiger::KIND => super::tiger::travel(mob),
        super::bunfungus::KIND => super::bunfungus::travel(mob),
        super::tusklin::KIND => super::tusklin::travel(world, mob),
        super::warped_mosco::KIND => super::warped_mosco::travel(mob),
        super::alligator_snapping_turtle::KIND => {
            super::alligator_snapping_turtle::travel_input(mob)
        }
        super::laviathan::KIND => super::laviathan::travel(world, mob),
        super::gelada_monkey::KIND => super::gelada_monkey::travel(mob),
        super::caiman::KIND => super::caiman::travel(mob),
        super::sea_bear::KIND => super::sea_bear::travel(mob),
        super::sugar_glider::KIND => super::sugar_glider::travel(world, mob, _input),
        super::rain_frog::KIND => super::rain_frog::travel(mob),
        super::mudskipper::KIND => super::mudskipper::travel(mob),
        super::seal::KIND => super::seal::travel(mob),
        super::farseer::KIND => super::farseer::travel(mob),
        super::tasmanian_devil::KIND => super::tasmanian_devil::travel(mob),
        super::maned_wolf::KIND => super::maned_wolf::travel(mob),
        super::worm_parts::VOID | super::worm_parts::BONE | super::worm_parts::ANACONDA => {
            Some([0.; 3])
        }
        ANACONDA if strangling(mobs, mob) => {
            if let Ok(ai) = mob_ai::require() {
                ai.stop(mob);
            }
            Some([0.; 3])
        }
        KOMODO if !mobs.passengers(mob).is_empty() => Some([0.; 3]),
        KOMODO | TOAD | HAWK
            if pet(mob).is_some_and(|p| p.command == 2) && mobs.passengers(mob).is_empty() =>
        {
            Some([0.; 3])
        }
        _ => super::pack3::lifecycle_travel(mob),
    }
}

const SWAMPS: &[&str] = &[
    "minecraft:swamp",
    "minecraft:mangrove_swamp",
    "terralith:ice_marsh",
    "terralith:orchid_swamp",
    "terralith:amethyst_rainforest",
    "terralith:tropical_jungle",
    "terralith:skylands_summer",
];
const KOMODO_BIOMES: &[&str] = &[
    "minecraft:sparse_jungle",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
    "terralith:skylands_summer",
    "biomesoplenty:tropics",
];
const TOAD_BIOMES: &[&str] = &[
    "minecraft:warped_forest",
    "byg:crimson_gardens",
    "byg:warped_desert",
    "incendium:inverted_forest",
    "incendium:quartz_flats",
];
const HAWK_BIOMES: &[&str] = &[
    "minecraft:desert",
    "terralith:ancient_sands",
    "terralith:desert_canyon",
    "terralith:desert_oasis",
    "terralith:desert_spires",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
];

struct Species {
    kind: &'static str,
    carrier: &'static str,
    dimensions: [f32; 3],
    attributes: &'static [(&'static str, f64)],
    biomes: &'static [&'static str],
    weight: i32,
    group: (i32, i32),
}

// shortcut: native carriers are provisional until species-sized movement,
// swimming, flying and client rendering are available. The Java attributes
// and spawn pool entries are independent of those carrier visuals.
const SPECIES: &[Species] = &[
    Species {
        kind: ANACONDA,
        carrier: "minecraft:ocelot",
        dimensions: [0.8, 0.8, 0.3],
        attributes: &[
            ("minecraft:max_health", 40.),
            ("minecraft:movement_speed", 0.15_f32 as f64),
        ],
        biomes: SWAMPS,
        weight: 12,
        group: (1, 1),
    },
    Species {
        kind: KOMODO,
        carrier: "minecraft:wolf",
        dimensions: [1.9, 0.9, 0.9 * 0.85],
        attributes: &[
            ("minecraft:max_health", 30.),
            ("minecraft:armor", 0.),
            ("minecraft:attack_damage", 4.),
            ("minecraft:movement_speed", 0.23_f32 as f64),
        ],
        biomes: KOMODO_BIOMES,
        weight: 16,
        group: (1, 2),
    },
    Species {
        kind: TOAD,
        carrier: "minecraft:frog",
        dimensions: [0.9, 1.4, 1.4 * 0.85],
        attributes: &[
            ("minecraft:max_health", 30.),
            ("minecraft:follow_range", 32.),
            ("minecraft:attack_damage", 2.),
            ("minecraft:knockback_resistance", 0.25),
            ("minecraft:movement_speed", 0.2_f32 as f64),
        ],
        biomes: TOAD_BIOMES,
        weight: 30,
        group: (5, 5),
    },
    Species {
        kind: HAWK,
        carrier: "minecraft:bee",
        dimensions: [1.2, 0.9, 0.9 * 0.85],
        attributes: &[
            ("minecraft:max_health", 18.),
            ("minecraft:armor", 4.),
            ("minecraft:follow_range", 32.),
            ("minecraft:movement_speed", 0.3_f32 as f64),
            ("minecraft:attack_damage", 5.),
        ],
        biomes: HAWK_BIOMES,
        weight: 6,
        group: (1, 1),
    },
    Species {
        kind: SERPENT,
        carrier: "minecraft:strider",
        dimensions: [1.2, 1.15, 1.15 * 0.85],
        attributes: &[
            ("minecraft:max_health", 25.),
            ("minecraft:follow_range", 32.),
            ("minecraft:attack_damage", 5.),
            ("minecraft:movement_speed", 1.45_f32 as f64),
        ],
        biomes: &["#minecraft:is_nether"],
        weight: 8,
        group: (1, 1),
    },
];

pub fn owns(kind: &str) -> bool {
    SPECIES.iter().any(|s| s.kind == kind)
}

fn item_defaults(id: &str, carrier: &str) -> Option<Vec<u8>> {
    use fastnbt::Value;
    fn text(s: &str) -> Value {
        Value::String(s.into())
    }
    fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
        Value::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
    let components = match id {
        "alexsmobs:bone_serpent_tooth" => compound([(
            "minecraft:damage_resistant",
            compound([("types", text("#minecraft:is_fire"))]),
        )]),
        "alexsmobs:tarantula_hawk_elytra" => compound([
            ("minecraft:max_damage", Value::Int(800)),
            ("minecraft:glider", compound([])),
            ("minecraft:rarity", text("uncommon")),
            (
                "minecraft:enchantable",
                compound([("value", Value::Int(5))]),
            ),
            (
                "minecraft:repairable",
                compound([(
                    "items",
                    text("#alexsmobs:tarantula_hawk_wing_fragment_repair"),
                )]),
            ),
            (
                "minecraft:attribute_modifiers",
                Value::List(vec![compound([
                    ("type", text("minecraft:armor")),
                    ("id", text("alexsmobs:tarantula_hawk_elytra/armor")),
                    ("amount", Value::Double(3.)),
                    ("operation", text("add_value")),
                    ("slot", text("chest")),
                ])]),
            ),
            (
                "minecraft:equippable",
                compound([
                    ("slot", text("chest")),
                    ("equip_sound", text("minecraft:item.armor.equip_leather")),
                    ("asset_id", text("minecraft:elytra")),
                ]),
            ),
        ]),
        _ => return None,
    };
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), text(carrier)),
        ("components".into(), components),
    ]))
    .ok()
}

pub(super) fn block_at(world: World<'_>, pos: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    content::require()
        .ok()?
        .describe_state(state[0])
        .map(|state| state.split('[').next().unwrap_or(&state).to_owned())
}

fn lava(world: World<'_>, pos: Pos) -> bool {
    world
        .fluid_id(pos)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
}

fn floor_tag(world: World<'_>, pos: Pos, tag: &str) -> bool {
    block_at(world, pos)
        .is_some_and(|block| tags::require().is_ok_and(|tags| tags.contains("block", tag, &block)))
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let pos = check.position;
    let floor = Pos {
        y: pos.y - 1,
        ..pos
    };
    let bright = || world.raw_brightness(pos, 0).is_some_and(|light| light > 8);
    match check.kind {
        ANACONDA => {
            pos.y < world.sea_level().unwrap_or(63) + 4
                && floor_tag(world, floor, "alexsmobs:anaconda_spawns")
        }
        KOMODO => floor_tag(world, floor, "alexsmobs:komodo_dragon_spawns") && bright(),
        TOAD => lava(world, floor) || world.face_sturdy(floor, 1),
        HAWK => {
            super::config::fireproof_tarantula_hawk()
                || floor_tag(world, floor, "alexsmobs:tarantula_hawk_spawns") && bright()
                || tags::require().is_ok_and(|tags| {
                    tags.contains(
                        "worldgen/biome",
                        "alexsmobs:spawns_nether_tarantula_hawks",
                        check.biome,
                    )
                })
        }
        SERPENT => {
            if tags::require().is_ok_and(|tags| {
                tags.contains("worldgen/biome", "forge:no_default_monsters", check.biome)
            }) {
                return false;
            }
            // The release checks for air above the lava column. Limit the
            // search to the loaded world and fail closed on unavailable data.
            for y in pos.y.saturating_add(1)..pos.y.saturating_add(384) {
                let at = Pos { y, ..pos };
                if !lava(world, at) {
                    return block_at(world, at).is_some_and(|id| {
                        matches!(
                            id.as_str(),
                            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                        )
                    });
                }
            }
            false
        }
        _ => false,
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    for species in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id: species.kind,
                carrier: species.carrier,
                attributes: species.attributes,
            },
        )?;
        entities::require().map_err(missing)?.mob_geometry(
            reg,
            species.kind,
            species.dimensions,
            false,
            "",
        )?;
        for biome in species.biomes {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind: species.kind,
                    biomes: biome,
                    category: if species.kind == SERPENT {
                        SpawnCategory::Monster
                    } else {
                        SpawnCategory::Creature
                    },
                    weight: species.weight,
                    min_count: species.group.0,
                    max_count: species.group.1,
                    location: if species.kind == SERPENT {
                        SpawnLocation::InLava
                    } else {
                        SpawnLocation::OnGround
                    },
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
    }
    let items = items::require().map_err(missing)?;
    for (id, display_name, carrier, model) in [
        (
            "alexsmobs:bone_serpent_tooth",
            "Bone Serpent Tooth",
            "minecraft:bone",
            "minecraft:item/bone",
        ),
        (
            "alexsmobs:komodo_spit",
            "Komodo Spit",
            "minecraft:slime_ball",
            "minecraft:item/slime_ball",
        ),
        (
            "alexsmobs:komodo_spit_bottle",
            "Komodo Spit Bottle",
            "minecraft:glass_bottle",
            "minecraft:item/glass_bottle",
        ),
        (
            "alexsmobs:poison_bottle",
            "Poison Bottle",
            "minecraft:glass_bottle",
            "minecraft:item/glass_bottle",
        ),
        (
            "alexsmobs:tarantula_hawk_wing_fragment",
            "Tarantula Hawk Wing Fragment",
            "minecraft:feather",
            "minecraft:item/feather",
        ),
        (
            "alexsmobs:tarantula_hawk_wing",
            "Tarantula Hawk Wing",
            "minecraft:paper",
            "minecraft:item/paper",
        ),
        (
            "alexsmobs:tarantula_hawk_elytra",
            "Tarantula Hawk Elytra",
            "minecraft:elytra",
            "minecraft:item/elytra",
        ),
        (
            "alexsmobs:shed_snake_skin",
            "Shed Snake Skin",
            "minecraft:leather",
            "minecraft:item/leather",
        ),
    ] {
        let item = Item {
            id,
            display_name,
            carrier,
            model,
        };
        if let Some(defaults) = item_defaults(id, carrier) {
            items::require_defaults()
                .map_err(missing)?
                .add_item(reg, &item, &defaults)?;
        } else {
            items.add_item(reg, &item)?;
        }
    }
    let effects = effects::require().map_err(missing)?;
    effects.on_effect(reg, KOMODO, super::effect_veto)?;
    effects.on_effect(reg, SERPENT, super::effect_veto)?;
    effects.register_custom_effect(
        reg,
        HAWK_STING,
        moddedmc_api::effects::EffectCategory::Neutral,
        0xfff385,
        &[],
        hawk_sting_tick,
    )?;
    effects.mob_sounds(
        reg,
        HAWK,
        "",
        "alexsmobs:tarantula_hawk_hurt",
        "alexsmobs:tarantula_hawk_hurt",
        "",
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    mobs.on_death(reg, KOMODO, komodo_death)?;
    mobs::require_loot()
        .map_err(missing)?
        .on_kill::<super::anaconda_digestion::Swallow>(reg, ANACONDA)?;
    ai.replace_goals(reg, KOMODO)?;
    ai.replace_goals(reg, SERPENT)?;
    ai.replace_goals(reg, HAWK)?;
    let lifecycle = mobs::require_lifecycle().map_err(missing)?;
    for kind in [ANACONDA, KOMODO, TOAD, HAWK] {
        lifecycle.configure(reg, kind, 0, Some(lifecycle_tick), Some(lifecycle_travel))?;
    }
    lifecycle.configure(reg, SERPENT, 0, Some(lifecycle_tick), None)?;
    let interactions = interaction::require().map_err(missing)?;
    for kind in [ANACONDA, KOMODO, TOAD, HAWK] {
        interactions.on_use_mob(reg, kind, super::pack2::use_mob)?;
    }
    let movement = goal_control::MOVE;
    let both = movement | goal_control::LOOK;
    for (key, priority, controls) in [
        (KOMODO_BREED, 6, both),
        (KOMODO_SIT, 1, both),
        (KOMODO_FOLLOW, 3, both),
        (KOMODO_FOOD, 4, movement),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KOMODO,
                key,
                priority,
                controls,
            },
        )?;
    }
    for (key, priority, controls) in [
        // The release's AIMelee has no control flags, so it cannot suppress
        // the independent shore goal when the target is on dry land.
        (ANACONDA_MELEE, 2, 0),
        (ANACONDA_BREED, 5, goal_control::MOVE | goal_control::LOOK),
        (ANACONDA_PREY, 1, goal_control::TARGET),
        (ANACONDA_PLAYER, 2, goal_control::TARGET),
        (ANACONDA_RETALIATION, 3, goal_control::TARGET),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: ANACONDA,
                key,
                priority,
                controls,
            },
        )?;
    }
    for kind in [ANACONDA, TOAD, SERPENT, HAWK] {
        ai.on_hurt(reg, kind, super::hurt_veto)?;
    }
    super::release_goals::register(reg, TOAD)?;
    for (key, priority, controls) in [
        (TOAD_SIT, 0, goal_control::MOVE | goal_control::LOOK),
        (TOAD_TONGUE, 1, goal_control::MOVE | goal_control::LOOK),
        (
            TOAD_FOOD,
            1,
            goal_control::TARGET | movement | goal_control::REDUCED_TICK,
        ),
        (TOAD_FOLLOW, 2, goal_control::MOVE | goal_control::LOOK),
        (TOAD_PREY, 4, goal_control::TARGET),
        (TOAD_RETALIATION, 5, goal_control::TARGET),
        (TOAD_LEAP, 6, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: TOAD,
                key,
                priority,
                controls,
            },
        )?;
    }
    for (key, priority, controls) in [
        (HAWK_SIT, 1, goal_control::MOVE | goal_control::LOOK),
        (HAWK_FOLLOW, 2, goal_control::MOVE | goal_control::LOOK),
        (HAWK_FLEE, 3, goal_control::MOVE),
        (HAWK_MELEE, 4, goal_control::MOVE | goal_control::LOOK),
        (HAWK_BURY_GOAL, 5, goal_control::MOVE | goal_control::LOOK),
        (HAWK_BREED, 6, goal_control::MOVE | goal_control::LOOK),
        (HAWK_ROAM, 8, goal_control::MOVE),
        (HAWK_RETALIATION, 3, goal_control::TARGET),
        (HAWK_PREY, 4, goal_control::TARGET),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: HAWK,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod habitat_toad_tests {
    use super::*;

    #[test]
    fn blink_ramps_across_the_age_wrap() {
        assert_eq!(toad_blink(0), 0.);
        assert_eq!(toad_blink(43), 1.);
        assert_eq!(toad_blink(44), 2.);
        assert_eq!(toad_blink(49), 5.);
        assert_eq!(toad_blink(50), 4.);
        assert_eq!(toad_blink(53), 1.);
        assert_eq!(toad_blink(54), 0.);
    }

    #[test]
    fn tongue_sampling_checks_identity_length_and_elapsed_time() {
        let mut state = AttackState {
            victim: Some([1; 16]),
            started: 100,
            ..Default::default()
        };
        let mut saved = state.encode().to_vec();
        saved.extend_from_slice(&6.0_f64.to_le_bytes());
        assert_eq!(toad_attack_sample(&saved, 104), Some((5., 6.)));
        assert_eq!(toad_attack_sample(&saved, 112), Some((0.5, 6.)));
        assert_eq!(toad_attack_sample(&saved, 113), None);
        assert_eq!(toad_attack_sample(&saved, 99), None);
        assert_eq!(toad_attack_sample(&saved[..41], 104), None);
        saved[41..].copy_from_slice(&f64::NAN.to_le_bytes());
        assert_eq!(toad_attack_sample(&saved, 104), None);
        state.clear();
        saved[..41].copy_from_slice(&state.encode());
        saved[41..].copy_from_slice(&6.0_f64.to_le_bytes());
        assert_eq!(toad_attack_sample(&saved, 104), None);
    }
}
