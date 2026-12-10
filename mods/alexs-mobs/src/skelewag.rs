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
pub const WATER: u64 = 0x534b_0001;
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

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    initialized: bool,
    variant: u8,
    animation: Animation,
    animation_tick: u8,
    charging: bool,
    land_progress: u8,
    last_hurt: Option<i32>,
    destination: Option<[f64; 3]>,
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
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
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
        {
            ai.set_target(world, e, Some(id));
            return;
        }
    }
    if ai
        .target(e)
        .is_some_and(|id| es.with_entity(world, id, valid) == Some(true))
    {
        return;
    }
    ai.set_target(world, e, None);
    let rolls = [super::random(10) == 0, super::random(10) == 0];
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
    if let Some((_, _, id)) = best {
        ai.set_target(world, e, Some(id));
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
fn knockback(motion: [f64; 3], dx: f64, dz: f64, resistance: f64, grounded: bool) -> [f64; 3] {
    let strength = 1. - resistance.clamp(0., 1.);
    let length = dx.hypot(dz);
    if strength == 0. || length < 1e-6 {
        return motion;
    }
    [
        motion[0] * 0.5 + dx / length * strength,
        if grounded {
            (motion[1] * 0.5 + strength).min(0.4)
        } else {
            motion[1]
        },
        motion[2] * 0.5 + dz / length * strength,
    ]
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
                other.change(&abi::EntityChange {
                    mask: abi::SET_MOTION,
                    motion: knockback(
                        t.motion,
                        t.position[0] - v.position[0],
                        t.position[2] - v.position[2],
                        other
                            .attribute_value("minecraft:knockback_resistance")
                            .unwrap_or(0.),
                        t.on_ground,
                    ),
                    ..Default::default()
                });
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
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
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
    matches!(key, WATER | ATTACK | SWIM)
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
                ai.stop(e);
                false
            }
            _ => false,
        };
    }
    let p = pos(v.position);
    let in_water = wet(world, e);
    let eligible = match key {
        WATER => !in_water && v.on_ground,
        SWIM => in_water && enemy.is_none() && m.passengers(e).is_empty(),
        _ => false,
    };
    match phase {
        goal_phase::CAN_START => {
            if !eligible {
                return false;
            }
            s.destination = match key {
                WATER => (0..10)
                    .map(|_| sample(p, 2, 2))
                    .find(|&q| water(world, q))
                    .map(center),
                SWIM if super::random(12) == 0 => swim_destination(world, p),
                _ => None,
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
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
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
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(WATER, 1), (ATTACK, 2), (SWIM, 3)] {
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
mod tests {
    use super::*;
    #[test]
    fn bubble_columns_count_as_water_for_land_flopping() {
        assert!(in_water_or_bubble(Some((true, false, false)), || false));
        assert!(in_water_or_bubble(Some((false, false, false)), || true));
        assert!(!in_water_or_bubble(Some((false, false, true)), || false));
    }
    #[test]
    fn charge_forces_stab_and_preserves_animation() {
        let mut s = State::default();
        assert_eq!(s.attack(6., 0.6, true), 1.3);
        assert_eq!(s.animation, Animation::None);
        assert_eq!(s.attack(4., 0.6, true), 1.3);
        assert_eq!(s.animation, Animation::Stab);
        s.advance();
        assert_eq!(s.attack(3., 0.6, true), 0.8);
        assert_eq!(s.animation, Animation::Stab);
        assert_eq!(s.animation_tick, 1);
        for _ in 1..10 {
            s.advance();
        }
        assert_eq!(s.animation, Animation::None);
        s.attack(4., 0.6, true);
        assert_eq!(s.animation, Animation::Slash);
    }
    #[test]
    fn attack_frames_match_java() {
        for (animation, expected) in [
            (Animation::Stab, vec![7]),
            (Animation::Slash, vec![5, 10, 15, 20]),
        ] {
            let mut s = State {
                animation,
                ..Default::default()
            };
            let frames: Vec<_> = (0..animation.duration())
                .filter(|_| {
                    let hit = s.animation.hit(s.animation_tick);
                    s.advance();
                    hit
                })
                .collect();
            assert_eq!(frames, expected);
            assert_eq!(s.animation, Animation::None);
        }
    }
    #[test]
    fn land_pitch_seat_and_knockback() {
        let mut s = State::default();
        for _ in 0..8 {
            s.land(true);
        }
        assert_eq!(s.land_progress, 5);
        s.land(false);
        assert_eq!(s.land_progress, 4);
        assert!((pitch([0., 1., 0.], 0.) + 5.).abs() < 1e-6);
        assert!((pitch([0.; 3], 10.) - 5.).abs() < 1e-6);
        assert!((seat(0.)[1] - 0.48).abs() < 1e-6);
        assert!((seat(0.)[2] + 0.4).abs() < 1e-6);
        let motion = knockback([0.; 3], 2., 0., 0., true);
        assert!((motion[0] - 1.).abs() < 1e-6 && (motion[1] - 0.4).abs() < 1e-6);
        assert_eq!(knockback([0.; 3], 2., 0., 1., true), [0.; 3]);
    }
    #[test]
    fn spawn_and_target_filters() {
        assert!(spawn_conditions(true, true, true, 0));
        for args in [
            (false, true, true, 0),
            (true, false, true, 0),
            (true, true, false, 0),
            (true, true, true, 1),
        ] {
            assert!(!spawn_conditions(args.0, args.1, args.2, args.3));
        }
        assert!(!revenge_allowed(KIND));
        assert!(!revenge_allowed("minecraft:drowned"));
        assert!(revenge_allowed("minecraft:player"));
        assert_eq!(prey_priority("minecraft:player"), Some(2));
        assert_eq!(prey_priority("minecraft:dolphin"), Some(3));
        assert_eq!(prey_priority("minecraft:cod"), None);
    }
}
