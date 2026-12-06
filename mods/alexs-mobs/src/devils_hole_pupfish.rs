//! Devil's hole pupfish from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:devils_hole_pupfish";
const BUCKET: &str = "alexsmobs:devils_hole_pupfish_bucket";
pub const WATER: u64 = 0x5055_5001;
pub const MOSS: u64 = 0x5055_5002;
pub const CHASE: u64 = 0x5055_5003;
pub const SWIM: u64 = 0x5055_5004;

#[derive(Debug, Serialize, Deserialize)]
struct State {
    scale: f32,
    baby_age: i32,
    breed: bool,
    chase_cooldown: u32,
    chase_delay: u32,
    partner: Option<[u8; 16]>,
    driver: bool,
    chase_time: u32,
    feed_delay: u32,
    feed_time: u32,
    feed_limit: u32,
    destination: Option<[i32; 3]>,
    water_destination: Option<[i32; 3]>,
    swim_destination: Option<[i32; 3]>,
    air: i32,
}
impl Default for State {
    fn default() -> Self {
        Self {
            scale: 0.65 + unit() as f32 * 0.35,
            baby_age: 0,
            breed: false,
            chase_cooldown: 0,
            chase_delay: 50,
            partner: None,
            driver: false,
            chase_time: 0,
            feed_delay: 70,
            feed_time: 0,
            feed_limit: 0,
            destination: None,
            water_destination: None,
            swim_destination: None,
            air: 600,
        }
    }
}
const BUCKET_STATE: &str = "alexsmobs:devils_hole_pupfish";

fn bucket_released(mob: Entity<'_>) {
    if let Some(state) = super::fish_bucket::load::<State>(mob, BUCKET_STATE) {
        State {
            scale: state.scale,
            baby_age: state.baby_age,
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
    fn feed(&mut self, reward: bool, breed: bool) -> Option<bool> {
        self.feed_time += 1;
        if self.feed_time <= self.feed_limit {
            return None;
        }
        self.destination = None;
        self.breed |= breed && self.baby_age >= 0;
        Some(reward)
    }
    fn end_chase(&mut self, roll: u64, delay: u64) {
        self.partner = None;
        self.chase_time = 0;
        self.chase_cooldown = 100 + roll as u32;
        self.chase_delay = 50 + delay as u32;
    }
    fn air_tick(&mut self, wet: bool) -> bool {
        if wet {
            self.air = 600;
        } else {
            self.air -= 1;
        }
        if self.air <= -20 {
            self.air = 0;
            true
        } else {
            false
        }
    }
}
fn unit() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}
fn pos(a: [f64; 3]) -> Pos {
    Pos {
        x: a[0].floor() as i32,
        y: a[1].floor() as i32,
        z: a[2].floor() as i32,
    }
}
fn array(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}
fn point(a: [i32; 3]) -> Pos {
    Pos {
        x: a[0],
        y: a[1],
        z: a[2],
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn direction(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let length = dist(a, b).sqrt();
    if length < 1e-8 {
        [0.; 3]
    } else {
        std::array::from_fn(|i| (b[i] - a[i]) / length)
    }
}
fn water(w: World<'_>, p: Pos) -> bool {
    matches!(
        w.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn wet(w: World<'_>, e: Entity<'_>, at: Pos) -> bool {
    e.water_contact().map_or_else(|| water(w, at), |c| c.0)
}
fn moss(w: World<'_>, p: Pos) -> bool {
    let mut states = [0];
    w.read(&[p], &mut states)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(states[0]))
            .is_some_and(|s| {
                tags::require().is_ok_and(|t| {
                    t.contains(
                        "block",
                        "alexsmobs:pupfish_eatables",
                        s.split('[').next().unwrap_or(&s),
                    )
                })
            })
}
fn moss_site(w: World<'_>, e: Entity<'_>, at: [f64; 3]) -> Option<Pos> {
    let p = pos(at);
    let eye = [at[0], at[1] + e.eye_height().unwrap_or(0.34), at[2]];
    find_moss_site(p, |q| {
        moss(w, q)
            && w.raycast(eye, center(q), Some(e.id()))
                .is_some_and(|(b, _)| b == Some(q))
    })
}

// EntityDevilsHolePupfish.java:553–560 visits 0, +1, -1, +2, -2, ...
fn ring_offset(index: i32) -> i32 {
    if index % 2 == 0 {
        -index / 2
    } else {
        (index + 1) / 2
    }
}

fn find_moss_site(p: Pos, mut eligible: impl FnMut(Pos) -> bool) -> Option<Pos> {
    for dy in -9..=1 {
        for r in 0_i32..16 {
            for dx in (0..=2 * r).map(ring_offset) {
                let first = if dx.abs() < r { 2 * r - 1 } else { 0 };
                for dz in (first..=2 * r).map(ring_offset) {
                    let q = Pos {
                        x: p.x + dx,
                        y: p.y + dy,
                        z: p.z + dz,
                    };
                    if eligible(q) {
                        return Some(q);
                    }
                }
            }
        }
    }
    None
}
fn swim_site(w: World<'_>, p: Pos) -> Option<Pos> {
    for _ in 0..15 {
        let q = Pos {
            x: p.x + random(11) as i32 - 5,
            y: p.y + random(7) as i32 - 3,
            z: p.z + random(11) as i32 - 5,
        };
        if water(w, q) {
            return Some(q);
        }
    }
    None
}
fn reward(w: World<'_>, at: [f64; 3]) {
    let nbt = super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:slime_ball".into()),
        ),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    if let (Ok(s), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&nbt)) {
        s.spawn(w, at, [0., 0.04, 0.], &bytes);
    }
}

pub fn tick(w: World<'_>, e: Entity<'_>) {
    let Some(v) = e.view() else {
        return;
    };
    let mut s = State::load(e);
    if e.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(e, native_goal_kind::ESCAPE_DANGER, 4, 1., "");
    }
    if e.attribute_value("minecraft:scale")
        .is_some_and(|value| (value - f64::from(s.scale)).abs() > 1e-6)
        && let Ok(health) = mobs::require_health()
    {
        health.set_attribute(e, "minecraft:scale", f64::from(s.scale));
    }
    s.chase_cooldown = s.chase_cooldown.saturating_sub(1);
    if s.baby_age < 0 {
        s.baby_age += 1;
    }
    let in_water = wet(w, e, pos(v.position));
    // Keep the carrier's native air above its damage threshold; the source has a
    // 600-tick reserve followed by 2 dry-out damage every 20 ticks.
    e.set_air_supply(s.air.max(1));
    if s.air_tick(in_water) {
        e.hurt("minecraft:dry_out", 2.);
    }
    if s.feed_time == 0 {
        e.set_pitch(-(v.motion[1] as f32 * 2.2).to_degrees());
    }
    // The cod carrier supplies native out-of-water flop and swimming physics.
    s.save(e);
}
fn partner(w: World<'_>, m: mobs::Mobs, e: Entity<'_>, s: &State) -> Option<i32> {
    let id = m.by_uuid(w, &s.partner?)?;
    let es = entities::require().ok()?;
    es.with_entity(w, id, |other| {
        m.kind(other) == Some(KIND)
            && m.health(other).is_some_and(|(hp, _)| hp > 0.)
            && State::load(other).partner == m.uuid(e)
    })
    .unwrap_or(false)
    .then_some(id)
}
fn find_partner(w: World<'_>, m: mobs::Mobs, e: Entity<'_>, at: [f64; 3]) -> Option<i32> {
    let es = entities::require().ok()?;
    let min = [at[0] - 10., at[1] - 8., at[2] - 10.];
    let max = [at[0] + 10., at[1] + 8., at[2] + 10.];
    es.entities_in(w, min, max, e.id())
        .into_iter()
        .filter_map(|id| {
            es.with_entity(w, id, |o| {
                if m.kind(o) != Some(KIND) || !m.health(o).is_some_and(|(hp, _)| hp > 0.) {
                    return None;
                }
                let other = State::load(o);
                (other.partner.is_none() && other.chase_cooldown == 0)
                    .then(|| (id, dist(at, o.view().map_or(at, |v| v.position))))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}
pub fn owns(key: u64) -> bool {
    matches!(key, WATER | MOSS | CHASE | SWIM)
}
pub fn goal(phase: u32, key: u64, w: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        e.view(),
    ) else {
        return false;
    };
    let mut s = State::load(e);
    let p = pos(v.position);
    let in_water = wet(w, e, p);
    let result = match (key, phase) {
        (MOSS, goal_phase::CAN_START) => {
            if !in_water {
                false
            } else if s.feed_delay > 0 {
                s.feed_delay -= 1;
                false
            } else {
                s.feed_delay = 200 + random(150) as u32;
                s.destination = moss_site(w, e, v.position).map(array);
                s.destination.is_some()
            }
        }
        (MOSS, goal_phase::START) => {
            s.feed_limit = 60 + random(60) as u32;
            false
        }
        (MOSS, goal_phase::CONTINUE) => s
            .destination
            .is_some_and(|d| moss(w, point(d)) && dist(v.position, center(point(d))) < 256.),
        (MOSS, goal_phase::TICK) => {
            if let Some(d) = s.destination {
                let target = center(point(d));
                ai.walk_to(e, target, 1.);
                if dist(v.position, target) < 1.15 {
                    ai.look_at(e, target);
                    let dir = direction(v.position, target);
                    e.change(&abi::EntityChange {
                        mask: abi::SET_MOTION,
                        motion: std::array::from_fn(|i| v.motion[i] + dir[i] * 0.1),
                        ..Default::default()
                    });
                    if random(2) == 0
                        && let Ok(fx) = effects::require()
                    {
                        let mut states = [0];
                        if w.read(&[point(d)], &mut states) {
                            let mouth = std::array::from_fn(|i| {
                                v.position[i] + dir[i] * f64::from(s.scale) * 0.4
                            });
                            fx.particles_with_options(
                                w,
                                "minecraft:block",
                                mouth,
                                [0.02, 0.1, 0.02],
                                0.02,
                                4 + random(2) as u32,
                                effects::ParticleOption::Block(states[0]),
                                None,
                            );
                        }
                    }
                    if let Some(true) = s.feed(random(3) == 0, random(3) == 0) {
                        reward(w, v.position);
                    }
                }
            }
            false
        }
        (MOSS, goal_phase::STOP) => {
            s.destination = None;
            s.feed_time = 0;
            ai.stop(e);
            false
        }
        (CHASE, goal_phase::CAN_START) => {
            if !in_water || s.chase_cooldown > 0 {
                false
            } else if partner(w, m, e, &s).is_some() {
                true
            } else {
                s.partner = None;
                if s.chase_delay > 0 {
                    s.chase_delay -= 1;
                    false
                } else {
                    s.chase_delay = 50 + random(50) as u32;
                    if let Some(id) = find_partner(w, m, e, v.position) {
                        es.with_entity(w, id, |o| {
                            if let (Some(ours), Some(theirs)) = (m.uuid(e), m.uuid(o)) {
                                let mut other = State::load(o);
                                s.partner = Some(theirs);
                                s.driver = true;
                                other.partner = Some(ours);
                                other.driver = false;
                                other.save(o);
                            }
                        });
                    }
                    s.partner.is_some()
                }
            }
        }
        (CHASE, goal_phase::START) => {
            s.chase_time = 0;
            false
        }
        (CHASE, goal_phase::CONTINUE) => s.chase_time < 600 && partner(w, m, e, &s).is_some(),
        (CHASE, goal_phase::TICK) => {
            s.chase_time += 1;
            if s.driver
                && let Some(id) = partner(w, m, e, &s)
            {
                es.with_entity(w, id, |o| {
                    if let Some(other) = o.view() {
                        let speed = 1.2 + unit() * 0.45;
                        ai.walk_to(e, other.position, speed);
                        let jitter = other.position.map(|x| x + unit() - 0.5);
                        let dir = direction(v.position, jitter);
                        let length = 2. + unit() * 2.;
                        ai.walk_to(
                            o,
                            std::array::from_fn(|i| other.position[i] + dir[i] * length),
                            0.2 + speed * 0.7,
                        );
                        if random(50) == 0 {
                            s.driver = false;
                            let mut state = State::load(o);
                            state.driver = true;
                            state.save(o);
                        }
                    }
                });
            }
            false
        }
        (CHASE, goal_phase::STOP) => {
            if let Some(id) = partner(w, m, e, &s) {
                es.with_entity(w, id, |o| {
                    let mut other = State::load(o);
                    if (s.breed || other.breed)
                        && let Some(baby) = m.spawn(w, KIND, v.position)
                    {
                        es.with_entity(w, baby, |b| {
                            let state = State {
                                baby_age: -24000,
                                ..Default::default()
                            };
                            state.save(b);
                            m.make_persistent(b);
                        });
                        s.breed = false;
                        other.breed = false;
                    }
                    other.end_chase(random(100), random(20));
                    other.save(o);
                });
            }
            s.end_chase(random(100), random(20));
            ai.stop(e);
            false
        }
        (WATER | SWIM, goal_phase::CAN_START) => {
            let should = if key == WATER {
                !in_water && v.on_ground
            } else {
                in_water && random(12) == 0
            };
            if should {
                let site = swim_site(w, p).map(array);
                if key == WATER {
                    s.water_destination = site;
                } else {
                    s.swim_destination = site;
                }
                site.is_some()
            } else {
                false
            }
        }
        (WATER | SWIM, goal_phase::START) => {
            if let Some(d) = if key == WATER {
                s.water_destination
            } else {
                s.swim_destination
            } {
                ai.walk_to(e, center(point(d)), 1.);
            }
            false
        }
        (WATER | SWIM, goal_phase::CONTINUE) => {
            (if key == WATER {
                s.water_destination.is_some() && !in_water
            } else {
                s.swim_destination.is_some() && in_water
            }) && e.navigation_state().is_some_and(|n| !n.done)
        }
        (WATER | SWIM, goal_phase::STOP) => {
            if key == WATER {
                s.water_destination = None;
            } else {
                s.swim_destination = None;
            }
            ai.stop(e);
            false
        }
        _ => false,
    };
    s.save(e);
    result
}

pub fn spawn_rule(_: World<'_>, _: &SpawnCheck<'_>) -> bool {
    // shortcut: Java selects exactly one chunk per world using the noise generator,
    // world seed and persisted world data. The current ABI cannot query that
    // generator's unloaded water columns. Fail closed rather than spawn this rare
    // species in every cave. Spawn eggs and buckets remain available.
    false
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(e);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?;
    mobs::require_lifecycle()?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_fish_buckets()?.require_preserved_data()?;
    stacks::require()?;
    tags::require()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_particle_options()?;
    mob_ai::require_goal_control()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    content::require()?.require_extension(WorldExtension::Raycast)?;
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
                ("minecraft:max_health", 2.),
                ("minecraft:movement_speed", 0.34_f32 as f64),
                ("minecraft:attack_damage", 2.),
                ("minecraft:follow_range", 32.),
                ("minecraft:scale", 1.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.6, 0.4, 0.34], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "#minecraft:is_overworld",
            category: SpawnCategory::WaterAmbient,
            weight: 23,
            min_count: 5,
            max_count: 12,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(WATER, 1), (MOSS, 2), (CHASE, 3), (SWIM, 5)] {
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
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:devils_hole_pupfish_hurt",
        "alexsmobs:devils_hole_pupfish_hurt",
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
            display_name: "Bucket of Devil's Hole Pupfish",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    buckets.bind(reg, BUCKET, KIND)?;
    buckets.preserve_data(reg, BUCKET, BUCKET_STATE, bucket_released)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moss_search_uses_java_ring_order() {
        let origin = Pos {
            x: 10,
            y: 20,
            z: 30,
        };
        let mut visited = Vec::new();
        let found = find_moss_site(origin, |q| {
            visited.push(array(q));
            q.x == 10 && q.y == 11 && q.z != 30
        });
        assert_eq!(found.map(array), Some([10, 11, 31]));
        assert_eq!(visited, vec![[10, 11, 30], [10, 11, 31]]);

        let mut ring = Vec::new();
        let missing = find_moss_site(origin, |q| {
            if q.y == 11 && (q.x - 10).abs().max((q.z - 30).abs()) == 1 {
                ring.push([q.x - 10, q.z - 30]);
            }
            false
        });
        assert!(missing.is_none());
        assert_eq!(
            ring,
            vec![
                [0, 1],
                [0, -1],
                [1, 0],
                [1, 1],
                [1, -1],
                [-1, 0],
                [-1, 1],
                [-1, -1]
            ]
        );
    }
    #[test]
    fn food_duration_reward_and_baby_gate() {
        let mut s = State {
            feed_limit: 60,
            baby_age: -1,
            destination: Some([1, 2, 3]),
            ..Default::default()
        };
        for _ in 0..60 {
            assert_eq!(s.feed(true, true), None);
        }
        assert_eq!(s.feed(true, true), Some(true));
        assert!(!s.breed);
        assert!(s.destination.is_none());
        s.baby_age = 0;
        assert_eq!(s.feed(false, true), Some(false));
        assert!(s.breed);
        let tag: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/tags/block/pupfish_eatables.json"
        ))
        .unwrap();
        assert_eq!(
            tag["values"],
            serde_json::json!([
                "minecraft:moss_block",
                "minecraft:moss_carpet",
                "minecraft:mossy_cobblestone",
                "minecraft:mossy_stone_bricks"
            ])
        );
    }
    #[test]
    fn air_and_chase_cooldowns() {
        let mut s = State::default();
        for _ in 0..619 {
            assert!(!s.air_tick(false));
        }
        assert!(s.air_tick(false));
        for _ in 0..19 {
            assert!(!s.air_tick(false));
        }
        assert!(s.air_tick(false));
        assert!(!s.air_tick(true));
        assert_eq!(s.air, 600);
        s.end_chase(99, 19);
        assert_eq!((s.chase_cooldown, s.chase_delay), (199, 69));
    }
    #[test]
    fn stored_state_roundtrips_breeding_and_age() {
        let s = State {
            baby_age: -24000,
            breed: true,
            ..Default::default()
        };
        assert!((0.65..1.).contains(&s.scale));
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.baby_age, -24000);
        assert!(restored.breed);
        assert!((restored.scale - s.scale).abs() < 1e-6);
    }
}
