//! Dropbear from Alex's Mobs 1.22.9 (EntityDropBear).
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:dropbear";
pub const MELEE: u64 = 63081;
pub const WANDER: u64 = 63082;
pub const TARGET: u64 = 63083;
const WIDTH: f64 = 1.65_f32 as f64;
const HEIGHT: f64 = 1.5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Bite,
    Left,
    Right,
    Jump,
}
impl Animation {
    fn attack(roll: u64) -> Self {
        match roll {
            0 | 1 => Self::Bite,
            2 => Self::Left,
            _ => Self::Right,
        }
    }
    fn length(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Bite => 9,
            Self::Left | Self::Right => 15,
            Self::Jump => 20,
        }
    }
    fn strike(self, tick: u8) -> Option<f64> {
        match (self, tick) {
            (Self::Bite, 6) => Some(0.),
            (Self::Left, 9) => Some(90.),
            (Self::Right, 9) => Some(-90.),
            _ => None,
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    upside_down: bool,
    jumping: bool,
    missing_ceiling: u8,
    airborne: bool,
    dropping: bool,
    animation: Animation,
    tick: u8,
    destination: Option<[f64; 3]>,
    target: Option<(i32, [u8; 16])>,
    last_hit: Option<i32>,
    retaliation: bool,
    unseen: u16,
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
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b);
        }
    }
    fn start(&mut self, animation: Animation) {
        if self.animation == Animation::None {
            self.animation = animation;
            self.tick = 0;
        }
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.tick += 1;
            if self.tick >= self.animation.length() {
                self.animation = Animation::None;
                self.tick = 0;
            }
        }
    }
    fn recover_ceiling(
        &mut self,
        velocity: &mut [f64; 3],
        vertical: bool,
        horizontal: bool,
        upper: bool,
        floor: bool,
    ) {
        if vertical {
            self.missing_ceiling = 0;
        } else if floor || self.missing_ceiling > 5 {
            self.upside_down = false;
            self.missing_ceiling = 0;
        } else {
            if !upper {
                self.missing_ceiling += 1;
            }
            velocity[1] += 0.2_f32 as f64;
        }
        if horizontal {
            self.missing_ceiling = 0;
            velocity[1] -= 0.3_f32 as f64;
        }
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0] as i32,
        y: p[1] as i32,
        z: p[2] as i32,
    }
}
// Java explicitly casts coordinates for getPositionAbove and melee steering,
// but uses blockPosition() (floor) for heightmap and wander queries.
fn block_pos(p: [f64; 3]) -> Pos {
    pos(p.map(f64::floor))
}
fn ceiling(world: World<'_>, mut p: Pos) -> Option<Pos> {
    while p.y < 320 {
        if world.face_sturdy(p, 0) {
            return Some(p);
        }
        p.y += 1;
    }
    None
}
fn above(p: [f64; 3]) -> Pos {
    pos([p[0], p[1] + HEIGHT + 0.5000001, p[2]])
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn horizontal2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}
fn motion(mob: Entity<'_>, motion: [f64; 3]) {
    mob.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
}
fn steer(mob: Entity<'_>, destination: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let d = distance2(v.position, destination).sqrt();
    let motion = if d < (WIDTH * 2. + HEIGHT) / 3. {
        v.motion.map(|x| x * 0.5)
    } else {
        std::array::from_fn(|i| {
            v.motion[i] + (destination[i] - v.position[i]) * speed * 1.1_f32 as f64 * 0.05 / d
        })
    };
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn visible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(a), Some(b)) = (mob.view(), target.view()) else {
        return false;
    };
    let mut from = a.position;
    let mut to = b.position;
    from[1] += mob.eye_height().unwrap_or(1.275);
    to[1] += target.eye_height().unwrap_or(1.);
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn target_class(kind: &str) -> Option<usize> {
    match kind {
        "minecraft:player" => Some(0),
        "minecraft:villager" | "minecraft:wandering_trader" => Some(1),
        _ => None,
    }
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai), Ok(g), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob_ai::require_goal_control(),
        mob.view(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(20.);
    let valid = |e: Entity<'_>| {
        e.id() != mob.id()
            && m.kind(e) != Some(KIND)
            && !m.allied(mob, e)
            && e.flags() & entities::ENTITY_ALIVE != 0
            && !matches!(m.game_mode(e), Some(1 | 3))
            && g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
    };
    let mut selected = None;
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && Some(hit) != s.last_hit
    {
        s.last_hit = Some(hit);
        selected = es
            .with_entity(world, id, |e| {
                valid(e).then(|| m.uuid(e).map(|uuid| (id, uuid))).flatten()
            })
            .flatten();
        if selected.is_some() {
            s.retaliation = true;
        }
    }
    if selected.is_none()
        && let Some((id, uuid)) = s.target
    {
        let retained = es
            .with_entity(world, id, |e| {
                if !valid(e)
                    || m.uuid(e) != Some(uuid)
                    || !e
                        .view()
                        .is_some_and(|t| distance2(v.position, t.position) <= range * range)
                {
                    return false;
                }
                if visible(world, mob, e) {
                    s.unseen = 0;
                } else {
                    s.unseen = s.unseen.saturating_add(1);
                }
                s.unseen <= if s.retaliation { 150 } else { 30 }
            })
            .unwrap_or(false);
        if retained {
            if ai.target(mob) != Some(id) {
                ai.set_target(world, mob, Some(id));
            }
            return;
        }
    }
    if selected.is_none() {
        s.retaliation = false;
        let rolls = [random(10) == 0, random(10) == 0];
        if rolls[0] || rolls[1] {
            let [x, _, z] = v.position;
            let mut best = (usize::MAX, range * range);
            for id in es.entities_matching(
                world,
                [x - range, 0., z - range],
                [x + range, 256., z + range],
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                let Some(Some((class, d, uuid))) = es.with_entity(world, id, |e| {
                    let class = target_class(e.registry_id())?;
                    if !rolls[class] || !valid(e) || !visible(world, mob, e) {
                        return None;
                    }
                    Some((class, distance2(v.position, e.view()?.position), m.uuid(e)?))
                }) else {
                    continue;
                };
                if d <= range * range && (class < best.0 || (class == best.0 && d < best.1)) {
                    best = (class, d);
                    selected = Some((id, uuid));
                }
            }
        }
    }
    s.target = selected;
    s.unseen = 0;
    ai.set_target(world, mob, selected.map(|(id, _)| id));
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world.face_sturdy(
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
        1,
    )
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:fall"
            | "minecraft:in_wall"
            | "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
            | "minecraft:campfire"
    )
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/dropbear");
    }
}
fn spawned(world: World<'_>, mob: Entity<'_>, reason: u8, _: u64, _: bool) -> bool {
    if reason != abi::natural_spawn_reason::NATURAL {
        return false;
    }
    let Some(v) = mob.view() else { return false };
    if let Some(p) = ceiling(
        world,
        Pos {
            y: above(v.position).y + 1,
            ..above(v.position)
        },
    ) {
        // Place just under the ceiling instead of inside its collision box.
        let destination = [
            f64::from(p.x) + 0.5,
            f64::from(p.y) - HEIGHT,
            f64::from(p.z) + 0.5,
        ];
        if entities::require().is_ok_and(|es| es.mob_spawn_clear(world, KIND, destination)) {
            mob.set_position(destination);
            State {
                upside_down: true,
                ..Default::default()
            }
            .save(mob);
            if let Ok(m) = mobs::require() {
                m.set_no_gravity(mob, true);
            }
        }
    }
    false
}
fn landing_particles(world: World<'_>, mob: Entity<'_>) {
    let (Some(v), Ok(fx), Ok(c)) = (mob.view(), effects::require(), content::require()) else {
        return;
    };
    let unit = || (random(1 << 24) + 1) as f64 / ((1 << 24) + 1) as f64;
    let gaussian = || (-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos();
    let mut i = 0;
    while i < 20 + random(12) {
        let angle = f64::from(v.body_yaw).to_radians() + i as f64;
        let x = v.position[0] - f64::from(2.3_f32) * angle.sin();
        let z = v.position[2] + f64::from(2.3_f32) * angle.cos();
        let mut p = pos([x.floor(), v.position[1], z.floor()]);
        loop {
            let mut state = [0];
            if !world.read(&[p], &mut state) {
                break;
            }
            let Some(name) = c.describe_state(state[0]) else {
                break;
            };
            if !matches!(
                name.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            ) {
                fx.particles_with_options(
                    world,
                    "minecraft:block",
                    [x, f64::from(p.y) + f64::from(0.8_f32), z],
                    [gaussian() * 0.07, gaussian() * 0.07, gaussian() * 0.07],
                    1.,
                    0,
                    effects::ParticleOption::Block(state[0]),
                    None,
                );
                break;
            }
            if p.y <= 2 || world.fluid_id(p).is_some_and(|f| f != "minecraft:empty") {
                break;
            }
            p.y -= 1;
        }
        i += 1;
    }
}
fn landing(world: World<'_>, mob: Entity<'_>) {
    landing_particles(world, mob);
    let (Ok(m), Ok(es), Some(b), Some(v)) =
        (mobs::require(), entities::require(), mob.body(), mob.view())
    else {
        return;
    };
    for id in es.entities_matching(
        world,
        b.min.map(|x| x - 2.5),
        b.max.map(|x| x + 2.5),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        es.with_entity(world, id, |e| {
            if e.flags() & entities::ENTITY_ALIVE == 0
                || m.kind(e) == Some(KIND)
                || m.allied(mob, e)
            {
                return;
            }
            let Some(ev) = e.view() else { return };
            if ev.kind & abi::ENTITY_LIVING == 0 {
                return;
            }
            e.hurt_by(
                mob.id(),
                "minecraft:mob_attack",
                2. + random(1 << 24) as f32 / (1 << 24) as f32 * 5.,
            );
            if ev.on_ground {
                let dx = ev.position[0] - v.position[0];
                let dz = ev.position[2] - v.position[2];
                let d = (dx * dx + dz * dz).max(0.001);
                motion(
                    e,
                    [
                        ev.motion[0] + dx / d * 0.5,
                        ev.motion[1] + 0.5,
                        ev.motion[2] + dz / d * 0.5,
                    ],
                );
            }
        });
    }
}
fn strike(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, offset: f64) {
    let (Some(v), Some(t)) = (mob.view(), target.view()) else {
        return;
    };
    let width = target.body().map_or(0.6, |b| b.max[0] - b.min[0]);
    if distance2(v.position, t.position) >= (WIDTH + width + 1.).powi(2)
        || !visible(world, mob, target)
    {
        return;
    }
    let yaw = (f64::from(v.yaw) + offset).to_radians();
    let p = 0.5
        * (1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.)
                .clamp(0., 1.));
    if p > 0. {
        motion(
            target,
            [
                t.motion[0] * 0.5 - yaw.sin() * p,
                if t.on_ground {
                    (t.motion[1] * 0.5 + p).min(0.4)
                } else {
                    t.motion[1]
                },
                t.motion[2] * 0.5 + yaw.cos() * p,
            ],
        );
    }
    let damage = mobs::require_lifecycle()
        .ok()
        .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
        .unwrap_or(2.) as f32;
    target.hurt_by(mob.id(), "minecraft:mob_attack", damage);
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::SWIM, 0, 1., ""),
            (native_goal_kind::LOOK_AROUND, 6, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 7, 30., "minecraft:player"),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    s.advance();
    let target = ai.target(mob);
    if let (Some(id), Some(offset)) = (target, s.animation.strike(s.tick)) {
        es.with_entity(world, id, |e| strike(world, mob, e, offset));
    }
    let upper = world.face_sturdy(above(v.position), 0);
    let below = pos([
        v.position[0].floor(),
        (v.position[1] - 0.01).floor(),
        v.position[2].floor(),
    ]);
    let floor = world.face_sturdy(below, 1);
    let p = block_pos(v.position);
    let height = world
        .surface_height(p.x, p.z, abi::heightmap::MOTION_BLOCKING)
        .unwrap_or(p.y);
    if target.is_none()
        && v.on_ground
        && !s.upside_down
        && v.position[1] + 2. < f64::from(height)
        && random(300) == 0
    {
        s.start(Animation::Jump);
    }
    if s.jumping && v.position[1] > f64::from(height) {
        s.jumping = false;
    }
    let mut velocity = v.motion;
    if (v.on_ground && s.animation == Animation::Jump && s.tick > 10)
        || (s.jumping && s.animation == Animation::None)
    {
        velocity[1] += 2.;
        s.jumping = true;
    }
    if s.upside_down {
        s.jumping = false;
        velocity[0] *= 0.91_f32 as f64;
        velocity[2] *= 0.91_f32 as f64;
        s.recover_ceiling(
            &mut velocity,
            mob.vertical_collision().unwrap_or(upper),
            mob.horizontal_collision().unwrap_or(false),
            upper,
            v.on_ground || floor,
        );
        if mob.in_wall() == Some(true) {
            let mut state = [0];
            if world.read(&[below], &mut state)
                && content::require()
                    .ok()
                    .and_then(|c| c.describe_state(state[0]))
                    .is_some_and(|id| {
                        matches!(
                            id.as_str(),
                            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                        )
                    })
            {
                mob.set_position([v.position[0], v.position[1] - 1., v.position[2]]);
            }
        }
    } else if upper && !s.dropping {
        s.upside_down = true;
    }
    if s.dropping && !upper {
        s.dropping = false;
    }
    if v.on_ground && s.airborne && v.motion[1] <= 0. {
        landing(world, mob);
    }
    s.airborne = !v.on_ground;
    m.set_no_gravity(mob, s.upside_down && !v.on_ground);
    if velocity != v.motion {
        motion(mob, velocity);
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | WANDER | TARGET)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if key == TARGET {
        if phase == goal_phase::TICK {
            let mut s = State::load(mob);
            choose_target(world, mob, &mut s);
            s.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let target = ai.target(mob);
    if key == MELEE {
        if phase == goal_phase::STOP {
            ai.stop(mob);
            return false;
        }
        let Some(id) = target else { return false };
        if phase == goal_phase::TICK {
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else { return };
                if s.upside_down {
                    if horizontal2(v.position, t.position) < 2.5 {
                        s.upside_down = false;
                        s.dropping = true;
                        if let Ok(m) = mobs::require() {
                            m.set_no_gravity(mob, false);
                        }
                    } else {
                        let p = pos([
                            t.position[0],
                            v.position[1] - 3. - random(3) as f64,
                            t.position[2],
                        ]);
                        if let Some(c) = ceiling(world, p) {
                            steer(
                                mob,
                                [f64::from(c.x) + 0.5, f64::from(p.y), f64::from(c.z) + 0.5],
                                1.1,
                            );
                        }
                    }
                } else if v.on_ground {
                    ai.walk_to(mob, t.position, 1.2);
                }
                if distance2(v.position, t.position) < 9. && s.animation == Animation::None {
                    s.start(Animation::attack(random(4)));
                }
            });
            s.save(mob);
        }
        return true;
    }
    if target.is_some() {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            if random(50) != 0 {
                return false;
            }
            s.destination = (0..15).find_map(|_| {
                let p = block_pos([
                    v.position[0] + random(16) as f64 - 8.,
                    v.position[1] - 2.,
                    v.position[2] + random(16) as f64 - 8.,
                ]);
                if s.upside_down {
                    ceiling(world, p).map(|c| {
                        [
                            f64::from(c.x) + 0.5,
                            f64::from(c.y) + 0.5,
                            f64::from(c.z) + 0.5,
                        ]
                    })
                } else {
                    let p = Pos {
                        y: v.position[1].floor() as i32,
                        ..p
                    };
                    (world.face_sturdy(Pos { y: p.y - 1, ..p }, 1)
                        && world.block_solid(p) == Some(false))
                    .then_some([f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5])
                }
            });
            s.save(mob);
            s.destination.is_some()
        }
        goal_phase::START | goal_phase::TICK => {
            if let Some(p) = s.destination {
                if s.upside_down {
                    steer(mob, p, 0.7_f32 as f64);
                } else if phase == goal_phase::START {
                    ai.walk_to(mob, p, 1.);
                }
                true
            } else {
                false
            }
        }
        goal_phase::CONTINUE => {
            if s.upside_down {
                s.destination
                    .is_some_and(|p| horizontal2(v.position, p) > 4.)
            } else {
                ai.navigating(mob)
            }
        }
        goal_phase::STOP => {
            ai.stop(mob);
            s.destination = None;
            s.save(mob);
            false
        }
        _ => false,
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(entities::EntitiesExtension::VerticalCollision)?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    mobs::require()?.require_extension(MobsExtension::SuccessfulSpawns)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_particle_options()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: &[
                ("minecraft:max_health", 22.),
                ("minecraft:follow_range", 20.),
                ("minecraft:knockback_resistance", 0.7_f32 as f64),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.25),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.65, 1.5, 1.275], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:nether_wastes&!#forge:no_default_monsters|biomesoplenty:crystalline_chasm",
            category: SpawnCategory::Monster,
            weight: 19,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 2, goal_control::MOVE),
        (TARGET, 1, goal_control::TARGET),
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
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:dropbear_idle",
        "alexsmobs:dropbear_hurt",
        "alexsmobs:dropbear_hurt",
        "",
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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ceiling_collision_recovery_uses_native_axes() {
        let mut s = State {
            upside_down: true,
            missing_ceiling: 4,
            ..Default::default()
        };
        let mut velocity = [0.; 3];
        s.recover_ceiling(&mut velocity, false, true, false, false);
        assert_eq!(s.missing_ceiling, 0);
        assert!((velocity[1] + 0.1).abs() < 1e-6);
        s.missing_ceiling = 6;
        s.recover_ceiling(&mut velocity, true, false, false, false);
        assert!(s.upside_down);
        assert_eq!(s.missing_ceiling, 0);
        s.missing_ceiling = 6;
        s.recover_ceiling(&mut velocity, false, false, false, false);
        assert!(!s.upside_down);
    }
    #[test]
    fn heightmap_and_wander_use_floor_not_java_explicit_casts() {
        assert_eq!(
            block_pos([-0.1, 42.8, -1.2]),
            Pos {
                x: -1,
                y: 42,
                z: -2
            }
        );
        assert_eq!(pos([-0.1, 42.8, -1.2]), Pos { x: 0, y: 42, z: -1 });
    }
    #[test]
    fn release_attack_windows_and_duration() {
        for (a, hit, duration, angle) in [
            (Animation::Bite, 6, 9, 0.),
            (Animation::Left, 9, 15, 90.),
            (Animation::Right, 9, 15, -90.),
        ] {
            let mut s = State::default();
            s.start(a);
            for tick in 1..duration {
                s.advance();
                assert_eq!(s.animation.strike(s.tick), (tick == hit).then_some(angle));
                s.start(Animation::Jump);
                assert_eq!(s.animation, a);
            }
            s.advance();
            assert_eq!(s.animation, Animation::None);
        }
        assert_eq!(
            (0..4).map(Animation::attack).collect::<Vec<_>>(),
            [
                Animation::Bite,
                Animation::Bite,
                Animation::Left,
                Animation::Right
            ]
        );
    }
    #[test]
    fn fall_wall_and_fire_immunity() {
        for d in [
            "minecraft:fall",
            "minecraft:in_wall",
            "minecraft:lava",
            "minecraft:on_fire",
        ] {
            assert!(!hurt_allowed(d));
        }
        assert!(hurt_allowed("minecraft:mob_attack"));
    }
}
