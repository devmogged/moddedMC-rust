//! Skelewag from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    mob_ai::{self, Goal, goal_control, goal_phase, native_target_predicate},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:skelewag";
pub const ATTACK: u64 = 0x534b_0002;
pub const SWIM: u64 = 0x534b_0003;
const HURT: &str = "alexsmobs:skelewag_hurt";
const BIOMES: &str = "#minecraft:is_overworld&#minecraft:is_deep_ocean&!#forge:no_default_monsters";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Stab,
    Slash,
}
impl Animation {
    fn duration(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Stab => 10,
            Self::Slash => 25,
        }
    }
    fn hit(self, tick: u8) -> bool {
        match self {
            Self::Stab => tick == 7,
            Self::Slash => tick > 0 && tick < 25 && tick.is_multiple_of(5),
            Self::None => false,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct State {
    initialized: bool,
    variant: u8,
    animation: Animation,
    animation_tick: u8,
    charging: bool,
    land_progress: u8,
    last_hurt: Option<i32>,
    revenge_target: Option<[u8; 16]>,
    destination: Option<[f64; 3]>,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached(mob)
    }
    fn save(&self, mob: Entity<'_>) {
        crate::save_mob_state_cached(mob, self);
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.animation_tick += 1;
            if self.animation_tick >= self.animation.duration() {
                self.animation = Animation::None;
                self.animation_tick = 0;
            }
        }
    }
    fn attack(&mut self, distance: f64, width: f64, slash: bool) -> f64 {
        if distance > 5. {
            self.charging = true;
        }
        let speed = if self.charging { 1.3 } else { 0.8 };
        if distance < 5. + width / 2. {
            if self.animation == Animation::None {
                self.animation = if self.charging || !slash {
                    Animation::Stab
                } else {
                    Animation::Slash
                };
                self.animation_tick = 0;
            }
            self.charging = false;
        }
        speed
    }
    fn land(&mut self, grounded: bool) {
        self.land_progress = if grounded {
            (self.land_progress + 1).min(5)
        } else {
            self.land_progress.saturating_sub(1)
        };
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}
fn center(p: Pos) -> [f64; 3] {
    p.center()
}
fn water(world: World<'_>, p: Pos) -> bool {
    world.is_water(p)
}
fn wet(world: World<'_>, e: Entity<'_>) -> bool {
    in_water_or_bubble(e.water_contact(), || {
        e.view().is_some_and(|v| water(world, pos(v.position)))
    })
}
fn in_water_or_bubble(
    contact: Option<(bool, bool, bool)>,
    at_water: impl FnOnce() -> bool,
) -> bool {
    // The SDK's third bit is lava, not bubble columns.
    contact.is_some_and(|(water, _, _)| water) || at_water()
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}
fn pitch(motion: [f64; 3], current: f32) -> f32 {
    let [x, y, z] = motion;
    let wanted = if x.hypot(z).hypot(y) > 0.09 {
        -y.atan2(x.hypot(z)).to_degrees() as f32
    } else {
        0.
    };
    wanted.clamp(current - 5., current + 5.)
}
fn seat(pitch: f32) -> [f64; 3] {
    let (sin, cos) = f64::from(pitch).to_radians().sin_cos();
    [0., 0.48 * cos + 0.4 * sin, 0.48 * sin - 0.4 * cos]
}
fn spawn_conditions(below: bool, here: bool, dark: bool, roll: u64) -> bool {
    below && here && dark && roll == 0
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    spawn_conditions(
        water(world, Pos { y: p.y - 1, ..p }),
        water(world, p),
        world.monster_spawn_dark(p) == Some(true),
        super::random(40),
    )
}
fn initialize(world: World<'_>, e: Entity<'_>, s: &mut State) {
    if s.initialized {
        return;
    }
    s.initialized = true;
    s.variant = u8::from(super::random(10) < 3);
    s.save(e);
    if super::random(5) == 0
        && let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), e.view())
        && let Some(id) = m.spawn(world, "minecraft:drowned", v.position)
    {
        m.set_seat_offset(e, 0, seat(v.pitch));
        es.with_entity(world, id, |rider| rider.start_riding(e.id(), true));
    }
}
fn spawned(world: World<'_>, e: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    initialize(world, e, &mut State::load(e));
    false
}
fn revenge_allowed(kind: &str) -> bool {
    !matches!(kind, KIND | "minecraft:drowned")
}
fn prey_priority(kind: &str) -> Option<u8> {
    match kind {
        "minecraft:player" => Some(2),
        "minecraft:dolphin" => Some(3),
        _ => None,
    }
}
fn retained_priority(kind: &str, revenge: bool) -> u8 {
    if revenge {
        1
    } else {
        prey_priority(kind).unwrap_or(1)
    }
}

fn can_preempt(candidate: u8, retained: Option<u8>) -> bool {
    retained.is_none_or(|priority| candidate < priority)
}

fn choose_target(world: World<'_>, e: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Ok(m), Ok(g), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob_ai::require_goal_control(),
        e.view(),
    ) else {
        return;
    };
    let range = e.attribute_value("minecraft:follow_range").unwrap_or(16.);
    let kind = |other: Entity<'_>| m.kind(other).unwrap_or_else(|| other.registry_id());
    let valid = |other: Entity<'_>| {
        other.flags() & entities::ENTITY_ALIVE != 0
            && other.vehicle() != Some(e.id())
            && !m.allied(e, other)
            && g.target_predicates(e, other.id()) & native_target_predicate::CAN_ATTACK != 0
            && other
                .view()
                .is_some_and(|o| dist(v.position, o.position) <= range)
    };
    if let Some((id, stamp)) = ai.last_hurt_by(e)
        && s.last_hurt != Some(stamp)
    {
        s.last_hurt = Some(stamp);
        if es.with_entity(world, id, |other| {
            revenge_allowed(kind(other)) && valid(other)
        }) == Some(true)
            && ai.set_target(world, e, Some(id))
        {
            s.revenge_target = es.with_entity(world, id, |other| m.uuid(other)).flatten();
            return;
        }
    }
    // The release gives revenge, player prey and dolphin prey distinct
    // priorities. A lower-priority lock must not block a newly eligible player.
    let retained = ai.target(e).and_then(|id| {
        es.with_entity(world, id, |other| {
            valid(other).then(|| {
                let revenge = s
                    .revenge_target
                    .is_some_and(|uuid| m.uuid(other) == Some(uuid));
                retained_priority(kind(other), revenge)
            })
        })
        .flatten()
    });
    if retained.is_none() {
        s.revenge_target = None;
        ai.set_target(world, e, None);
    }
    let rolls = [2, 3].map(|priority| can_preempt(priority, retained) && super::random(10) == 0);
    if !rolls.iter().any(|&r| r) {
        return;
    }
    let best = es
        .entities_matching(
            world,
            v.position.map(|x| x - range),
            v.position.map(|x| x + range),
            e.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |other| {
                let priority = prey_priority(kind(other))?;
                if !rolls[usize::from(priority - 2)]
                    || !valid(other)
                    || g.target_predicates(e, id) & native_target_predicate::LINE_OF_SIGHT == 0
                {
                    return None;
                }
                Some((priority, dist(v.position, other.view()?.position), id))
            })
            .flatten()
        })
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    if let Some((_, _, id)) = best
        && ai.set_target(world, e, Some(id))
    {
        s.revenge_target = None;
    }
}

fn target(world: World<'_>, e: Entity<'_>) -> Option<(i32, [f64; 3], f64)> {
    let id = mob_ai::require().ok()?.target(e)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |other| {
            if other.flags() & entities::ENTITY_ALIVE == 0 {
                return None;
            }
            let b = other.body()?;
            Some((id, other.view()?.position, b.max[0] - b.min[0]))
        })
        .flatten()
}
fn attack_hit(world: World<'_>, e: Entity<'_>, animation: Animation, target: i32) {
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        e.view(),
    ) else {
        return;
    };
    let damage = mobs::require_lifecycle()
        .ok()
        .and_then(|m| m.attribute_base(e, "minecraft:attack_damage"))
        .unwrap_or(3.) as f32;
    if animation == Animation::Stab {
        let yaw = f64::from(v.yaw).to_radians();
        e.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: [
                v.motion[0] - yaw.sin() * 0.02,
                v.motion[1],
                v.motion[2] + yaw.cos() * 0.02,
            ],
            ..Default::default()
        });
        es.with_entity(world, target, |other| {
            if let Some(t) = other.view() {
                // EntitySkelewag calls vanilla knockback with (target - fish).
                // Vanilla subtracts that vector; the SDK takes the direction
                // of travel. Pull toward the fish, then apply normal hit damage.
                m.projectile_knockback(
                    other,
                    1.,
                    [v.position[0] - t.position[0], v.position[2] - t.position[2]],
                    None,
                );
            }
        });
        ai.attack(world, e, target, damage);
    } else if animation == Animation::Slash {
        let Some(Some(body)) = es.with_entity(world, target, |other| other.body()) else {
            return;
        };
        for id in es.entities_matching(
            world,
            body.min.map(|x| x - 2.),
            body.max.map(|x| x + 2.),
            e.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING,
        ) {
            if es.with_entity(world, id, |other| {
                other
                    .view()
                    .is_some_and(|v| v.kind & abi::ENTITY_LIVING != 0)
                    && other.flags() & entities::ENTITY_ALIVE != 0
                    && !m.allied(e, other)
                    && !e.has_indirect_passenger(id)
                    && !other.has_indirect_passenger(e.id())
                    && !e
                        .vehicle()
                        .is_some_and(|vehicle| other.vehicle() == Some(vehicle))
            }) == Some(true)
            {
                ai.attack(world, e, id, damage * 0.5);
            }
        }
    }
}
pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(ai), Ok(m), Some(v)) = (mob_ai::require(), mobs::require(), e.view()) else {
        return;
    };
    let mut s = State::load(e);
    initialize(world, e, &mut s);
    choose_target(world, e, &mut s);
    let in_water = wet(world, e);
    s.land(v.on_ground && !in_water);
    let p = pitch(v.motion, v.pitch);
    e.set_pitch(p);
    m.set_seat_offset(e, 0, seat(p));
    if let Ok(es) = entities::require() {
        for id in m.passengers(e) {
            es.with_entity(world, id, |other| {
                if s.land_progress == 5 {
                    other.stop_riding();
                } else {
                    other.change(&abi::EntityChange {
                        mask: abi::SET_BODY_YAW,
                        body_yaw: v.body_yaw,
                        ..Default::default()
                    });
                }
            });
        }
    }
    if let Some((id, at, width)) = target(world, e)
        && dist(v.position, at) < 2. + width
    {
        ai.look_at(e, at);
        if s.animation.hit(s.animation_tick)
            && mob_ai::require_goal_control().is_ok_and(|g| {
                g.target_predicates(e, id) & native_target_predicate::LINE_OF_SIGHT != 0
            })
        {
            attack_hit(world, e, s.animation, id);
        }
    }
    if !in_water && v.on_ground && super::random(5) == 0 {
        let jitter = || super::random(10000) as f64 / 10000. * 0.4 - 0.2;
        e.change(&abi::EntityChange {
            mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_ON_GROUND,
            motion: [
                v.motion[0] + jitter(),
                v.motion[1] + 0.5,
                v.motion[2] + jitter(),
            ],
            yaw: super::random(36000) as f32 / 100.,
            on_ground: false,
            ..Default::default()
        });
        if let Ok(fx) = effects::require() {
            fx.play_sound(world, v.position, HURT, 5, 1., 1.);
        }
    }
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(
            world,
            e,
            match s.animation {
                Animation::Stab => "stab",
                Animation::Slash => "slash",
                Animation::None if s.land_progress > 0 => "land",
                Animation::None => "",
            },
            if s.variant == 1 { "1" } else { "0" },
        );
    }
    s.advance();
    s.save(e);
}
fn sample(p: Pos, r: i32, h: i32) -> Pos {
    let offset = |r: i32| super::random((2 * r + 1) as u64) as i32 - r;
    Pos {
        x: p.x + offset(r),
        y: p.y + offset(h),
        z: p.z + offset(r),
    }
}
fn swim_destination(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    if super::random(10) < 3 {
        let mut q = p;
        while q.y < 320 && water(world, q) {
            q.y += 1;
        }
        let below = Pos { y: q.y - 1, ..q };
        let air = |p| world.block_solid(p) == Some(false) && !water(world, p);
        if water(world, below) && air(q) && air(Pos { y: q.y + 1, ..q }) {
            return Some([
                f64::from(q.x) + 0.5,
                f64::from(q.y) - 1.,
                f64::from(q.z) + 0.5,
            ]);
        }
    }
    (0..16)
        .map(|i| sample(p, if i == 0 { 5 } else { 10 }, 3))
        .find(|&q| water(world, q) && world.block_solid(q) != Some(true))
        .map(center)
}
pub fn owns(key: u64) -> bool {
    matches!(key, ATTACK | SWIM)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(ai), Ok(m), Some(v)) = (mob_ai::require(), mobs::require(), e.view()) else {
        return false;
    };
    let mut s = State::load(e);
    let enemy = target(world, e);
    if key == ATTACK {
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => enemy.is_some(),
            goal_phase::TICK => {
                if let Some((_, at, width)) = enemy {
                    let speed = s.attack(dist(v.position, at), width, super::random(2) == 0);
                    ai.walk_to(e, at, speed);
                    s.save(e);
                }
                false
            }
            goal_phase::STOP => {
                s.charging = false;
                s.save(e);
                false
            }
            _ => false,
        };
    }
    let p = pos(v.position);
    let in_water = wet(world, e);
    let eligible = key == SWIM && in_water && enemy.is_none() && m.passengers(e).is_empty();
    match phase {
        goal_phase::CAN_START => {
            if !eligible {
                return false;
            }
            s.destination = if super::random(12) == 0 {
                swim_destination(world, p)
            } else {
                None
            };
            s.save(e);
            s.destination.is_some()
        }
        goal_phase::CONTINUE => {
            eligible
                && s.destination.is_some_and(|at| dist(v.position, at) > 0.6)
                && e.navigation_state().is_none_or(|n| !n.done && !n.stuck)
        }
        goal_phase::START | goal_phase::TICK => {
            if let Some(at) = s.destination {
                ai.walk_to(e, at, 1.);
            }
            false
        }
        goal_phase::STOP => {
            s.destination = None;
            s.save(e);
            ai.stop(e);
            false
        }
        _ => false,
    }
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(e, "alexsmobs:entities/skelewag");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::MonsterSpawnDark)?;
    mobs::require()?.require_extension(mobs::MobsExtension::ProjectileImpactActions)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    mobs::require_environment()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    // Drowned provides undead and underwater breathing semantics; mod goals replace its AI.
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:drowned",
            attributes: &[
                ("minecraft:max_health", 20.),
                ("minecraft:attack_damage", 3.),
                ("minecraft:movement_speed", 0.45),
                ("minecraft:follow_range", 16.),
                ("minecraft:armor", 0.),
            ],
        },
    )?;
    // EntitySkelewag sets Monster.xpReward to 10 in its constructor. Keep the
    // normal player-kill and equipment rules, not a forced ten-orb payout.
    let policies = mobs::require_policies().map_err(missing)?;
    policies.set_base_experience_reward(reg, KIND, 10)?;
    // EntitySkelewag extends Monster, not Drowned or Zombie. Being undead
    // does not by itself make it ignite in sunlight; ordinary fire still burns.
    policies.set_daylight_burning(reg, KIND, false)?;
    // The original swims under its own power, never from passive fluid pushes.
    mobs::require_environment()
        .map_err(missing)?
        .set_pushed_by_fluids(reg, KIND, false)?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [2., 1.2, 1.02], false, "")?;
    let shipwreck = super::config::restrict_skelewag_spawns();
    super::register_structure_or_biome_spawn(
        m,
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 15,
            min_count: if shipwreck { 1 } else { 2 },
            max_count: if shipwreck { 2 } else { 3 },
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        shipwreck.then_some("minecraft:shipwreck"),
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    // The original AttackGoal calls navigation itself but never sets MOVE.
    // A controlling passenger may disable MOVE goals without disabling this one.
    for (key, priority, controls) in [
        (ATTACK, 2, goal_control::REDUCED_TICK),
        (SWIM, 3, goal_control::MOVE),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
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
        "alexsmobs:skelewag_idle",
        HURT,
        HURT,
        "",
    )?;
    Ok(())
}

#[cfg(test)]
mod priority_tests {
    use super::*;

    #[test]
    fn eligible_player_can_replace_dolphin_but_not_revenge_or_equal_priority() {
        assert!(can_preempt(
            2,
            Some(retained_priority("minecraft:dolphin", false))
        ));
        assert!(!can_preempt(
            2,
            Some(retained_priority("minecraft:dolphin", true))
        ));
        assert!(!can_preempt(
            2,
            Some(retained_priority("minecraft:player", false))
        ));
        assert!(!can_preempt(
            3,
            Some(retained_priority("minecraft:player", false))
        ));
        assert!(!can_preempt(
            3,
            Some(retained_priority("minecraft:dolphin", false))
        ));
        assert!(!can_preempt(
            2,
            Some(retained_priority("minecraft:pig", false))
        ));
        assert!(can_preempt(3, None));
    }
}
