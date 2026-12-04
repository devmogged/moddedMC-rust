//! Alex's Mobs 1.22.9: Rocky Roller (EntityRockyRoller).
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects::{self, EffectCategory},
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

pub const KIND: &str = "alexsmobs:rocky_roller";
pub const MELEE: u64 = 0x524f_1001;
pub const IDLE_ROLL: u64 = 0x524f_1002;
pub const ROLL: u64 = 0x524f_1003;
const EARTHQUAKE: &str = "alexsmobs:earthquake";
const BIOMES: &str = "minecraft:dripstone_caves&!#forge:no_default_monsters|terralith:cave/andesite_caves|terralith:cave/diorite_caves|terralith:cave/granite_caves";

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    limit: u32,
    counter: u32,
    cooldown: u32,
    earthquake: u32,
    yaw: f32,
    delta: [f64; 2],
    retreat: Option<[f64; 3]>,
    timeout: u32,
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
    fn start(&mut self, ticks: u32, yaw: f32) {
        if self.cooldown == 0 && self.limit == 0 {
            self.limit = ticks;
            self.counter = 0;
            self.earthquake = 0;
            self.yaw = yaw;
        }
    }
    fn advance(&mut self, delay: u32) -> bool {
        self.counter += 1;
        if self.counter > self.limit {
            self.stop();
            self.cooldown = 10 + delay % 10;
            return false;
        }
        true
    }
    fn stop(&mut self) {
        self.limit = 0;
        self.counter = 0;
    }
    fn idle_roll_ready(&self, on_ground: bool, target_alive: bool) -> bool {
        on_ground && self.limit == 0 && self.cooldown == 0 && !target_alive
    }
}
fn pos(p: [f64; 3]) -> Pos {
    let [x, y, z] = p.map(|x| x.floor() as i32);
    Pos { x, y, z }
}
fn block(world: World<'_>, p: Pos) -> Option<(u32, String)> {
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[p], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return None;
    }
    Some((raw[0], content::require().ok()?.describe_state(raw[0])?))
}
fn air(world: World<'_>, p: Pos) -> bool {
    block(world, p).is_some_and(|(_, id)| {
        matches!(
            id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn moving(v: [f64; 3]) -> bool {
    v.into_iter().map(|x| x * x).sum::<f64>() > 0.02
}
fn forward(yaw: f32) -> [f64; 2] {
    let angle = f64::from(yaw).to_radians();
    [-angle.sin(), angle.cos()]
}
fn roll_delta(yaw: f32, velocity: [f64; 3]) -> [f64; 2] {
    let [x, z] = forward(yaw);
    [
        velocity[0] + x * 0.35_f32 as f64,
        velocity[2] + z * 0.35_f32 as f64,
    ]
}
fn launch(origin: [f64; 3], target: [f64; 3], huge: bool) -> [f64; 3] {
    let dx = target[0] - origin[0];
    let dz = target[2] - origin[2];
    let d = (dx * dx + dz * dz).max(0.001);
    let force = if huge { 1. } else { 0.35_f32 as f64 };
    [
        dx / d * force,
        if huge { 0.5 } else { 0.2_f32 as f64 },
        dz / d * force,
    ]
}
fn roll_damage(target: bool, roll: u64) -> f32 {
    (if target { 5. } else { 2. }) + roll as f32 / 1000.
}
fn living(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
        && e.view()
            .is_some_and(|v| v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0)
}
fn hanging(world: World<'_>, p: Pos) -> Option<u32> {
    let (state, name) = block(world, p)?;
    (name.starts_with("minecraft:pointed_dripstone[") && name.contains("vertical_direction=down"))
        .then_some(state)
}
fn quake(world: World<'_>, mob: Entity<'_>, v: abi::EntityView, body: abi::EntityBody) {
    let (Ok(m), Ok(es), Ok(fx)) = (mobs::require(), entities::require(), effects::require()) else {
        return;
    };
    let spread = [6., 8., 6.];
    let mut affected = false;
    for id in es.entities_in(
        world,
        std::array::from_fn(|i| body.min[i] - spread[i]),
        std::array::from_fn(|i| body.max[i] + spread[i]),
        mob.id(),
    ) {
        es.with_entity(world, id, |other| {
            if living(other) && m.kind(other) != Some(KIND) {
                fx.add_effect_with_flags(other, EARTHQUAKE, 20, 0, false, false, true);
                affected = true;
            }
        });
    }
    let mut ceiling = pos(v.position);
    if !world.can_see_sky(ceiling)
        && m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
    {
        ceiling.y += 2;
        // Bound the search to the standard world height; unloaded positions stop the scan.
        while ceiling.y < 320
            && (world.block_solid(ceiling) == Some(false) || hanging(world, ceiling).is_some())
        {
            ceiling.y += 1;
        }
        if ceiling.y < 320 && world.block_solid(ceiling) == Some(true) {
            let [rx, ry, rz] = std::array::from_fn(|_| 2 + random(2) as i32);
            let radius = (rx + ry + rz) as f32 * 0.333 + 0.5;
            for x in -rx..=rx {
                for y in -ry..=ry {
                    for z in -rz..=rz {
                        if (x * x + y * y + z * z) as f32 > radius * radius {
                            continue;
                        }
                        let mut p = Pos {
                            x: ceiling.x + x,
                            y: ceiling.y + y,
                            z: ceiling.z + z,
                        };
                        if hanging(world, p).is_none() {
                            continue;
                        }
                        while p.y < 319 && hanging(world, Pos { y: p.y + 1, ..p }).is_some() {
                            p.y += 1;
                        }
                        if let Some(state) = hanging(world, p) {
                            affected |= world.fall_block(p, state).is_some();
                        }
                    }
                }
            }
        }
    }
    if affected {
        fx.emit_game_event(world, "minecraft:entity_roar", v.position, Some(mob.id()));
        fx.play_sound(
            world,
            v.position,
            "alexsmobs:rocky_roller_earthquake",
            5,
            1.,
            1.,
        );
    }
}
fn add_native(mob: Entity<'_>) {
    if let Ok(g) = mob_ai::require_goal_control() {
        for (kind, priority, speed, target) in [
            (native_goal_kind::SWIM, 0, 1., ""),
            (native_goal_kind::WANDER, 3, 0.8, ""),
            (native_goal_kind::LOOK_AT_ENTITY, 4, 8., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 5, 1., ""),
            (native_goal_kind::ACTIVE_TARGET, 1, 1., "minecraft:villager"),
            (
                native_goal_kind::ACTIVE_TARGET,
                1,
                1.,
                "minecraft:wandering_trader",
            ),
            (native_goal_kind::ACTIVE_TARGET, 2, 1., "minecraft:player"),
            (native_goal_kind::REVENGE, 3, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v), Some(body)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
        mob.body(),
    ) else {
        return;
    };
    if mob.age() == Some(1) {
        add_native(mob);
    }
    let mut s = State::load(mob);
    let target = ai.target(mob);
    let angry = target.is_some_and(|id| {
        es.with_entity(world, id, |other| {
            living(other)
                && other
                    .view()
                    .is_some_and(|t| distance2(v.position, t.position) < 400.)
        })
        .unwrap_or(false)
    });
    if s.limit > 0 && s.cooldown == 0 {
        ai.stop(mob);
        if angry && s.earthquake == 0 && m.movement_collided(mob) == Some(true) {
            s.earthquake = s.limit;
            quake(world, mob, v, body);
        }
        if s.advance(random(10) as u32) {
            if s.counter == 1 {
                s.delta = roll_delta(s.yaw, v.motion);
            }
            mob.change(&EntityChange {
                mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_HEAD_YAW | abi::SET_BODY_YAW,
                motion: [
                    s.delta[0],
                    if s.counter == 1 { 0.27 } else { v.motion[1] },
                    s.delta[1],
                ],
                yaw: s.yaw,
                head_yaw: s.yaw,
                body_yaw: s.yaw,
                ..Default::default()
            });
        } else {
            mob.change(&EntityChange {
                mask: abi::SET_MOTION,
                motion: [0.; 3],
                ..Default::default()
            });
        }
        if angry && living(mob) {
            for id in es.entities_in(
                world,
                body.min.map(|x| x - 0.3),
                body.max.map(|x| x + 0.3),
                mob.id(),
            ) {
                es.with_entity(world, id, |other| {
                    if !living(other) || m.allied(mob, other) {
                        return;
                    }
                    let huge = target == Some(id);
                    ai.attack(world, mob, id, roll_damage(huge, random(2000)));
                    if let Some(t) = other.view()
                        && t.on_ground
                    {
                        let delta = launch(v.position, t.position, huge);
                        other.change(&EntityChange {
                            mask: abi::SET_MOTION,
                            motion: std::array::from_fn(|i| t.motion[i] + delta[i]),
                            ..Default::default()
                        });
                    }
                    if huge && s.limit > 0 {
                        s.limit = s.counter + 10;
                    }
                });
            }
        }
        if (s.counter > 2 && !moving(v.motion)) || !living(mob) {
            s.stop();
        }
        mob.set_step_height(1.);
    } else {
        mob.set_step_height(0.66_f32 as f64);
        s.counter = 0;
    }
    s.cooldown = s.cooldown.saturating_sub(1);
    s.earthquake = s.earthquake.saturating_sub(1);
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.limit > 0 { "roll" } else { "" },
            if angry { "angry" } else { "" },
        );
    }
    s.save(mob);
}
fn retreat_position(world: World<'_>, target: Entity<'_>) -> Option<[f64; 3]> {
    let v = target.view()?;
    let width = target.body().map_or(0.6, |b| b.max[0] - b.min[0]);
    let radius = 6. + random(2) as f64 + width;
    let [x, z] = forward(random(360) as f32);
    let mut p = Pos {
        x: (v.position[0] + x * radius) as i32,
        y: (v.position[1] + target.eye_height().unwrap_or(1.)) as i32,
        z: (v.position[2] + z * radius) as i32,
    };
    while p.y < 320 && !air(world, p) {
        p.y += 1;
    }
    while p.y > 1 && !world.face_sturdy(Pos { y: p.y - 1, ..p }, 1) {
        p.y -= 1;
    }
    (p.y < 320 && air(world, p) && world.face_sturdy(Pos { y: p.y - 1, ..p }, 1)).then_some([
        p.x as f64 + 0.5,
        p.y as f64 + 0.5,
        p.z as f64 + 0.5,
    ])
}
pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | IDLE_ROLL | ROLL)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let target = ai.target(mob);
    if key == ROLL {
        return s.limit > 0 && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if key == IDLE_ROLL {
        if phase == goal_phase::CAN_START {
            let [x, z] = forward(v.yaw).map(|a| if a.abs() > 0.5 { a.signum() as i32 } else { 0 });
            let p = pos(v.position);
            let target_alive =
                target.is_some_and(|id| es.with_entity(world, id, living).unwrap_or(false));
            return s.idle_roll_ready(v.on_ground, target_alive)
                && air(
                    world,
                    Pos {
                        x: p.x + x,
                        y: p.y - 1,
                        z: p.z + z,
                    },
                );
        }
        if phase == goal_phase::START {
            s.start(30 + random(30) as u32, v.yaw);
            s.save(mob);
        }
        return false;
    }
    if phase == goal_phase::STOP {
        s.timeout = 0;
        s.save(mob);
        ai.stop(mob);
        return false;
    }
    if s.limit > 0 {
        return false;
    }
    let Some(id) = target else { return false };
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return es.with_entity(world, id, living).unwrap_or(false);
    }
    if phase == goal_phase::TICK {
        es.with_entity(world, id, |enemy| {
            let Some(t) = enemy.view() else { return };
            ai.look_at(mob, t.position);
            let width = enemy.body().map_or(0.6, |b| b.max[0] - b.min[0]);
            let visible = |p: [f64; 3]| {
                let from = [t.position[0], t.position[1] + 0.5, t.position[2]];
                world.raycast(from, p, Some(id)).is_some_and(|(hit, _)| {
                    hit.is_none()
                        || hit.is_some_and(|b| {
                            b == pos(p)
                                || block(world, b).is_some_and(|(_, n)| {
                                    n.starts_with("minecraft:pointed_dripstone")
                                })
                        })
                })
            };
            if s.retreat
                .is_none_or(|p| distance2(p, t.position) > 60. || !visible(p))
            {
                s.retreat = retreat_position(world, enemy);
            }
            if s.timeout < 40
                && distance2(v.position, t.position).sqrt() <= 3. + width
                && let Some(p) = s.retreat
                && distance2(v.position, p) > 2.25
            {
                ai.walk_to(mob, p, 1.6);
                s.timeout += 1;
            } else {
                let yaw = (t.position[2] - v.position[2])
                    .atan2(t.position[0] - v.position[0])
                    .to_degrees() as f32
                    - 90.;
                s.start(30 + random(40) as u32, yaw);
            }
        });
        s.save(mob);
    }
    false
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let below = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    world.monster_spawn_dark(check.position) == Some(true)
        && (world.block_solid(below) == Some(true)
            || block(world, below).is_some_and(|(_, id)| {
                tags::require().is_ok_and(|t| {
                    t.contains(
                        "block",
                        "alexsmobs:rocky_roller_spawns",
                        id.split('[').next().unwrap_or(&id),
                    )
                })
            }))
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:falling_stalactite")
}
pub fn reflect(world: World<'_>, mob: Entity<'_>, damage: &str) {
    if matches!(
        damage,
        "minecraft:magic"
            | "minecraft:indirect_magic"
            | "minecraft:explosion"
            | "minecraft:player_explosion"
            | "minecraft:thorns"
    ) || mob.view().is_none_or(|v| moving(v.motion))
    {
        return;
    }
    let (Ok(ai), Ok(es), Ok(m)) = (mob_ai::require(), entities::require(), mobs::require()) else {
        return;
    };
    if let Some((_, direct)) = ai.damage_source() {
        es.with_entity(world, direct, |attacker| {
            if living(attacker) && m.kind(attacker) != Some(KIND) {
                attacker.hurt_by(mob.id(), "minecraft:thorns", 2.);
            }
        });
    }
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/rocky_roller");
    }
}
fn quake_effect(_: World<'_>, _: Entity<'_>, _: abi::EffectInstance) -> bool {
    true
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for e in [
        WorldExtension::MonsterSpawnDark,
        WorldExtension::BlockSolid,
        WorldExtension::DescribeState,
        WorldExtension::FallingBlock,
        WorldExtension::Surface,
        WorldExtension::Raycast,
    ] {
        c.require_extension(e)?;
    }
    mobs::require()?.require_extension(MobsExtension::MovementCollision)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_custom_effects()?;
    fx.require_effect_flags()?;
    fx.require_game_events()?;
    tags::require()?;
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
                ("minecraft:max_health", 10.),
                ("minecraft:armor", 20.),
                ("minecraft:follow_range", 20.),
                ("minecraft:knockback_resistance", 0.7_f32 as f64),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.25),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.2, 1.45, 1.2325],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 60,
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
        (
            ROLL,
            1,
            goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        ),
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (
            IDLE_ROLL,
            2,
            goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        ),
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
    m.on_death(reg, KIND, death)?;
    let fx = effects::require().map_err(missing)?;
    fx.mob_sounds(
        reg,
        KIND,
        "alexsmobs:rocky_roller_idle",
        "alexsmobs:rocky_roller_hurt",
        "alexsmobs:rocky_roller_hurt",
        "",
    )?;
    fx.register_custom_effect(
        reg,
        EARTHQUAKE,
        EffectCategory::Harmful,
        0xf0e9e1,
        &[],
        quake_effect,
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
    fn idle_roll_requires_ground_and_no_living_target() {
        let mut s = State::default();
        assert!(s.idle_roll_ready(true, false));
        assert!(!s.idle_roll_ready(true, true));
        assert!(!s.idle_roll_ready(false, false));
        s.start(30, 0.);
        assert!(!s.idle_roll_ready(true, false));
        s.stop();
        s.cooldown = 1;
        assert!(!s.idle_roll_ready(true, false));
        s.cooldown = 0;
        assert!(s.idle_roll_ready(true, false));
    }
    #[test]
    fn roll_lasts_through_limit_and_cools_down() {
        let mut s = State::default();
        s.start(30, 90.);
        for _ in 0..30 {
            assert!(s.advance(9));
        }
        assert!(!s.advance(9));
        assert_eq!((s.counter, s.limit, s.cooldown), (0, 0, 19));
        s.start(69, 0.);
        assert_eq!(s.limit, 0);
    }
    #[test]
    fn roll_and_launch_match_java_vectors() {
        let d = roll_delta(90., [0.1, 0., 0.2]);
        assert!((d[0] + 0.25).abs() < 1e-6 && (d[1] - 0.2).abs() < 1e-6);
        assert_eq!(launch([0.; 3], [2., 0., 0.], true), [0.5, 0.5, 0.]);
        assert!((roll_damage(true, 1999) - 6.999).abs() < 1e-6);
        assert_eq!(roll_damage(false, 0), 2.);
    }
    #[test]
    fn moving_threshold_and_immunities() {
        assert!(!moving([0.1, 0., 0.]));
        assert!(moving([0.15, 0., 0.]));
        assert!(!hurt_allowed("minecraft:fall"));
        assert!(!hurt_allowed("minecraft:falling_stalactite"));
        assert!(hurt_allowed("minecraft:mob_attack"));
    }
}
