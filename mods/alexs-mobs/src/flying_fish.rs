//! Flying fish from Alex's Mobs 1.22.9 (EntityFlyingFish).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Mutex};

pub const KIND: &str = "alexsmobs:flying_fish";
const BUCKET: &str = "alexsmobs:flying_fish_bucket";
pub const WATER: u64 = 0x4646_0101;
pub const GLIDE: u64 = 0x4646_0102;
pub const SWIM: u64 = 0x4646_0103;
const BIOMES: &str = "minecraft:ocean|minecraft:lukewarm_ocean";
const VARIANTS: [&str; 3] = ["0", "1", "2"];
static GROUPS: Mutex<BTreeMap<u64, usize>> = Mutex::new(BTreeMap::new());

#[derive(Serialize, Deserialize)]
struct State {
    cooldown: u16,
    variant: usize,
    gliding: bool,
    surface: Option<[f64; 3]>,
    glide: Option<[f64; 3]>,
    water_target: Option<[f64; 3]>,
    swim_target: Option<[f64; 3]>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            cooldown: 50 + super::random(75) as u16,
            variant: super::random(3) as usize,
            gliding: false,
            surface: None,
            glide: None,
            water_target: None,
            swim_target: None,
        }
    }
}

const BUCKET_STATE: &str = "alexsmobs:flying_fish";

fn bucket_released(mob: Entity<'_>) {
    if let Some(state) = super::fish_bucket::load::<State>(mob, BUCKET_STATE) {
        State {
            variant: state.variant,
            ..State::default()
        }
        .save(mob);
    }
}

impl State {
    fn load(e: Entity<'_>) -> Self {
        super::fish_bucket::load(e, BUCKET_STATE).unwrap_or_default()
    }
    fn save(&self, e: Entity<'_>) {
        super::fish_bucket::save(e, BUCKET_STATE, self);
    }
    fn stop_glide(&mut self, roll: u16) {
        self.surface = None;
        self.glide = None;
        self.gliding = false;
        self.cooldown = 150 + roll % 75;
    }
}

fn pos(v: [f64; 3]) -> Pos {
    Pos {
        x: v[0].floor() as i32,
        y: v[1].floor() as i32,
        z: v[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}
fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| b[i] - a[i])
}
fn length2(v: [f64; 3]) -> f64 {
    v.into_iter().map(|x| x * x).sum()
}
fn unit(v: [f64; 3]) -> [f64; 3] {
    let len = length2(v).sqrt();
    if len > 1e-8 {
        v.map(|n| n / len)
    } else {
        [0.; 3]
    }
}
fn random_unit() -> f64 {
    super::random(1 << 24) as f64 / (1 << 24) as f64
}
fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn wet(e: Entity<'_>) -> bool {
    e.water_contact()
        .map_or(e.flags() & abi::ENTITY_IN_WATER != 0, |v| v.0)
}
fn surface(world: World<'_>, mut p: Pos) -> Option<Pos> {
    // Stop at unloaded blocks and the dimension ceiling.
    let top = moddedmc_api::worldgen_lookup::require()
        .ok()?
        .height_bounds(world)?
        .1;
    while p.y < top && water(world, p) {
        p.y += 1;
    }
    (p.y < top && water(world, Pos { y: p.y - 1, ..p }) && world.block_solid(p) == Some(false))
        .then_some(p)
}
fn clear(world: World<'_>, e: Entity<'_>, from: [f64; 3], to: Pos) -> bool {
    let mut eye = from;
    eye[1] += e.eye_height().unwrap_or(0.34);
    world
        .raycast(eye, center(to), Some(e.id()))
        .is_some_and(|(b, _)| b.is_none() || b == Some(to))
}
fn glide_sites(world: World<'_>, e: Entity<'_>, at: [f64; 3]) -> Option<(Pos, Pos)> {
    let p = pos(at);
    let s = (0..15).find_map(|_| {
        let q = surface(
            world,
            Pos {
                x: p.x + super::random(16) as i32 - 8,
                z: p.z + super::random(16) as i32 - 8,
                ..p
            },
        )?;
        clear(world, e, at, q).then_some(q)
    })?;
    let direction = unit(delta(center(p), center(s)));
    let mut scale = 1. + random_unit() * 8.;
    while scale > 2. {
        let q = Pos {
            x: s.x + (direction[0] * scale) as i32,
            z: s.z + (direction[2] * scale) as i32,
            ..s
        };
        if !water(world, q)
            && water(world, Pos { y: q.y - 1, ..q })
            && world.block_solid(q) == Some(false)
            && clear(world, e, at, q)
        {
            return Some((s, q));
        }
        scale -= 1.;
    }
    None
}
fn glide_face(surface: [f64; 3], destination: [f64; 3], yaw: f32, pitch: f32) -> [f64; 3] {
    let face = delta(surface, destination);
    if length2(face) >= 0.04 {
        return face;
    }
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}
fn glide_motion(motion: [f64; 3], face: [f64; 3], launch: bool, roll: f64) -> [f64; 3] {
    let target = unit(face).map(|n| n * f64::from(0.1_f32));
    // Source uses target.y for the Z component, even for horizontal glides.
    [
        motion[0] + target[0],
        motion[1]
            + if launch {
                f64::from(0.4_f32) + roll * f64::from(0.2_f32)
            } else {
                0.
            },
        motion[2] + target[1],
    ]
}
fn pitch_step(pitch: f32, motion_y: f64, gliding: bool) -> f32 {
    let target = (-motion_y * 3.).to_degrees() as f32 * if gliding { -1. } else { 1. };
    pitch + ((target - pitch + 180.).rem_euclid(360.) - 180.).clamp(-9., 9.)
}
fn water_target(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    // TryFindWaterGoal searches the immediate 5x3x5 box.
    for x in -2..=2 {
        for y in -1..=1 {
            for z in -2..=2 {
                let q = Pos {
                    x: p.x + x,
                    y: p.y + y,
                    z: p.z + z,
                };
                if water(world, q) {
                    return Some(center(q));
                }
            }
        }
    }
    None
}
fn swim_target(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    if super::random(10) < 3
        && let Some(s) = surface(world, p)
        && world.block_solid(Pos { y: s.y + 1, ..s }) == Some(false)
        && !water(world, Pos { y: s.y + 1, ..s })
    {
        return Some([s.x as f64 + 0.5, s.y as f64 - 1., s.z as f64 + 0.5]);
    }
    (0..16).find_map(|i| {
        let range = if i == 0 { 5 } else { 10 };
        let offset = |r: i32| super::random((2 * r + 1) as u64) as i32 - r;
        let q = Pos {
            x: p.x + offset(range),
            y: p.y + offset(3),
            z: p.z + offset(range),
        };
        water(world, q).then_some(center(q))
    })
}
pub fn owns(key: u64) -> bool {
    matches!(key, WATER | GLIDE | SWIM)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), e.view()) else {
        return false;
    };
    let mut s = State::load(e);
    let wet = wet(e);
    if key == GLIDE {
        let result = match phase {
            goal_phase::CAN_START => {
                if !wet || (s.cooldown != 0 && super::random(80) != 0) {
                    return false;
                }
                let Some((a, b)) = glide_sites(world, e, v.position) else {
                    return false;
                };
                s.surface = Some(center(a));
                s.glide = Some(center(b));
                s.cooldown = 0;
                true
            }
            goal_phase::CONTINUE => {
                s.surface.is_some() && s.glide.is_some() && (!v.on_ground || wet)
            }
            goal_phase::TICK => {
                if let (Some(a), Some(b)) = (s.surface, s.glide) {
                    if s.gliding && wet {
                        s.stop_glide(super::random(75) as u16);
                        ai.stop(e);
                    } else if wet && length2(delta(v.position, a)) > 3. {
                        let mut at = a;
                        at[1] += 0.5;
                        ai.walk_to(e, at, 1.2);
                    } else {
                        ai.stop(e);
                        let face = glide_face(a, b, v.yaw, v.pitch);
                        let motion = glide_motion(v.motion, face, !s.gliding, random_unit());
                        let yaw = (motion[2].atan2(motion[0]).to_degrees() - 90.) as f32;
                        e.change(&EntityChange {
                            mask: abi::SET_MOTION | abi::SET_YAW,
                            motion,
                            yaw,
                            ..Default::default()
                        });
                        e.set_pitch(
                            -motion[1].atan2(motion[0].hypot(motion[2])).to_degrees() as f32
                        );
                        s.gliding = true;
                    }
                }
                false
            }
            goal_phase::STOP => {
                s.stop_glide(super::random(75) as u16);
                ai.stop(e);
                false
            }
            _ => false,
        };
        s.save(e);
        return result;
    }
    let target = if key == WATER {
        &mut s.water_target
    } else {
        &mut s.swim_target
    };
    let result = match phase {
        goal_phase::CAN_START => {
            *target = if key == WATER && !wet && v.on_ground {
                water_target(world, pos(v.position))
            } else if key == SWIM
                && wet
                && e.vehicle().is_none()
                && ai.target(e).is_none()
                && super::random(12) == 0
            {
                swim_target(world, pos(v.position))
            } else {
                None
            };
            target.is_some()
        }
        goal_phase::START => {
            if let Some(at) = *target {
                ai.walk_to(e, at, 1.);
            }
            false
        }
        goal_phase::CONTINUE => target.is_some() && (key != WATER || !wet) && ai.navigating(e),
        goal_phase::STOP => {
            *target = None;
            ai.stop(e);
            false
        }
        _ => false,
    };
    s.save(e);
    result
}

pub fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), e.view()) else {
        return;
    };
    if e.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(e, native_goal_kind::ESCAPE_DANGER, 3, 1., "");
    }
    let mut s = State::load(e);
    let wet = wet(e);
    s.cooldown = s.cooldown.saturating_sub(1);
    if wet {
        e.set_air_supply(1000);
    }
    let mut motion = v.motion;
    let mut yaw = v.yaw;
    if s.gliding && !wet && motion[1] < 0. {
        motion[1] *= 0.5;
    }
    if !wet && v.on_ground && super::random(20) == 0 {
        motion[0] += (random_unit() * 2. - 1.) * 0.2;
        motion[1] += 0.5;
        motion[2] += (random_unit() * 2. - 1.) * 0.2;
        yaw = (random_unit() * 360.) as f32;
        if let Ok(fx) = effects::require() {
            fx.play_sound(
                world,
                v.position,
                "minecraft:entity.cod.flop",
                effects::SOUND_NEUTRAL,
                1.,
                1.,
            );
        }
    }
    e.change(&EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
    e.set_pitch(pitch_step(v.pitch, motion[1], s.gliding));
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            e,
            if s.gliding {
                "glide"
            } else if !wet && v.on_ground {
                "land"
            } else {
                ""
            },
            VARIANTS[s.variant.min(2)],
        );
    }
    // Native cod handles air depletion and dry-out damage between ticks.
    if let Ok(bytes) = serde_json::to_vec(&s) {
        m.set_state(e, &bytes);
    }
}

pub fn hurt(world: World<'_>, e: Entity<'_>, _: &str, _: f32, _: f32, _: f32) {
    if !mob_ai::require()
        .ok()
        .and_then(|ai| ai.damage_source())
        .is_some_and(|(id, _)| id >= 0)
    {
        return;
    }
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), e.view()) else {
        return;
    };
    let mut s = State::load(e);
    s.cooldown = 0;
    s.save(e);
    let range = [15., 7.5, 15.];
    let min = std::array::from_fn(|i| v.position[i] - range[i]);
    let max = std::array::from_fn(|i| v.position[i] + range[i]);
    for id in es.entities_matching(
        world,
        min,
        max,
        e.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        es.with_entity(world, id, |other| {
            if m.kind(other) == Some(KIND) {
                let mut state = State::load(other);
                state.cooldown = 0;
                state.save(other);
            }
        });
    }
}
fn spawned(_: World<'_>, e: Entity<'_>, _: u8, group: u64, claimed: bool) -> bool {
    let mut s = State::load(e);
    let mut groups = GROUPS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if claimed && let Some(&variant) = groups.get(&group) {
        s.variant = variant;
    } else {
        if groups.len() >= 256 {
            groups.pop_first();
        }
        groups.insert(group, s.variant);
    }
    s.save(e);
    true
}
fn surface_depth(y: i32) -> bool {
    (50..=63).contains(&y)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // Vanilla overworld sea level is 63; the ABI does not expose custom sea levels.
    surface_depth(check.position.y)
        && water(world, check.position)
        && water(
            world,
            Pos {
                y: check.position.y - 1,
                ..check.position
            },
        )
        && water(
            world,
            Pos {
                y: check.position.y + 1,
                ..check.position
            },
        )
        && super::config::spawn_allowed(KIND)
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(e, "alexsmobs:entities/flying_fish");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::Raycast)?;
    moddedmc_api::worldgen_lookup::require()?;
    mobs::require_fish_buckets()?.require_preserved_data()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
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
                ("minecraft:max_health", 6.),
                ("minecraft:movement_speed", f64::from(0.3_f32)),
                ("minecraft:attack_damage", 2.),
                ("minecraft:follow_range", 32.),
            ],
        },
    )?;
    let es = entities::require().map_err(missing)?;
    es.mob_geometry(reg, KIND, [0.6, 0.4, 0.34], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterAmbient,
            weight: 8,
            min_count: 3,
            max_count: 6,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    es.on_damage_accepted(reg, KIND, super::hurt)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    for (key, priority) in [(WATER, 1), (GLIDE, 2), (SWIM, 4)] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE,
            },
        )?;
    }
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Flying Fish",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    buckets.bind(reg, BUCKET, KIND)?;
    buckets.preserve_data(reg, BUCKET, BUCKET_STATE, bucket_released)?;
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
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_and_glide_follow_java_vector() {
        let motion = glide_motion([0., 0., 0.2], [3., 0., 4.], true, 0.5);
        assert!((motion[0] - 0.06).abs() < 1e-7);
        assert!((motion[1] - 0.5).abs() < 1e-7);
        assert!((motion[2] - 0.2).abs() < 1e-7);
        let next = glide_motion(motion, [3., 0., 4.], false, 0.);
        assert!((next[0] - 0.12).abs() < 1e-7);
        assert!((next[1] - motion[1]).abs() < 1e-7);
    }
    #[test]
    fn coincident_glide_sites_use_full_look_direction() {
        let surface = [1., 2., 3.];
        let face = glide_face(surface, surface, 90., -30.);
        let motion = glide_motion([0.; 3], face, false, 0.);
        assert!((motion[0] + 0.1 * 30_f64.to_radians().cos()).abs() < 1e-7);
        assert!((motion[2] - 0.05).abs() < 1e-7);
        let face = glide_face(surface, [2., 2., 3.], 90., -30.);
        assert!((face[0] - 1.).abs() < 1e-7);
        assert!(face[1].abs() < 1e-7);
    }
    #[test]
    fn cooldown_and_variant_persist() {
        let mut state = State {
            variant: 2,
            gliding: true,
            ..State::default()
        };
        assert!((50..125).contains(&state.cooldown));
        state.stop_glide(74);
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(restored.variant, 2);
        assert_eq!(restored.cooldown, 224);
        assert!(!restored.gliding);
        assert!(restored.surface.is_none());
    }
    #[test]
    fn pitch_and_surface_spawn_bounds() {
        assert_eq!(pitch_step(0., -1., true), -9.);
        assert_eq!(pitch_step(0., -1., false), 9.);
        assert!(!surface_depth(49));
        assert!(surface_depth(50));
        assert!(surface_depth(63));
        assert!(!surface_depth(64));
    }
}
