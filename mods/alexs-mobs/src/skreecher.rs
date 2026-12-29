//! Skreecher from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind, native_target_predicate},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:skreecher";
pub const FOLLOW: u64 = 0x534b_5201;
pub const WANDER: u64 = 0x534b_5202;
pub const AVOID: u64 = 0x534b_5203;
pub const TARGET: u64 = 0x534b_5204;
const WARDEN: &str = "minecraft:warden";
const MAX_GAP: f64 = 4.;
const GROUND_SIZE: [f32; 3] = [0.99, 1.35, 1.35 * 0.85];
const CLINGING_SIZE: [f32; 3] = [0.99, 0.95, 0.95 * 0.85];
const WARDEN_BIOMES: &str = "#alexsmobs:skreechers_can_spawn_wardens";

#[derive(Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
struct State {
    clinging: bool,
    jumping: bool,
    clapping: bool,
    gap: f64,
    cooldown: u32,
    clap_tick: u32,
    attempted: bool,
    destinations: [Option<[f64; 3]>; 2],
    last_hit: Option<i32>,
    unseen: u32,
}
impl State {
    fn load(e: Entity<'_>) -> Self {
        crate::load_mob_state_cached(e)
    }
    fn save(&self, e: Entity<'_>) {
        crate::save_mob_state_cached(e, self);
    }
    fn stop_clapping(&mut self) {
        self.clapping = false;
        self.clap_tick = 0;
    }
    fn hurt(&mut self, roll: u64) {
        self.clinging = false;
        self.stop_clapping();
        self.cooldown = 200 + (roll % 200) as u32;
    }
    fn ceiling_motion(&mut self, technical: f64, fluid: bool, alive: bool) -> f64 {
        if self.clinging {
            if technical > MAX_GAP || !alive || self.cooldown > 0 || fluid {
                self.clinging = false;
                return 0.;
            }
            let gap = (technical - self.gap).max(0.);
            let goal = technical.min(MAX_GAP);
            self.gap += (goal - self.gap).clamp(-0.15, 0.15);
            if self.gap < 1. { -0.015 } else { gap * 0.5 }
        } else {
            if technical < MAX_GAP && self.cooldown == 0 && alive && !fluid {
                self.clinging = true;
            }
            self.gap = (self.gap - 0.5).max(0.);
            0.
        }
    }
    fn attempt(&mut self, enabled: bool) -> bool {
        if self.clap_tick >= 100 && !self.attempted && enabled {
            self.attempted = true;
            true
        } else {
            false
        }
    }
}
fn pos(v: [f64; 3]) -> Pos {
    Pos::from_coords(v)
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn horizontal2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}
fn living(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
}
fn ceiling(world: World<'_>, mut p: Pos) -> Option<Pos> {
    while p.y < 320 {
        if world.face_sturdy(p, 0) {
            return Some(p);
        }
        // Do not search through unloaded chunks.
        world.block_solid(p)?;
        p.y += 1;
    }
    None
}
fn visible(world: World<'_>, a: Entity<'_>, b: Entity<'_>) -> bool {
    let (Some(a_view), Some(b_view)) = (a.view(), b.view()) else {
        return false;
    };
    let mut from = a_view.position;
    let mut to = b_view.position;
    from[1] += a.eye_height().unwrap_or(1.);
    to[1] += b.eye_height().unwrap_or(1.);
    world
        .raycast(from, to, Some(a.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn wardens(world: World<'_>, mob: Entity<'_>, min: [f64; 3], max: [f64; 3]) -> Vec<i32> {
    let Ok(es) = entities::require() else {
        return Vec::new();
    };
    es.entities_matching(
        world,
        min,
        max,
        mob.id(),
        entities::ENTITY_HANGING
            | entities::ENTITY_PUSH_IGNORED
            | entities::ENTITY_NON_LIVING
            | entities::ENTITY_IS_PLAYER,
    )
    .into_iter()
    .filter(|&id| {
        es.with_entity(world, id, |e| e.registry_id() == WARDEN && living(e))
            .unwrap_or(false)
    })
    .collect()
}
fn nearest_warden(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> Option<[f64; 3]> {
    let es = entities::require().ok()?;
    wardens(world, mob, at.map(|n| n - 6.), at.map(|n| n + 6.))
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| e.view().map(|v| v.position))
                .flatten()
        })
        .filter(|&p| distance2(at, p) < 36.)
        .min_by(|&a, &b| distance2(at, a).total_cmp(&distance2(at, b)))
}
fn sound(tick: u32) -> Option<(&'static str, f32)> {
    if tick.is_multiple_of(8) {
        Some(("alexsmobs:skreecher_clap", 3.))
    } else if tick.is_multiple_of(15) {
        Some(("alexsmobs:skreecher_call", 4.))
    } else {
        None
    }
}
fn steer(mob: Entity<'_>, destination: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let distance = distance2(v.position, destination).sqrt();
    if distance < 1e-6 {
        return;
    }
    let motion = std::array::from_fn(|i| {
        v.motion[i]
            + (destination[i] - v.position[i]) * speed * 0.035 / distance
                * if i == 1 { 0.15 } else { 1. }
    });
    mob.change(&EntityChange {
        mask: abi::SET_MOTION,
        motion,
        ..Default::default()
    });
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(g), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        mob_ai::require_goal_control(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    let valid = |e: Entity<'_>| {
        living(e)
            && !matches!(m.game_mode(e), Some(1 | 3))
            && g.target_predicates(mob, e.id()) & native_target_predicate::CAN_ATTACK != 0
    };
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        if es.with_entity(world, id, valid).unwrap_or(false) {
            ai.set_target(world, mob, Some(id));
            s.unseen = 0;
            return;
        }
    }
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(64.);
    if let Some(id) = ai.target(mob)
        && es
            .with_entity(world, id, |e| {
                if !valid(e)
                    || e.view()
                        .is_none_or(|t| distance2(v.position, t.position) > range * range)
                {
                    return false;
                }
                s.unseen = if visible(world, mob, e) {
                    0
                } else {
                    s.unseen.saturating_add(1)
                };
                s.unseen <= 60
            })
            .unwrap_or(false)
    {
        return;
    }
    ai.set_target(world, mob, None);
    if random(10) != 0 {
        return;
    }
    let [x, _, z] = v.position;
    let mut best = (range * range, None);
    for id in es.players(world) {
        if id == mob.id() {
            continue;
        }
        if let Some(Some(d)) = es.with_entity(world, id, |e| {
            let t = e.view()?;
            if t.position[0] < x - 16.495
                || t.position[0] > x + 16.495
                || t.position[1] < -64.
                || t.position[1] > 320.
                || t.position[2] < z - 16.495
                || t.position[2] > z + 16.495
            {
                return None;
            }
            (valid(e) && visible(world, mob, e)).then(|| distance2(v.position, t.position))
        }) && d < best.0
        {
            best = (d, Some(id));
        }
    }
    ai.set_target(world, mob, best.1);
    s.unseen = 0;
}

fn publish_skreecher(world: World<'_>, mob: Entity<'_>, s: &State) {
    let Ok(p) = mobs::require_presentation() else {
        return;
    };
    p.set(
        world,
        mob,
        if s.clapping { "clap" } else { "" },
        if s.clinging { "clinging" } else { "" },
    );
    if !s.clinging {
        p.set_parts(world, mob, &[]);
        return;
    }
    let mut body = mobs::MobPart::new("body");
    body.rotation[0] = 30_f32.to_radians();
    body.translation[1] = 8.5;
    let mut head = mobs::MobPart::new("head");
    head.rotation[0] = -30_f32.to_radians();
    head.translation[1] = 3.;
    let mut left = mobs::MobPart::new("leftArmPivot");
    left.rotation[0] = -210_f32.to_radians();
    left.translation[1] = -1.;
    let mut right = left;
    right.name = "rightArmPivot";
    let mut left_arm = mobs::MobPart::new("leftArm");
    left_arm.scale[1] = 0.3 + s.gap.clamp(0., MAX_GAP) as f32;
    let mut right_arm = left_arm;
    right_arm.name = "rightArm";
    p.set_parts(world, mob, &[body, head, left, right, left_arm, right_arm]);
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    if mobs::require_lifecycle().is_ok_and(|l| l.no_ai(mob) == Some(true)) {
        publish_skreecher(world, mob, &State::load(mob));
        return;
    }
    let (Ok(m), Ok(ai), Ok(es), Ok(fx), Some(v), Some(body)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        effects::require(),
        mob.view(),
        mob.body(),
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
    let p = pos(v.position);
    let technical = ceiling(world, p).map_or(f64::INFINITY, |c| f64::from(c.y) - body.max[1]);
    let fluid = world.fluid_id(p).is_some_and(|id| id != "minecraft:empty")
        || mob.water_contact().is_some_and(|w| w.0);
    let alive = living(mob);
    let mut motion = v.motion;
    motion[1] += s.ceiling_motion(technical, fluid, alive);
    if v.on_ground
        && s.cooldown == 0
        && !s.clinging
        && !s.jumping
        && alive
        && random(10000) < 85
        && technical > MAX_GAP
        && !world.can_see_sky(p)
    {
        s.jumping = true;
    }
    if s.jumping {
        if alive && !world.can_see_sky(p) && !s.clinging && (v.on_ground || technical > 0.05) {
            s.gap = 1.5;
            motion[1] += 0.2;
            fx.particles(
                world,
                "minecraft:sculk_charge_pop",
                [v.position[0], v.position[1] - 0.2, v.position[2]],
                [0.25, 0., 0.25],
                0.2,
                3,
            );
        } else {
            s.jumping = false;
        }
    }
    s.cooldown = s.cooldown.saturating_sub(1);
    if !alive || (s.cooldown > 0 && s.clinging) {
        motion[1] -= 0.25;
    }
    m.set_no_gravity(mob, s.clinging);
    // Only the clinging box is wider than tall, even after age or scale
    // modifiers. Its saved pose can differ from the initial box on reload.
    let clinging_box = body.max[0] - body.min[0] > body.max[1] - body.min[1];
    if clinging_box != s.clinging {
        mob.set_mob_dimensions(if s.clinging {
            CLINGING_SIZE
        } else {
            GROUND_SIZE
        });
    }
    if motion != v.motion {
        mob.change(&EntityChange {
            mask: abi::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if s.clapping && alive && s.cooldown == 0 {
        if let Some((key, volume)) = sound(s.clap_tick) {
            fx.play_sound(world, v.position, key, 5, volume, 1.);
            if s.clap_tick.is_multiple_of(8) {
                fx.emit_game_event(world, "minecraft:entity_action", v.position, Some(mob.id()));
                for id in wardens(
                    world,
                    mob,
                    [v.position[0] - 35., -64., v.position[2] - 35.],
                    [
                        v.position[0] + 35.,
                        v.position[1] + if s.clinging { 5. } else { 25. },
                        v.position[2] + 35.,
                    ],
                ) {
                    es.with_entity(world, id, |w| {
                        if visible(world, w, mob) {
                            ai.set_target(world, w, Some(mob.id()));
                        }
                    });
                }
            }
        }
        if s.attempt(super::config::skreechers_summon_warden()) {
            let mut floor = Pos { y: p.y - 1, ..p };
            while floor.y > -64 && !world.face_sturdy(floor, 1) {
                floor.y -= 1;
            }
            if world.face_sturdy(floor, 1)
                && world.in_biome(floor, WARDEN_BIOMES) == Some(true)
                && wardens(
                    world,
                    mob,
                    [v.position[0] - 35., -64., v.position[2] - 35.],
                    [
                        v.position[0] + 35.,
                        v.position[1] + if s.clinging { 5. } else { 25. },
                        v.position[2] + 35.,
                    ],
                )
                .is_empty()
                && let Some(id) = m.spawn(
                    world,
                    WARDEN,
                    [v.position[0], f64::from(floor.y + 1), v.position[2]],
                )
            {
                es.with_entity(world, id, |w| ai.set_target(world, w, Some(mob.id())));
            }
        }
        s.clap_tick = s.clap_tick.saturating_add(1);
        let valid = ai.target(mob).is_some_and(|id| {
            es.with_entity(world, id, |e| {
                living(e)
                    && visible(world, mob, e)
                    && e.view()
                        .is_some_and(|t| horizontal2(v.position, t.position) <= 400.)
                    && fx.has_effect(e, "minecraft:invisibility") == Some(false)
                    && fx.has_effect(mob, "minecraft:blindness") == Some(false)
            })
            .unwrap_or(false)
        });
        if !valid {
            s.stop_clapping();
        }
    }
    publish_skreecher(world, mob, &s);
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, FOLLOW | WANDER | AVOID | TARGET)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if key == TARGET {
        if phase == goal_phase::TICK {
            choose_target(world, mob, &mut s);
            s.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key != FOLLOW {
            s.destinations[usize::from(key == AVOID)] = None;
            s.save(mob);
        }
        return false;
    }
    if key == FOLLOW {
        let Some(id) = ai.target(mob) else {
            return false;
        };
        if s.cooldown > 0 {
            return false;
        }
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return es.with_entity(world, id, living).unwrap_or(false);
        }
        if phase == goal_phase::START
            && let Ok(fx) = effects::require()
        {
            fx.play_sound(world, v.position, "alexsmobs:skreecher_detect", 5, 6., 1.);
        }
        if phase == goal_phase::TICK {
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else { return };
                ai.look_at(mob, t.position);
                if s.clinging {
                    let q = pos(t.position);
                    if let Some(c) = ceiling(world, Pos { y: q.y + 1, ..q }) {
                        steer(
                            mob,
                            [
                                t.position[0],
                                f64::from(c.y) - random(4000) as f64 / 1000.,
                                t.position[2],
                            ],
                            1.2,
                        );
                    }
                } else {
                    ai.walk_to(mob, t.position, 1.);
                }
                if horizontal2(v.position, t.position) < 6.25 {
                    s.clapping = true;
                }
            });
            s.save(mob);
        }
        return true;
    }
    let slot = usize::from(key == AVOID);
    if phase == goal_phase::CAN_START {
        s.destinations[slot] = if key == AVOID {
            nearest_warden(world, mob, v.position).map(|p| {
                let d = horizontal2(p, v.position).sqrt().max(0.001);
                [
                    v.position[0] + (v.position[0] - p[0]) * 8. / d,
                    v.position[1],
                    v.position[2] + (v.position[2] - p[2]) * 8. / d,
                ]
            })
        } else if random(25) == 0 {
            let q = pos(v.position);
            let p = Pos {
                x: q.x + random(32) as i32 - 16,
                y: q.y - 4,
                z: q.z + random(32) as i32 - 16,
            };
            if s.clinging {
                ceiling(world, p).map(|c| {
                    [
                        f64::from(c.x) + 0.5,
                        f64::from(c.y) - random(4) as f64 + 0.5,
                        f64::from(c.z) + 0.5,
                    ]
                })
            } else {
                Some([f64::from(p.x) + 0.5, v.position[1], f64::from(p.z) + 0.5])
            }
        } else {
            None
        };
        s.save(mob);
        return s.destinations[slot].is_some();
    }
    let Some(p) = s.destinations[slot] else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return if s.clinging {
            distance2(v.position, p) > 1.
        } else {
            ai.navigating(mob)
        };
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        let speed = if key == AVOID
            && nearest_warden(world, mob, v.position)
                .is_some_and(|p| distance2(p, v.position) < 49.)
        {
            1.2
        } else {
            1.
        };
        if s.clinging {
            steer(mob, p, speed);
        } else if phase == goal_phase::START {
            ai.walk_to(mob, p, speed);
        }
        return true;
    }
    false
}
pub fn hurt(mob: Entity<'_>, damage: &str) -> bool {
    if damage == "minecraft:fall" {
        return false;
    }
    let mut s = State::load(mob);
    s.hurt(random(200));
    s.save(mob);
    if let Ok(m) = mobs::require() {
        m.set_no_gravity(mob, false);
    }
    true
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let below = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let mut state = [content::UNLOADED_STATE];
    world.monster_spawn_dark(check.position) == Some(true)
        && world.read(&[below], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|id| id == "minecraft:sculk")
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/skreecher");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for e in [
        WorldExtension::MonsterSpawnDark,
        WorldExtension::DescribeState,
        WorldExtension::FaceSturdy,
        WorldExtension::BlockSolid,
        WorldExtension::Surface,
        WorldExtension::FluidId,
        WorldExtension::Raycast,
    ] {
        c.require_extension(e)?;
    }
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?.require_parts()?;
    mob_ai::require_goal_control()?;
    let fx = effects::require()?;
    fx.require_effect_flags()?;
    fx.require_mob_sounds()?;
    fx.require_game_events()?;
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
                ("minecraft:max_health", 2.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 64.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, GROUND_SIZE, false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:deep_dark&!#forge:no_default_monsters",
            category: SpawnCategory::Monster,
            weight: 10,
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
        (FOLLOW, 2, goal_control::MOVE | goal_control::LOOK),
        (AVOID, 3, goal_control::MOVE),
        (WANDER, 3, goal_control::MOVE),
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
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:skreecher_hurt",
        "alexsmobs:skreecher_hurt",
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
