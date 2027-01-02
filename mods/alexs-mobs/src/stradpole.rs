//! Living stradpole, including the straddler's thrown offspring (1.22.9).
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange, MotionHit},
    interaction::{self, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, StatefulGoal, goal_control, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:stradpole";
pub const BUCKET: &str = "alexsmobs:stradpole_bucket";
// AMEntityRegistry sizes the Stradpole at 0.5 by 0.5; its inherited
// Minecraft 1.20.1 standing eye height is 85% of the body height.
const GEOMETRY: [f32; 3] = [0.5, 0.5, 0.425];
const BIOMES: &str = "minecraft:basalt_deltas|biomesoplenty:withered_abyss|incendium:volcanic_deltas|incendium:withered_forest";

#[derive(Default, Serialize, Deserialize)]
struct State {
    parent: Option<[u8; 16]>,
    despawn_ticks: u16,
    bounces: u8,
    launched: bool,
}
impl State {
    fn load(m: mobs::Mobs, e: Entity<'_>) -> Self {
        m.state(e)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, m: mobs::Mobs, e: Entity<'_>) {
        if let Ok(b) = serde_json::to_vec(self) {
            m.set_state(e, &b);
        }
    }
    fn expired(&mut self) -> bool {
        if self.parent.is_some() {
            self.despawn_ticks += 1;
        }
        self.despawn_ticks > 100
    }
    fn bounce(&mut self, velocity: &mut [f64; 3], axis: usize, age: u64) {
        velocity[axis] = -velocity[axis];
        if age > 200 || self.bounces > 20 {
            self.launched = false;
        } else {
            self.bounces += 1;
        }
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}
fn lava(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
}
fn liquid(world: World<'_>, p: Pos) -> bool {
    world.fluid_id(p).is_some_and(|f| {
        matches!(
            f.as_str(),
            "minecraft:lava"
                | "minecraft:flowing_lava"
                | "minecraft:water"
                | "minecraft:flowing_water"
        )
    })
}
fn air(world: World<'_>, p: Pos) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    lava(world, p) && !lava(world, Pos { y: p.y - 1, ..p }) && air(world, Pos { y: p.y + 1, ..p })
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
            | "minecraft:drown"
            | "minecraft:dry_out"
    )
}
pub(super) fn launch(
    world: World<'_>,
    parent: Entity<'_>,
    at: [f64; 3],
    velocity: [f64; 3],
) -> bool {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return false;
    };
    let Some(uuid) = m.uuid(parent) else {
        return false;
    };
    let Some(id) = m.spawn(world, KIND, at) else {
        return false;
    };
    es.with_entity(world, id, |e| {
        State {
            parent: Some(uuid),
            launched: true,
            ..Default::default()
        }
        .save(m, e);
        let yaw = velocity[0].atan2(velocity[2]).to_degrees() as f32;
        let pitch = velocity[1]
            .atan2(velocity[0].powi(2) + velocity[2].powi(2))
            .to_degrees() as f32;
        e.change(&EntityChange {
            mask: entities::SET_MOTION
                | entities::SET_YAW
                | entities::SET_BODY_YAW
                | entities::SET_HEAD_YAW,
            motion: velocity,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            ..Default::default()
        });
        e.set_pitch(pitch);
    })
    .is_some()
}
fn bounce_axis(face: u8) -> usize {
    match face {
        4 | 5 => 0,
        2 | 3 => 2,
        _ => 1,
    }
}
fn swim_target(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    if world.random_float()? < 0.3 {
        let mut top = pos(mob.view()?.position);
        while liquid(world, top) {
            top.y += 1;
        }
        let surface = Pos {
            y: top.y - 1,
            ..top
        };
        if (lava(world, surface)
            || (world.is_water(surface) && world.block_solid(surface) == Some(false)))
            && air(world, top)
            && air(
                world,
                Pos {
                    y: top.y + 1,
                    ..top
                },
            )
        {
            return Some([
                f64::from(top.x as f32 + 0.5),
                f64::from(top.y as f32 - 1.),
                f64::from(top.z as f32 + 0.5),
            ]);
        }
    }
    let ai = mob_ai::require().ok()?;
    let mut at = ai.sample_land_pos(mob, 7, 3, None)?;
    // The Java goal returns the last candidate even when it exhausted the retries.
    for _ in 0..15 {
        let p = pos(at);
        if lava(world, p) || (world.is_water(p) && world.block_solid(p) == Some(false)) {
            break;
        }
        at = ai.sample_land_pos(mob, 10, 7, None)?;
    }
    Some(at)
}

#[derive(Default)]
struct SwimGoal([f64; 3]);

impl StatefulGoal for SwimGoal {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !mob
            .water_contact()
            .is_some_and(|(water, _, lava)| water || lava)
            || mob.vehicle().is_some()
            || !mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none())
            || world.random_int(10) != Some(0)
        {
            return false;
        }
        let Some(at) = swim_target(world, mob) else {
            return false;
        };
        self.0 = at;
        true
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
            && mobs::require().is_ok_and(|m| m.passengers(mob).is_empty())
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.walk_to(mob, self.0, 1.);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        e.view(),
    ) else {
        return;
    };
    let mut s = State::load(m, e);
    if s.expired() {
        m.tame_effect(world, e, false);
        e.discard();
        return;
    }
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, e, "", "");
    }
    if e.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(e, native_goal_kind::LOOK_AROUND, 4, 1., "");
        g.add(
            e,
            native_goal_kind::LOOK_AT_ENTITY,
            5,
            6.,
            "minecraft:player",
        );
    }
    let wet = e
        .water_contact()
        .is_some_and(|(water, _, lava)| water || lava);
    m.set_no_gravity(e, wet);
    m.set_on_fire(e, 0);
    let mut motion = v.motion;
    if s.launched {
        e.change(&EntityChange {
            mask: entities::SET_BODY_YAW,
            body_yaw: v.yaw,
            ..Default::default()
        });
        match e.trace_motion(|candidate| {
            !matches!(m.kind(candidate), Some(KIND | super::straddler::KIND))
                && m.game_mode(candidate) != Some(3)
        }) {
            Some(MotionHit::Entity(id)) => {
                let parent = s.parent.and_then(|uuid| m.by_uuid(world, &uuid));
                if let Some(parent) = parent {
                    es.with_entity(world, parent, |source| {
                        let Some(source_view) = source.view() else {
                            return;
                        };
                        if source_view.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER)
                            == 0
                        {
                            return;
                        }
                        es.with_entity(world, id, |target| {
                            if target.view().is_some_and(|v| {
                                v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0
                            }) {
                                if target.flags() & entities::ENTITY_BLOCKING == 0 {
                                    m.hurt_from(target, e, source, "minecraft:mob_projectile", 3.);
                                    super::straddler::knockback(
                                        target,
                                        source_view.position,
                                        v.position,
                                    );
                                } else if let Some(assigned) = ai.target(e) {
                                    // Java damages the stradpole's assigned player target,
                                    // which need not be the entity intercepted by the shot.
                                    es.with_entity(world, assigned, |holder| {
                                        if let Ok(equipment) = moddedmc_api::equipment::require() {
                                            equipment.damage_active_shield(holder, 4);
                                        }
                                    });
                                }
                                s.launched = false;
                            }
                        });
                    });
                }
            }
            Some(MotionHit::Block { pos: block, face })
                if world
                    .collision_shape(block)
                    .is_some_and(|shape| !shape.is_empty()) =>
            {
                s.bounce(
                    &mut motion,
                    bounce_axis(face),
                    e.age().unwrap_or_default() as u64,
                );
            }
            _ => {}
        }
    }
    if !wet && v.on_ground {
        let offset = || (random(10000) as f64 / 5000. - 1.) * 0.2;
        motion[0] += offset();
        motion[1] += 0.5;
        motion[2] += offset();
        e.change(&EntityChange {
            mask: entities::SET_ON_GROUND | entities::SET_YAW,
            on_ground: false,
            yaw: random(36000) as f32 / 100.,
            ..Default::default()
        });
    }
    e.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
    s.save(m, e);
}
fn grows(roll: u64) -> bool {
    roll < 45
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(e), Ok(m), Ok(t)) = (click.mob, mobs::require(), tags::require()) else {
        return UseResult::Pass;
    };
    let Some(v) = e.view() else {
        return UseResult::Pass;
    };
    let item = click
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<super::MobNbt>(&b).ok())
        .and_then(|mut n| match n.remove("id") {
            Some(fastnbt::Value::String(s)) => Some(s),
            _ => None,
        })
        .unwrap_or_default();
    if click.stack.count() == 0 {
        return UseResult::Pass;
    }
    if t.contains("item", "alexsmobs:stradpole_growables", &item) {
        if !click.creative {
            click.stack.shrink(1);
        }
        if grows(random(100))
            && m.spawn(click.world, super::straddler::KIND, v.position)
                .is_some()
        {
            e.discard();
        }
        return UseResult::Success;
    }
    UseResult::Pass
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(e, "alexsmobs:entities/stradpole");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_presentation()?;
    mob_ai::require_stateful_goals()?;
    content::require()?.require_extension(content::WorldExtension::RandomDistributions)?;
    let es = entities::require()?;
    es.require_extension(entities::EntitiesExtension::WaterContact)?;
    es.require_extension(entities::EntitiesExtension::MotionTrace)?;
    es.require_extension(entities::EntitiesExtension::NativeMotion)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    mobs::require_fish_buckets()?.require_lava()?;
    moddedmc_api::equipment::require()?.require_damage_active_shield()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cod",
            attributes: &[
                ("minecraft:max_health", 4.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
                ("minecraft:follow_range", 16.),
                ("minecraft:attack_damage", 2.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, GEOMETRY, false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterCreature,
            weight: 10,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::InLava,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<SwimGoal>(
            reg,
            &Goal {
                kind: KIND,
                key: 0x7374_7261_6473_776d,
                priority: 1,
                controls: goal_control::MOVE | goal_control::REDUCED_TICK,
            },
        )?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "minecraft:entity.cod.hurt",
        "minecraft:entity.cod.death",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Stradpole",
            carrier: "minecraft:lava_bucket",
            model: "minecraft:item/lava_bucket",
        },
    )?;
    mobs::require_fish_buckets()
        .map_err(missing)?
        .bind_lava(reg, BUCKET, KIND)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    Ok(())
}
