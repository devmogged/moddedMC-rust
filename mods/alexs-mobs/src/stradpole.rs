//! Living stradpole, including the straddler's thrown offspring (1.22.9).
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange, MotionHit},
    interaction::{self, UseMob, UseOnBlock, UseResult},
    items::{self, Item},
    mob_ai::{self, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:stradpole";
pub const BUCKET: &str = "alexsmobs:stradpole_bucket";
const BIOMES: &str = "minecraft:basalt_deltas|biomesoplenty:withered_abyss|incendium:volcanic_deltas|incendium:withered_forest";

#[derive(Default, Serialize, Deserialize)]
struct State {
    parent: Option<[u8; 16]>,
    despawn_ticks: u16,
    bounces: u8,
    launched: bool,
    from_bucket: bool,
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
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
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
fn swim_motion(mut v: [f64; 3], has_target: bool) -> [f64; 3] {
    v = v.map(|x| x * 0.9);
    if !has_target {
        v[1] -= 0.05;
    }
    v
}
fn swim_target(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    if random(10) < 3 {
        let mut top = p;
        while top.y < p.y + 64 && liquid(world, top) {
            top.y += 1;
        }
        if air(world, top)
            && air(
                world,
                Pos {
                    y: top.y + 1,
                    ..top
                },
            )
        {
            return Some([top.x as f64 + 0.5, top.y as f64 - 1., top.z as f64 + 0.5]);
        }
    }
    for i in 0..16 {
        let (h, v) = if i == 0 { (7, 3) } else { (10, 7) };
        let offset = |r: i32| random((2 * r + 1) as u64) as i32 - r;
        let q = Pos {
            x: p.x + offset(h),
            y: p.y + offset(v),
            z: p.z + offset(h),
        };
        if liquid(world, q) {
            return Some([q.x as f64 + 0.5, q.y as f64 + 0.5, q.z as f64 + 0.5]);
        }
    }
    None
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
                                }
                                s.launched = false;
                            }
                        });
                    });
                }
            }
            Some(MotionHit::Block { pos: block, face }) => {
                if world
                    .collision_shape(block)
                    .is_some_and(|shape| !shape.is_empty())
                {
                    s.bounce(
                        &mut motion,
                        bounce_axis(face),
                        e.age().unwrap_or_default() as u64,
                    );
                }
            }
            _ => {}
        }
    } else if wet
        && random(10) == 0
        && let Some(target) = swim_target(world, pos(v.position))
    {
        let delta: [f64; 3] = std::array::from_fn(|i| target[i] - v.position[i]);
        let len = delta.iter().map(|d| d * d).sum::<f64>().sqrt().max(0.001);
        motion = delta.map(|d| d / len * 0.3_f32 as f64 * 1.4_f32 as f64);
        ai.look_at(e, target);
    }
    if wet {
        motion = swim_motion(motion, ai.target(e).is_some());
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
fn sound(world: World<'_>, p: [f64; 3], id: &str) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, p, id, 5, 1., 1.);
    }
}
fn stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&std::collections::HashMap::from([
        ("id", fastnbt::Value::String(id.into())),
        ("count", fastnbt::Value::Int(1)),
    ]))
    .ok()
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
    if item == "minecraft:lava_bucket" {
        if stack(BUCKET).is_none_or(|b| !click.give(&b)) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        sound(click.world, v.position, "minecraft:item.bucket.fill_fish");
        e.discard();
        return UseResult::Success;
    }
    UseResult::Pass
}
pub(super) fn empty_bucket(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Ok(m), Ok(es), Ok(c)) = (mobs::require(), entities::require(), content::require()) else {
        return UseResult::Fail;
    };
    let Some(&[dx, dy, dz]) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(click.face as usize) else {
        return UseResult::Fail;
    };
    let p = Pos {
        x: click.position.x + dx,
        y: click.position.y + dy,
        z: click.position.z + dz,
    };
    if !air(click.world, p) && !lava(click.world, p) {
        return UseResult::Fail;
    }
    let mut before = [0];
    let Some(lava_state) = c.state("minecraft:lava[level=0]") else {
        return UseResult::Fail;
    };
    if !click.world.read(&[p], &mut before) || click.stack.count() == 0 {
        return UseResult::Fail;
    }
    if click.world.write(&[abi::BlockUpdate {
        position: p,
        state: lava_state,
        flags: abi::UPDATE_ALL,
    }]) != 1
    {
        return UseResult::Fail;
    }
    let at = [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5];
    let Some(id) = m.spawn(click.world, KIND, at) else {
        click.world.write(&[abi::BlockUpdate {
            position: p,
            state: before[0],
            flags: abi::UPDATE_ALL,
        }]);
        return UseResult::Fail;
    };
    es.with_entity(click.world, id, |e| {
        m.make_persistent(e);
        State {
            from_bucket: true,
            ..Default::default()
        }
        .save(m, e);
    });
    if !click.creative {
        if stack("minecraft:bucket").is_none_or(|b| !click.give(&b)) {
            es.with_entity(click.world, id, |e| e.discard());
            click.world.write(&[abi::BlockUpdate {
                position: p,
                state: before[0],
                flags: abi::UPDATE_ALL,
            }]);
            return UseResult::Fail;
        }
        click.stack.shrink(1);
    }
    sound(click.world, at, "minecraft:item.bucket.empty_lava");
    UseResult::Success
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(e, "alexsmobs:entities/stradpole");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let es = entities::require()?;
    es.require_extension(entities::EntitiesExtension::WaterContact)?;
    es.require_extension(entities::EntitiesExtension::MotionTrace)?;
    es.require_extension(entities::EntitiesExtension::NativeMotion)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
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
        .mob_geometry(reg, KIND, [0.5, 0.5, 1.], false, "")?;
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
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thrown_lifetime_and_ricochet() {
        let mut s = State {
            parent: Some([1; 16]),
            launched: true,
            ..Default::default()
        };
        for _ in 0..100 {
            assert!(!s.expired());
        }
        assert!(s.expired());
        let mut v = [1., 2., 3.];
        for _ in 0..21 {
            s.bounce(&mut v, 0, 20);
            assert!(s.launched);
        }
        s.bounce(&mut v, 0, 20);
        assert!(!s.launched);
        assert!((v[0] - 1.).abs() < 1e-9);
        assert_eq!(
            (0..6).map(bounce_axis).collect::<Vec<_>>(),
            [1, 1, 2, 2, 0, 0]
        );
        assert!(!State::default().expired());
    }
    #[test]
    fn growth_and_swim() {
        assert_eq!((0..100).filter(|&r| grows(r)).count(), 45);
        let v = swim_motion([1., 0., -1.], false);
        assert!(
            (v[0] - 0.9).abs() < 1e-9 && (v[1] + 0.05).abs() < 1e-9 && (v[2] + 0.9).abs() < 1e-9
        );
        assert_eq!(swim_motion([1., 0., -1.], true), [0.9, 0., -0.9]);
    }
}
