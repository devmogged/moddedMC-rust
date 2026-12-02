//! Alex's Mobs 1.22.9 cachalot whale.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:cachalot_whale";
const BIOMES: &str = "minecraft:cold_ocean|minecraft:deep_cold_ocean|minecraft:frozen_ocean|minecraft:deep_frozen_ocean|minecraft:lukewarm_ocean|minecraft:deep_ocean|minecraft:deep_lukewarm_ocean|alexscaves:abyssal_chasm";

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct State {
    air: i32,
    albino: bool,
    sleeping: bool,
    beached: bool,
    eyes_wet: bool,
    spout: u8,
    swim_target: Option<[f64; 3]>,
    charge: u8,
    cooldown: u8,
    last_attacker: Option<(i32, i32)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            air: 4000,
            albino: false,
            sleeping: false,
            beached: false,
            eyes_wet: false,
            spout: 0,
            swim_target: None,
            charge: 0,
            cooldown: 0,
            last_attacker: None,
        }
    }
}

impl State {
    fn update_air(&mut self, wet: bool) {
        if wet {
            self.air -= 1;
        } else {
            if self.eyes_wet && self.spout == 0 && self.air < 2000 {
                self.spout = 20 + random(10) as u8;
            }
            self.air = 4000;
        }
        self.eyes_wet = wet;
    }
}

fn pos(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}

fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn surface(world: World<'_>, mut p: Pos) -> Pos {
    while p.y < 255 && water(world, p) {
        p.y += 1;
    }
    p
}

fn air_block(world: World<'_>, p: Pos) -> bool {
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

fn swim_target(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    if random(10) < 3 {
        let top = surface(world, p);
        if air_block(world, top)
            && air_block(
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
        let r = if i == 0 { 24 } else { 10 };
        let offset = |n: i32| random((2 * n + 1) as u64) as i32 - n;
        let mut q = Pos {
            x: p.x + offset(r),
            y: p.y + offset(3),
            z: p.z + offset(r),
        };
        if !water(world, q) {
            continue;
        }
        if !water(world, Pos { y: q.y + 1, ..q }) {
            q.y -= 2;
        } else if !water(world, Pos { y: q.y + 2, ..q }) {
            q.y -= 3;
        }
        if water(world, q) {
            return Some(center(q));
        }
    }
    None
}

fn sleeping_time(ticks: i64) -> bool {
    let t = ticks.rem_euclid(24000);
    t > 18000 && t < 22812
}

fn nearest(
    world: World<'_>,
    e: Entity<'_>,
    radius: f64,
    predicate: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let es = entities::require().ok()?;
    let at = e.view()?.position;
    es.entities_in(
        world,
        at.map(|x| x - radius),
        at.map(|x| x + radius),
        e.id(),
    )
    .into_iter()
    .filter_map(|id| {
        es.with_entity(world, id, |other| {
            let p = other.view()?.position;
            (distance(at, p) <= radius * radius && predicate(other)).then_some((id, p))
        })
        .flatten()
    })
    .min_by(|a, b| distance(at, a.1).total_cmp(&distance(at, b.1)))
}

fn prey(kind: &str) -> bool {
    matches!(
        kind,
        "alexsmobs:mimic_octopus"
            | "alexsmobs:giant_squid"
            | "minecraft:squid"
            | "minecraft:glow_squid"
    )
}

fn direction(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    let length = distance(from, to).sqrt().max(0.001);
    std::array::from_fn(|i| (to[i] - from[i]) / length)
}

fn drop_tooth(world: World<'_>, at: [f64; 3]) {
    use fastnbt::Value;
    let stack: super::MobNbt = [
        (
            "id".into(),
            Value::String("alexsmobs:cachalot_whale_tooth".into()),
        ),
        ("count".into(), Value::Int(1)),
    ]
    .into_iter()
    .collect();
    if let (Ok(s), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&stack)) {
        s.spawn(world, at, [0., 0.04, 0.], &bytes);
    }
}

fn attack_target(world: World<'_>, e: Entity<'_>, id: i32) -> Option<([f64; 3], bool)> {
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return None;
    };
    es.with_entity(world, id, |target| {
        let v = target.view()?;
        if !valid_target(m, target) || distance(e.view()?.position, v.position) > 32. * 32. {
            return None;
        }
        Some((v.position, target.type_id() == "minecraft:player"))
    })
    .flatten()
}

fn valid_target(m: mobs::Mobs, target: Entity<'_>) -> bool {
    !m.game_mode(target)
        .is_some_and(|mode| matches!(mode, 1 | 3))
        && !m.health(target).is_some_and(|(health, _)| health <= 0.)
}

pub fn hurt_allowed(damage: &str) -> bool {
    // The vanilla dolphin carrier dries out on land; the whale can beach indefinitely.
    damage != "minecraft:dry_out"
}

pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), e.view()) else {
        return;
    };
    let stored = m.state(e);
    let mut s: State = stored
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    if stored.is_none() {
        s.albino = random(100) == 0;
        if s.albino
            && let Ok(h) = mobs::require_health()
        {
            h.set_attribute(e, "minecraft:max_health", 230.);
            h.set_attribute(e, "minecraft:attack_damage", 45.);
            h.set(e, 230.);
            m.make_persistent(e);
        }
    }
    if e.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(e, native_goal_kind::LOOK_AROUND, 5, 1., "");
        g.add(
            e,
            native_goal_kind::LOOK_AT_ENTITY,
            6,
            20.,
            "minecraft:player",
        );
    }
    let p = pos(v.position);
    let wet = water(world, p);
    let baby = m.age(e).is_some_and(|age| age < 0);
    let eyes_wet = water(
        world,
        pos([
            v.position[0],
            v.position[1] + if baby { 1.7 } else { 3.4 },
            v.position[2],
        ]),
    );
    s.update_air(eyes_wet);
    // The dolphin carrier has its own air rules. Keep the whale's 4000-tick
    // counter in mod state and suppress carrier drowning via its air supply.
    e.set_air_supply(4000);
    if s.air <= -20 {
        s.air = 0;
        e.hurt("minecraft:drown", 2.);
    }
    if e.age().is_some_and(|age| age % 200 == 0) {
        m.heal(e, 2.);
    }
    if v.on_ground && !wet {
        s.beached = true;
    } else if eyes_wet {
        s.beached = false;
    }
    let attacker = ai.last_hurt_by(e);
    if attacker.is_some() && attacker != s.last_attacker {
        s.last_attacker = attacker;
        if let Some((id, _)) = attacker
            && attack_target(world, e, id).is_some()
        {
            if !baby {
                ai.set_target(world, e, Some(id));
            }
            if let Ok(es) = entities::require() {
                for other in es.entities_in(
                    world,
                    v.position.map(|x| x - 32.),
                    v.position.map(|x| x + 32.),
                    e.id(),
                ) {
                    es.with_entity(world, other, |ally| {
                        if m.kind(ally) == Some(KIND)
                            && m.age(ally).is_none_or(|age| age >= 0)
                            && ai.target(ally).is_none()
                        {
                            ai.set_target(world, ally, Some(id));
                        }
                    });
                }
            }
        }
    }
    if let Some(id) = ai.target(e)
        && attack_target(world, e, id).is_none()
    {
        ai.set_target(world, e, None);
    }
    s.sleeping = wet
        && !s.beached
        && ai.target(e).is_none()
        && world.day_time().is_some_and(|t| sleeping_time(t.ticks));
    if !s.sleeping
        && !s.beached
        && ai.target(e).is_none()
        && random(30) == 0
        && let Some((id, _)) = nearest(world, e, 32., |other| {
            prey(m.kind(other).unwrap_or_else(|| other.type_id())) && valid_target(m, other)
        })
    {
        ai.set_target(world, e, Some(id));
    }
    s.cooldown = s.cooldown.saturating_sub(1);
    m.set_no_gravity(e, wet);
    let mut motion = v.motion;
    if wet {
        motion = motion.map(|x| x * 0.9);
    }
    if s.beached {
        ai.stop(e);
        motion[0] *= 0.5;
        motion[2] *= 0.5;
    } else if s.spout > 0 {
        ai.stop(e);
        s.spout -= 1;
        motion = [0.; 3];
    } else if wet && s.air < 140 {
        let top = surface(world, p);
        ai.walk_to(e, [top.x as f64, (top.y - 1) as f64, top.z as f64], 0.7);
        if eyes_wet {
            motion[1] += 0.05;
        }
    } else if s.sleeping {
        ai.stop(e);
        if eyes_wet && s.air < 200 {
            motion[1] += 0.06;
        } else if (surface(world, p).y as f64 - v.position[1]) < if baby { 7. } else { 12. } {
            motion[1] -= 0.06;
        }
    } else if let Some(id) = ai.target(e)
        && let Some((at, player)) = attack_target(world, e, id)
    {
        ai.look_at(e, at);
        if s.cooldown == 0 {
            // shortcut: no returning echolocation projectile or multipart head hitbox yet.
            // The core charge uses the registered body and the original charge timing.
            s.charge = s.charge.saturating_add(1).min(10);
            if wet && water(world, pos(at)) && distance(v.position, at) >= 4. {
                let dir = direction(v.position, at);
                motion = std::array::from_fn(|i| v.motion[i] * 0.8 + dir[i] * 0.5);
            }
            ai.walk_to(e, at, 1.);
            if s.charge > 4 && distance(v.position, at) < 81. {
                ai.attack(world, e, id, if s.albino { 45. } else { 30. });
                s.cooldown = if player { 30 } else { 100 };
                s.charge = 0;
                if random(10) == 0 {
                    drop_tooth(world, v.position);
                }
            }
        } else {
            s.charge = 0;
        }
    } else if wet && ai.target(e).is_none() {
        s.charge = 0;
        if baby
            && let Some((_, at)) = nearest(world, e, 32., |other| {
                m.kind(other) == Some(KIND) && m.age(other).is_none_or(|age| age >= 0)
            })
            && distance(v.position, at) >= 100.
        {
            s.swim_target = None;
            if e.age().is_some_and(|age| age % 10 == 0) || !ai.navigating(e) {
                ai.walk_to(e, at, 1.1);
            }
        } else {
            if s.swim_target
                .is_some_and(|at| distance(at, v.position) < 1.)
            {
                s.swim_target = None;
            }
            if s.swim_target.is_none() && random(10) == 0 {
                s.swim_target = swim_target(world, p);
            }
            if let Some(at) = s.swim_target {
                // shortcut: use the carrier's water navigation rather than Forge's
                // AnimalSwimMoveControllerSink.
                if !ai.navigating(e) && !ai.walk_to(e, at, 0.6) {
                    s.swim_target = None;
                }
            }
        }
    }
    if wet && !eyes_wet && s.air > 140 && s.spout == 0 {
        motion[1] -= 0.06;
    }
    e.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
    if let Ok(bytes) = serde_json::to_vec(&s) {
        m.set_state(e, &bytes);
    }
}

fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let mut up = check.position;
    if !water(world, up) {
        return false;
    }
    // shortcut: sea level is not exposed; vanilla ocean sea level is 63.
    while up.y < 78 && water(world, up) {
        up.y += 1;
    }
    up.y < 78 && world.can_see_sky(up)
}

fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(e, "alexsmobs:entities/cachalot_whale");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    content::require()?.require_extension(WorldExtension::Survival)?;
    mobs::require_health()?.require_attributes()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:dolphin",
            attributes: &[
                ("minecraft:max_health", 160.),
                ("minecraft:knockback_resistance", 1.),
                ("minecraft:follow_range", 32.),
                ("minecraft:movement_speed", 1.2_f32 as f64),
                ("minecraft:attack_damage", 30.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [9., 4., 3.4], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterCreature,
            weight: 2,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(reg, KIND)?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, KIND, super::hurt_veto)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:cachalot_whale_idle",
        "alexsmobs:cachalot_whale_hurt",
        "alexsmobs:cachalot_whale_hurt",
        "",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_refills_and_spouts_only_after_half_capacity() {
        let mut s = State::default();
        for _ in 0..2000 {
            s.update_air(true);
        }
        assert_eq!(s.air, 2000);
        s.update_air(false);
        assert_eq!(s.spout, 0);
        assert_eq!(s.air, 4000);
        for _ in 0..2001 {
            s.update_air(true);
        }
        s.update_air(false);
        assert!((20..=29).contains(&s.spout));
        assert_eq!(s.air, 4000);
    }

    #[test]
    fn sleep_window_and_target_set() {
        assert!(!sleeping_time(18000));
        assert!(sleeping_time(18001));
        assert!(sleeping_time(22811));
        assert!(!sleeping_time(22812));
        assert!(sleeping_time(42001));
        assert!(prey("minecraft:glow_squid"));
        assert!(prey("alexsmobs:giant_squid"));
        assert!(!prey("minecraft:player"));
        assert!(!prey(KIND));
    }

    #[test]
    fn charge_direction_is_normalized() {
        assert_eq!(direction([0.; 3], [3., 4., 0.]), [0.6, 0.8, 0.]);
        assert_eq!(direction([0.; 3], [0.; 3]), [0.; 3]);
    }
}
