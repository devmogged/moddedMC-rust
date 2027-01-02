//! Frilled shark from Alex's Mobs 1.22.9 (EntityFrilledShark).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, MobAiExtension, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:frilled_shark";
const BUCKET: &str = "alexsmobs:frilled_shark_bucket";
const BUCKET_STATE: &str = "alexsmobs:frilled_shark";
const BIOMES: &str = "minecraft:deep_ocean|minecraft:deep_cold_ocean|minecraft:deep_lukewarm_ocean|minecraft:deep_frozen_ocean";

fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}

fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    water(world, p) && water(world, Pos { y: p.y + 1, ..p }) && super::config::spawn_allowed(KIND)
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
    mobs::require_fish_buckets()?.require_preserved_data()?;
    entities::require()?.require_extension(entities::EntitiesExtension::Data)?;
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
    super::fish_bucket::register_cod_carrier(reg, BUCKET, "Bucket of Frilled Shark")?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    buckets.bind(reg, BUCKET, KIND)?;
    buckets.preserve_data(reg, BUCKET, BUCKET_STATE, bucket_released)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: MELEE,
            priority: 2,
            controls: goal_control::MOVE,
        },
    )?;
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

// EntityFrilledShark.addAdditionalSaveData: FromBucket is handled by the
// carrier. A suspended attack or attacker timestamp must never enter the item.
#[derive(Serialize, Deserialize)]
struct FrilledSharkData {
    #[serde(rename = "Depressurized")]
    depressurized: bool,
}

fn bucket_released(mob: Entity<'_>) {
    if let Some(data) = mob
        .data(BUCKET_STATE)
        .and_then(|b| fastnbt::from_bytes::<FrilledSharkData>(&b).ok())
    {
        State {
            depressurized: data.depressurized,
            ..State::default()
        }
        .save(mob);
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct State {
    attack: Option<u8>,
    last_hurt: Option<i32>,
    depressurized: bool,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached(mob)
    }
    fn save(&self, mob: Entity<'_>) {
        crate::save_mob_state_cached(mob, self);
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
pub const MELEE: u64 = 63942;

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
    for id in es.entities_matching(
        world,
        v.position.map(|x| x - range),
        v.position.map(|x| x + range),
        mob.id(),
        entities::ENTITY_HANGING | entities::ENTITY_PUSH_IGNORED | entities::ENTITY_NON_LIVING,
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
fn body_water(contact: Option<(bool, bool, bool)>, fallback: impl FnOnce() -> bool) -> bool {
    contact.map_or_else(fallback, |(body, _, _)| body)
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
    choose_target(world, mob, &mut s);
    let p = pos(v.position);
    let wet = body_water(mob.water_contact(), || water(world, p));
    let depressurized = !clearance(|dy| water(world, Pos { y: p.y + dy, ..p }));
    // Publish on a transition or the first tick of a new or pre-binding mob.
    if (depressurized != s.depressurized || mob.data(BUCKET_STATE).is_none())
        && let Ok(bytes) = fastnbt::to_bytes(&FrilledSharkData { depressurized })
    {
        mob.set_data(BUCKET_STATE, &bytes);
    }
    s.depressurized = depressurized;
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

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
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
mod body_water_tests {
    use super::body_water;
    use std::cell::Cell;

    #[test]
    fn known_body_water_state_is_authoritative() {
        assert!(body_water(Some((true, false, false)), || {
            panic!("known contact must not query point fluid")
        }));
        assert!(!body_water(Some((false, true, true)), || {
            panic!("eyes and lava must not replace the body water flag")
        }));
        assert!(!body_water(Some((false, false, false)), || {
            panic!("known false must not query point fluid")
        }));
    }

    #[test]
    fn unavailable_contact_uses_the_existing_point_fluid_check_once() {
        for expected in [false, true] {
            let reads = Cell::new(0);
            assert_eq!(
                body_water(None, || {
                    reads.set(reads.get() + 1);
                    expected
                }),
                expected
            );
            assert_eq!(reads.get(), 1);
        }
    }
}
