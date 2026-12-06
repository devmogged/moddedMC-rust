//! Frilled shark from Alex's Mobs 1.22.9 (EntityFrilledShark).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    items::{self, Item},
    mob_ai::{self, Goal, MobAiExtension, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:frilled_shark";
const BUCKET: &str = "alexsmobs:frilled_shark_bucket";
const BIOMES: &str = "minecraft:deep_ocean|minecraft:deep_cold_ocean|minecraft:deep_lukewarm_ocean|minecraft:deep_frozen_ocean";

fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}

fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    water(world, p) && water(world, Pos { y: p.y + 1, ..p })
}

// EntityFrilledShark.java:142-155 descends through any nonempty fluid.
fn initial_spawn_position(mut p: Pos, mut fluid_at: impl FnMut(Pos) -> Option<String>) -> [f64; 3] {
    while p.y > 1 && fluid_at(p).is_some_and(|id| id != "minecraft:empty") {
        p.y -= 1;
    }
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 1.,
        f64::from(p.z) + 0.5,
    ]
}

fn spawned(world: World<'_>, mob: Entity<'_>, reason: u8, _: u64, _: bool) -> bool {
    if reason == abi::natural_spawn_reason::NATURAL
        && let Some(v) = mob.view()
    {
        let at = initial_spawn_position(pos(v.position), |p| world.fluid_id(p));
        if entities::require().is_ok_and(|es| es.mob_spawn_clear(world, KIND, at)) {
            mob.set_position(at);
        }
    }
    false
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/frilled_shark");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    mobs::require_fish_buckets()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_custom_effects()?;
    mobs::require_presentation()?;
    mob_ai::require()?.require_extension(MobAiExtension::HurtFinal)?;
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
                ("minecraft:max_health", 20.),
                ("minecraft:armor", 0.),
                ("minecraft:attack_damage", 3.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.3, 0.4, 0.34], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterCreature,
            weight: 11,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "minecraft:entity.cod.hurt",
        "minecraft:entity.cod.death",
        "",
    )?;
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Frilled Shark",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    mobs::require_fish_buckets()
        .map_err(missing)?
        .bind(reg, BUCKET, KIND)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(WATER, 1), (MELEE, 2), (BOTTOM, 3), (SWIM, 4)] {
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
    ai.on_hurt_final(reg, KIND, hurt_final)?;
    effects::require()
        .map_err(missing)?
        .register_custom_effect(
            reg,
            BLEED,
            effects::EffectCategory::Harmful,
            0xed5151,
            &[],
            bleed,
        )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    attack: Option<u8>,
    last_hurt: Option<i32>,
    depressurized: bool,
    destinations: [Option<[f64; 3]>; 3],
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) {
        if let (Ok(m), Ok(bytes)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &bytes);
        }
    }
    fn advance_attack(&mut self) -> bool {
        let Some(tick) = self.attack else {
            return false;
        };
        self.attack = (tick + 1 < 17).then_some(tick + 1);
        tick == 12
    }
}

pub(super) const BLEED: &str = "alexsmobs:exsanguination";
pub const WATER: u64 = 63941;
pub const MELEE: u64 = 63942;
pub const BOTTOM: u64 = 63943;
pub const SWIM: u64 = 63944;

fn squid(kind: &str) -> bool {
    matches!(kind, "minecraft:squid" | "minecraft:glow_squid")
}
fn prey(kind: &str) -> Option<(u8, u64)> {
    match kind {
        "minecraft:squid" | "minecraft:glow_squid" => Some((2, 40)),
        "alexsmobs:mimic_octopus" => Some((2, 70)),
        "minecraft:cod" | "minecraft:salmon" | "minecraft:tropical_fish" => Some((3, 100)),
        "alexsmobs:blobfish" => Some((4, 70)),
        "minecraft:drowned" => Some((5, 4)),
        _ => None,
    }
}
fn kind(m: mobs::Mobs, e: Entity<'_>) -> &'static str {
    m.kind(e).unwrap_or_else(|| e.registry_id())
}
fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            (e.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| e.view().map(|v| (id, v.position)))
                .flatten()
        })
        .flatten()
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Ok(m), Ok(g), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob_ai::require_goal_control(),
        mob.view(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(16.);
    let valid = |e: Entity<'_>| {
        e.flags() & entities::ENTITY_ALIVE != 0
            && !m.allied(mob, e)
            && g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
            && e.view()
                .is_some_and(|t| super::pack2_items::distance(v.position, t.position) <= range)
    };
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hurt != Some(stamp)
    {
        s.last_hurt = Some(stamp);
        if es.with_entity(world, id, valid) == Some(true) {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if ai
        .target(mob)
        .is_some_and(|id| es.with_entity(world, id, valid) == Some(true))
    {
        return;
    }
    let rolls = [(2, 40), (2, 70), (3, 100), (4, 70), (5, 4)].map(|p| (p, super::random(p.1) == 0));
    if !rolls.iter().any(|r| r.1) {
        if ai.target(mob).is_some() {
            ai.set_target(world, mob, None);
        }
        return;
    }
    let mut best = None;
    for id in es.entities_in(
        world,
        v.position.map(|x| x - range),
        v.position.map(|x| x + range),
        mob.id(),
    ) {
        let Some(Some((priority, distance))) = es.with_entity(world, id, |e| {
            let p = prey(kind(m, e))?;
            if !rolls.iter().any(|&(r, enabled)| r == p && enabled) || !valid(e) {
                return None;
            }
            Some((
                p.0,
                super::pack2_items::distance(v.position, e.view()?.position),
            ))
        }) else {
            continue;
        };
        if best.is_none_or(|(p, d, _)| priority < p || (priority == p && distance < d)) {
            best = Some((priority, distance, id));
        }
    }
    ai.set_target(world, mob, best.map(|(_, _, id)| id));
}
fn bleed_damage(duration: i32, amplifier: u8) -> Option<f32> {
    (duration > 0 && duration % 20 == 0)
        .then_some((i32::from(amplifier) + 1).min(duration / 20) as f32)
}
fn bleed(world: World<'_>, e: Entity<'_>, instance: effects::EffectInstance) -> bool {
    if let Some(amount) = bleed_damage(instance.duration, instance.amplifier) {
        e.hurt("minecraft:magic", amount);
        if let (Ok(fx), Some(v)) = (effects::require(), e.view()) {
            fx.particles(
                world,
                "minecraft:damage_indicator",
                v.position,
                [0.5; 3],
                0.,
                3,
            );
        }
    }
    true
}
fn bite(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(es), Ok(m), Some(v), Some((id, _))) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
        target(world, mob),
    ) else {
        return;
    };
    let yaw = f64::from(v.yaw.to_radians());
    let mut motion = v.motion;
    motion[0] -= yaw.sin() * 0.06;
    motion[2] += yaw.cos() * 0.06;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
    let damage = mobs::require_lifecycle()
        .ok()
        .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
        .unwrap_or(3.);
    if ai.attack(world, mob, id, damage as f32) {
        es.with_entity(world, id, |e| {
            e.add_effect(BLEED, 60, 2, false, true);
            if squid(kind(m, e)) && super::random(15) == 0 {
                let nbt = super::MobNbt::from([
                    (
                        "id".into(),
                        fastnbt::Value::String("alexsmobs:serrated_shark_tooth".into()),
                    ),
                    ("count".into(), fastnbt::Value::Int(1)),
                ]);
                if let (Ok(st), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&nbt)) {
                    st.spawn(world, v.position, [0., 0.04, 0.], &bytes);
                }
            }
        });
    }
}
fn clearance(mut wet: impl FnMut(i32) -> bool) -> bool {
    (0..10).all(&mut wet)
}
fn kaiju(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("kamata kun") || name.contains("kamata-kun")
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(v) = mob.view() else { return };
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native_goal_kind::LOOK_AROUND, 5, 1., "");
    }
    choose_target(world, mob, &mut s);
    let p = pos(v.position);
    let wet = water(world, p);
    s.depressurized = !clearance(|dy| water(world, Pos { y: p.y + dy, ..p }));
    if wet {
        let mut motion = v.motion;
        motion[1] *= 0.8;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if s.advance_attack() {
        bite(world, mob);
    }
    if let Ok(presentation) = mobs::require_presentation() {
        let named = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.name(mob))
            .is_some_and(|name| kaiju(&name));
        let variant = match (named, s.depressurized) {
            (true, true) => "kaiju_depressurized",
            (true, false) => "kaiju",
            (false, true) => "depressurized",
            _ => "",
        };
        let pose = if s.attack.is_some() {
            "attack"
        } else if !wet {
            "land"
        } else {
            ""
        };
        presentation.set(world, mob, pose, variant);
    }
    s.save(mob);
}
fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
fn wander(world: World<'_>, p: Pos, bottom: bool) -> Option<[f64; 3]> {
    for _ in 0..10 {
        let offset = |r: i32| super::random((r * 2 + 1) as u64) as i32 - r;
        let mut q = Pos {
            x: p.x + offset(10),
            y: p.y + offset(7),
            z: p.z + offset(10),
        };
        if !water(world, q) {
            continue;
        }
        if bottom {
            while q.y > 1 && water(world, q) {
                q.y -= 1;
            }
            q.y += 1;
            for _ in 0..(1 + super::random(3)) {
                let up = Pos { y: q.y + 1, ..q };
                if !water(world, up) {
                    break;
                }
                q = up;
            }
        }
        if water(world, q) {
            return Some(center(q));
        }
    }
    None
}
fn find_water(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    for dx in -2..=2 {
        for dy in -2..=2 {
            for dz in -2..=2 {
                let q = Pos {
                    x: p.x + dx,
                    y: p.y + dy,
                    z: p.z + dz,
                };
                if water(world, q) {
                    return Some(center(q));
                }
            }
        }
    }
    None
}
fn melee_speed(distance: f64, kind: &str) -> f64 {
    if matches!(kind, "minecraft:drowned" | "minecraft:player") || distance >= 10. {
        1.
    } else if distance < 1.9 {
        0.8
    } else {
        0.6
    }
}

// The released suction effect originates at the front of the shark's body.
fn suction_particle_origin(position: [f64; 3], body_yaw: f32) -> [f64; 3] {
    let yaw = f64::from(body_yaw).to_radians();
    let radius = 1.3 * 0.8;
    [
        position[0] - yaw.sin() * radius,
        position[1] + 0.4 * 0.15,
        position[2] + yaw.cos() * radius,
    ]
}

pub fn owns(key: u64) -> bool {
    matches!(key, WATER | MELEE | BOTTOM | SWIM)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let p = pos(v.position);
    let wet = water(world, p);
    if key == MELEE {
        let selected = target(world, mob);
        match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => return selected.is_some(),
            goal_phase::STOP => ai.stop(mob),
            goal_phase::TICK => {
                if let (Some((id, at)), Ok(es), Ok(m)) =
                    (selected, entities::require(), mobs::require())
                {
                    let distance = super::pack2_items::distance(v.position, at);
                    if distance < 1.9 && s.attack.is_none() {
                        s.attack = Some(0);
                    }
                    es.with_entity(world, id, |e| {
                        let k = kind(m, e);
                        if (1.9..10.).contains(&distance) {
                            ai.look_at(mob, at);
                            if squid(k) {
                                let mut mouth = v.position;
                                mouth[1] -= e.eye_height().unwrap_or(0.);
                                let motion =
                                    std::array::from_fn(|i| (mouth[i] - at[i]) * 0.07_f32 as f64);
                                e.change(&EntityChange {
                                    mask: entities::SET_MOTION,
                                    motion,
                                    ..Default::default()
                                });
                                if let Ok(fx) = effects::require() {
                                    fx.particles(
                                        world,
                                        "minecraft:crit",
                                        suction_particle_origin(v.position, v.body_yaw),
                                        [0.1; 3],
                                        0.,
                                        1,
                                    );
                                }
                            }
                        }
                        ai.walk_to(mob, at, melee_speed(distance, k));
                    });
                }
            }
            _ => {}
        }
    } else {
        let index = match key {
            WATER => 0,
            BOTTOM => 1,
            SWIM => 2,
            _ => return false,
        };
        match phase {
            goal_phase::CAN_START => {
                let dest = match key {
                    WATER if !wet => find_water(world, p),
                    BOTTOM if wet && super::random(7) == 0 => wander(world, p, true),
                    SWIM if wet && super::random(3) == 0 => wander(world, p, false),
                    _ => None,
                };
                if let Some(at) = dest {
                    s.destinations[index] = Some(at);
                    s.save(mob);
                    return true;
                }
                return false;
            }
            goal_phase::CONTINUE => {
                return s.destinations[index].is_some_and(|at| {
                    (key != WATER || !wet)
                        && super::pack2_items::distance(v.position, at) > 0.6
                        && ai.navigating(mob)
                });
            }
            goal_phase::START => {
                if let Some(at) = s.destinations[index] {
                    ai.walk_to(mob, at, if key == WATER { 1. } else { 0.8 });
                }
            }
            goal_phase::STOP => {
                s.destinations[index] = None;
                ai.stop(mob);
            }
            _ => {}
        }
    }
    s.save(mob);
    false
}

// shortcut: host exposes final damage adjustment, not a pre-armour multiplier.
fn hurt_final(world: World<'_>, _: Entity<'_>, _: &str, amount: f32, _: bool, _: f32) -> f32 {
    let drowned = mob_ai::require()
        .ok()
        .and_then(|ai| ai.damage_source())
        .and_then(|(id, _)| {
            entities::require()
                .ok()?
                .with_entity(world, id, |e| e.registry_id() == "minecraft:drowned")
        })
        .unwrap_or(false);
    if drowned { amount * 0.5 } else { amount }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn natural_spawn_descends_through_all_nonempty_fluids() {
        let start = Pos { x: 2, y: 8, z: -3 };
        let at = initial_spawn_position(start, |p| {
            Some(
                match p.y {
                    7..=8 => "minecraft:water",
                    5..=6 => "minecraft:lava",
                    _ => "minecraft:empty",
                }
                .into(),
            )
        });
        assert!((at[1] - 5.).abs() < f64::EPSILON);
        let at = initial_spawn_position(start, |_| Some("minecraft:water".into()));
        assert!((at[1] - 2.).abs() < f64::EPSILON);
    }

    #[test]
    fn attack_has_one_strike_at_twelve_and_ends_at_seventeen() {
        let mut state = State {
            attack: Some(0),
            ..Default::default()
        };
        for tick in 0..17 {
            assert_eq!(state.advance_attack(), tick == 12);
        }
        assert!(state.attack.is_none());
        assert!(!state.advance_attack());
    }
    #[test]
    fn bleeding_damage_and_pressure_match_source() {
        assert_eq!(bleed_damage(60, 2), Some(3.));
        assert_eq!(bleed_damage(40, 2), Some(2.));
        assert_eq!(bleed_damage(20, 2), Some(1.));
        assert_eq!(bleed_damage(59, 2), None);
        assert_eq!(bleed_damage(0, 2), None);
        assert!(clearance(|_| true));
        assert!(!clearance(|dy| dy != 9));
        assert!(kaiju("Kamata-Kun"));
        assert!(!kaiju("Shark"));
    }
    #[test]
    fn suction_particles_follow_the_sharks_body_heading() {
        let forward = suction_particle_origin([4., 10., 8.], 0.);
        assert!((forward[0] - 4.).abs() < 1e-9);
        assert!((forward[1] - 10.06).abs() < 1e-9);
        assert!((forward[2] - 9.04).abs() < 1e-9);
        let turned = suction_particle_origin([4., 10., 8.], 90.);
        assert!((turned[0] - 2.96).abs() < 1e-9);
        assert!((turned[2] - 8.).abs() < 1e-9);
    }

    #[test]
    fn prey_priorities_and_melee_speed() {
        assert_eq!(prey("minecraft:squid"), Some((2, 40)));
        assert_eq!(prey("alexsmobs:mimic_octopus"), Some((2, 70)));
        assert_eq!(prey("minecraft:cod"), Some((3, 100)));
        assert_eq!(prey("alexsmobs:blobfish"), Some((4, 70)));
        assert_eq!(prey("minecraft:drowned"), Some((5, 4)));
        assert_eq!(prey("minecraft:pufferfish"), None);
        assert_eq!(melee_speed(1.8, "minecraft:cod"), 0.8);
        assert_eq!(melee_speed(1.9, "minecraft:cod"), 0.6);
        assert_eq!(melee_speed(10., "minecraft:cod"), 1.);
        assert_eq!(melee_speed(1., "minecraft:drowned"), 1.);
    }
}
