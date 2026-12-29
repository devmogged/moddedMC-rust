//! Giant squid from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    lightning,
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:giant_squid";
pub const AVOID: u64 = 650902;
pub const MELEE: u64 = 650903;
pub const DEEP: u64 = 650904;
const BIOMES: &str = "minecraft:deep_ocean|minecraft:deep_cold_ocean|minecraft:deep_lukewarm_ocean|minecraft:deep_frozen_ocean";
const PREY: &str = "alexsmobs:giant_squid_targets";

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    last_hurt: Option<i32>,
    hold: u16,
    grab: bool,
    progress: f64,
    avoid: Option<i32>,
    delay: u8,
    destination: Option<[f64; 3]>,
    pressure: f64,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached(mob)
    }
    fn save(&self, mob: Entity<'_>) {
        crate::save_mob_state_cached(mob, self);
    }
    fn release(&mut self) {
        self.grab = false;
        self.hold = 0;
    }
}
// ServerEvents.onStruckByLightning. Prefer each actual victim. Older hosts only
// expose the first strike before the host takes its asymmetric AABB snapshot.
#[derive(Serialize, Deserialize)]
struct BlueSquid {
    #[serde(rename = "Blue")]
    blue: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversion_tick: Option<i64>,
}

impl BlueSquid {
    fn read(mob: Entity<'_>) -> Option<Self> {
        fastnbt::from_bytes(&mob.data(KIND)?).ok()
    }

    fn write(&self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|bytes| mob.set_data(KIND, &bytes))
    }
}

fn lightning_strike(world: World<'_>, [x, y, z]: [f64; 3], _: Option<u64>) {
    let Ok(es) = entities::require() else {
        return;
    };
    let ids = es.entities_in(
        world,
        [x - 3., y - 3., z - 3.],
        [x + 3., y + 9., z + 3.],
        -1,
    );
    for id in ids {
        es.with_entity(world, id, |source| {
            convert_squid(world, source, true);
        });
    }
}

fn hit_vanilla_squid(world: World<'_>, source: Entity<'_>, _: Entity<'_>) -> bool {
    convert_squid(world, source, false)
}

fn convert_squid(world: World<'_>, source: Entity<'_>, legacy_first_scan: bool) -> bool {
    let (Ok(es), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return false;
    };
    // The legacy position callback runs before the engine scans for victims, so
    // the newly published Giant needs its one-tick guard. The actual-victim
    // callback runs after that snapshot and must not suppress an unrelated bolt.
    let conversion_tick = if legacy_first_scan {
        let Some(now) = world.game_time() else {
            return false;
        };
        Some(now)
    } else {
        None
    };
    // Check the logical type too: giant squid use the very same carrier.
    if source.registry_id() != "minecraft:squid"
        || mobs.kind(source).is_some()
        || source.flags() & entities::ENTITY_ALIVE == 0
    {
        return false;
    }
    let Some(view) = source.view() else {
        return false;
    };
    let (new_id, legacy_name) = if let Ok(named) = mobs::require_named_conversions() {
        // An explicit refusal must not be retried through the older, less exact path.
        let Some(id) = named.spawn_with_source_name(world, KIND, source) else {
            return false;
        };
        (id, None)
    } else {
        // Older hosts offered only plain display text. Preserve the former behavior,
        // including not naming an ordinary squid after its vanilla carrier.
        let name = source
            .display_name()
            .filter(|name| !matches!(name.as_str(), "" | "Squid" | "entity.minecraft.squid"));
        let Some(id) = mobs.spawn_conversion(world, KIND, view.position) else {
            return false;
        };
        (id, name)
    };
    es.with_entity(world, new_id, |giant| {
        let blue = BlueSquid {
            blue: true,
            conversion_tick,
        };
        let rotation = EntityChange {
            mask: entities::SET_YAW | entities::SET_HEAD_YAW | entities::SET_BODY_YAW,
            yaw: view.yaw,
            head_yaw: view.yaw,
            body_yaw: view.yaw,
            ..Default::default()
        };
        if !blue.write(giant)
            || !mobs.make_persistent(giant)
            || !giant.change(&rotation)
            || !giant.set_pitch(view.pitch)
            || legacy_name.as_ref().is_some_and(|name| {
                giant.set_custom_name(&serde_json::json!({"text":name}).to_string()) != Some(true)
            })
            || !source.discard()
        {
            giant.discard();
            false
        } else {
            true
        }
    })
    .unwrap_or(false)
}

pub(super) fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    // The replacement is already present when the host processes this bolt.
    // Cancel its ignition and damage once, not subsequent strikes.
    if damage == "minecraft:lightning_bolt"
        && let Some(mut blue) = BlueSquid::read(mob)
        && blue.blue
        && let Some(tick) = blue.conversion_tick.take()
        && world.game_time() == Some(tick)
        && blue.write(mob)
    {
        if let Ok(mobs) = mobs::require() {
            mobs.set_on_fire(mob, 0);
        }
        return false;
    }
    damage != "minecraft:in_wall"
}

fn variant(blue: bool, depressurized: bool) -> &'static str {
    match (blue, depressurized) {
        (true, true) => "blue_depressurized",
        (true, false) => "blue",
        (false, true) => "depressurized",
        (false, false) => "",
    }
}

fn pos(at: [f64; 3]) -> Pos {
    Pos::from_coords(at)
}
fn center(p: Pos) -> [f64; 3] {
    p.center()
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    super::pack2_items::distance(a, b)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    water(world, p) && water(world, Pos { y: p.y + 1, ..p })
}
fn spawned(world: World<'_>, mob: Entity<'_>, reason: u8, _: u64, _: bool) -> bool {
    if reason == abi::natural_spawn_reason::NATURAL
        && let Some(v) = mob.view()
    {
        let mut p = pos(v.position);
        while p.y > 1 && water(world, p) {
            p.y -= 1;
        }
        let at = [
            f64::from(p.x) + 0.5,
            f64::from(p.y) + 3. + super::random(3) as f64,
            f64::from(p.z) + 0.5,
        ];
        if entities::require().is_ok_and(|es| es.mob_spawn_clear(world, KIND, at)) {
            mob.set_position(at);
        }
    }
    false
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/giant_squid");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    let mobs = mobs::require()?;
    mobs.require_extension(mobs::MobsExtension::ConversionSpawn)?;
    mobs.require_extension(mobs::MobsExtension::Taming)?;
    let es = entities::require()?;
    es.require_registry_id()?;
    for extension in [
        entities::EntitiesExtension::Movement,
        entities::EntitiesExtension::Carriers,
        entities::EntitiesExtension::Data,
        entities::EntitiesExtension::EntityEvents,
        entities::EntitiesExtension::DisplayName,
    ] {
        es.require_extension(extension)?;
    }
    lightning::require()?;
    mobs::require_presentation()?;
    effects::require()?.require_mob_sounds()?;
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
            carrier: "minecraft:squid",
            attributes: &[
                ("minecraft:max_health", 38.),
                ("minecraft:attack_damage", 8.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 35.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.9, 1.2, 1.02], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterCreature,
            weight: 3,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    if let Ok(victims) = lightning::require_vanilla_victims() {
        victims.on_hit(reg, "minecraft:squid", hit_vanilla_squid)?;
    } else {
        lightning::require()
            .map_err(missing)?
            .on_first_strike(reg, lightning_strike)?;
    }
    let ai = mob_ai::require().map_err(missing)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    for (key, priority, controls) in [
        (AVOID, 1, goal_control::MOVE),
        (MELEE, 2, 0),
        (DEEP, 3, goal_control::MOVE),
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
        "",
        "alexsmobs:giant_squid_hurt",
        "alexsmobs:giant_squid_hurt",
        "",
    )?;
    Ok(())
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
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State, wet: bool) {
    let (Ok(ai), Ok(es), Ok(m), Ok(g), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob_ai::require_goal_control(),
        mob.view(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(35.);
    let valid = |e: Entity<'_>| {
        e.flags() & entities::ENTITY_ALIVE != 0
            && !m.allied(mob, e)
            && g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
            && e.view()
                .is_some_and(|t| dist(v.position, t.position) <= range)
    };
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hurt != Some(stamp)
    {
        s.last_hurt = Some(stamp);
        if es.with_entity(world, id, |e| {
            valid(e) && m.kind(e) != Some(super::cachalot_whale::KIND)
        }) == Some(true)
        {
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
    let guardian = super::random(20) == 0;
    let prey = !wet && super::random(70) == 0;
    let mut best = None;
    if guardian || prey {
        for id in es.entities_matching(
            world,
            v.position.map(|x| x - range),
            v.position.map(|x| x + range),
            mob.id(),
            entities::ENTITY_HANGING
                | entities::ENTITY_PUSH_IGNORED
                | entities::ENTITY_NON_LIVING
                | entities::ENTITY_IS_PLAYER,
        ) {
            let Some(Some((priority, d))) = es.with_entity(world, id, |e| {
                if !valid(e) {
                    return None;
                }
                let kind = m.kind(e).unwrap_or_else(|| e.registry_id());
                let priority = if guardian
                    && kind == "minecraft:guardian"
                    && g.target_predicates(mob, id) & abi::native_target_predicate::LINE_OF_SIGHT
                        != 0
                {
                    0
                } else if prey
                    && tags::require().is_ok_and(|t| t.contains("entity_type", PREY, kind))
                {
                    1
                } else {
                    return None;
                };
                Some((priority, dist(v.position, e.view()?.position)))
            }) else {
                continue;
            };
            if best.is_none_or(|(p, old, _)| priority < p || (priority == p && d < old)) {
                best = Some((priority, d, id))
            }
        }
    }
    ai.set_target(world, mob, best.map(|(_, _, id)| id));
}
fn strike(hold: u16) -> bool {
    hold > 30 && hold.is_multiple_of(20)
}
fn grab_offset(progress: f64) -> f64 {
    2. + (1. - progress * 0.2) * 7.
}
fn gravity_water(
    no_ai: Option<bool>,
    contact: impl FnOnce() -> Option<(bool, bool, bool)>,
    fallback: impl FnOnce() -> bool,
) -> Option<bool> {
    match no_ai {
        Some(true) => None,
        Some(false) => Some(contact().map_or_else(fallback, |(body, _, _)| body)),
        None => Some(fallback()),
    }
}

fn land_pose(contact: Option<(bool, bool, bool)>, fallback: impl FnOnce() -> bool) -> bool {
    !contact.map_or_else(fallback, |(body, _, _)| body)
}

fn pressure(depth: u32) -> f64 {
    1. - f64::from(depth.min(10)) / 10.
}
fn ink(world: World<'_>, mob: Entity<'_>) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.emit_game_event(
            world,
            "minecraft:entity_interact",
            v.position,
            Some(mob.id()),
        );
        fx.play_sound(
            world,
            v.position,
            "minecraft:entity.squid.squirt",
            effects::SOUND_NEUTRAL,
            1.,
            0.5,
        );
        fx.particles(world, "minecraft:squid_ink", v.position, [0.5; 3], 0.1, 30);
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(v), Ok(ai)) = (mob.view(), mob_ai::require()) else {
        return;
    };
    let mut s = State::load(mob);
    let p = pos(v.position);
    let wet = water(world, p);
    if let Ok(m) = mobs::require() {
        let no_ai = mobs::require_lifecycle().ok().and_then(|l| l.no_ai(mob));
        if let Some(no_gravity) = gravity_water(no_ai, || mob.water_contact(), || wet) {
            m.set_no_gravity(mob, no_gravity);
        }
        if mob.age().is_some_and(|a| a % 100 == 0) {
            m.heal(mob, 2.);
        }
    }
    let mut motion = v.motion;
    if wet {
        motion = motion.map(|axis| axis * 0.9);
        if ai.target(mob).is_none() {
            motion[1] = v.motion[1] * 0.6;
        }
    }
    let submerged = wet
        && mob.body().is_some_and(|body| {
            water(
                world,
                pos([v.position[0], body.max[1] - 0.001, v.position[2]]),
            )
        });
    if !v.on_ground && !submerged {
        motion[1] -= 0.1;
    }
    if wet || (!v.on_ground && !submerged) {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    let previous = s.last_hurt;
    choose_target(world, mob, &mut s, wet);
    if previous != s.last_hurt && super::random(2) == 0 {
        ink(world, mob);
    }
    s.progress = (s.progress + if s.grab { 0.25 } else { -0.25 }).clamp(0., 5.);
    if s.grab {
        if let (Some((id, at)), Ok(es)) = (target(world, mob), entities::require()) {
            let yaw = f64::from(v.yaw.to_radians());
            let offset = grab_offset(s.progress);
            let to = [
                v.position[0] + yaw.sin() * offset,
                v.position[1],
                v.position[2] - yaw.cos() * offset,
            ];
            es.with_entity(world, id, |e| {
                e.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: std::array::from_fn(|i| to[i] - at[i]),
                    ..Default::default()
                });
            });
            if strike(s.hold) {
                ai.attack(world, mob, id, (3 + super::random(5)) as f32);
            }
            s.hold += 1;
            if s.hold > 1000 {
                s.release();
            }
        } else {
            s.release();
        }
    } else {
        s.hold = 0;
    }
    let depth = (0..10)
        .take_while(|dy| {
            let q = Pos { y: p.y + dy, ..p };
            water(world, q) || world.block_solid(q) == Some(true)
        })
        .count() as u32;
    let desired = pressure(depth);
    s.pressure += (desired - s.pressure).clamp(-0.1, 0.1);
    super::marine_rigs::overlay(
        world,
        mob,
        if s.pressure > 0.5 {
            "depressurized"
        } else {
            ""
        },
    );
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(
            world,
            mob,
            if s.grab {
                "grab"
            } else if land_pose(mob.water_contact(), || wet) {
                "land"
            } else {
                ""
            },
            variant(
                BlueSquid::read(mob).is_some_and(|data| data.blue),
                s.pressure > 0.5,
            ),
        );
    }
    if mob.age().is_some_and(|a| a % 20 == 0)
        && (super::config::seasons().april_fools
            || mobs::require_lifecycle()
                .ok()
                .and_then(|l| l.name(mob))
                .is_some_and(|name| name.to_lowercase().contains("squid games!!")))
        && let Ok(fx) = effects::require()
    {
        fx.play_sound(
            world,
            v.position,
            "alexsmobs:giant_squid_games",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
    s.save(mob);
}
fn deep_y(original: i32, floor: i32, surface: i32, roll: u64) -> i32 {
    let depth = surface - floor;
    if depth < 10 {
        original
    } else {
        floor + 1 + (roll % ((f64::from(depth) * 0.4) as u64)) as i32
    }
}
fn deep_water(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    for _ in 0..15 {
        let mut q = Pos {
            x: p.x + super::random(16) as i32 - 8,
            y: p.y + super::random(32) as i32 - 16,
            z: p.z + super::random(16) as i32 - 8,
        };
        if !water(world, q) {
            continue;
        }
        let mut floor = q.y;
        let mut surface = q.y;
        while floor > -64 && water(world, Pos { y: floor, ..q }) {
            floor -= 1;
        }
        while surface < 320 && water(world, Pos { y: surface, ..q }) {
            surface += 1;
        }
        q.y = deep_y(q.y, floor, surface, super::random(u64::MAX));
        return Some(center(q));
    }
    None
}
fn nearest_whale(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> Option<i32> {
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return None;
    };
    es.entities_matching(
        world,
        at.map(|x| x - 50.),
        at.map(|x| x + 50.),
        mob.id(),
        entities::ENTITY_HANGING
            | entities::ENTITY_PUSH_IGNORED
            | entities::ENTITY_NON_LIVING
            | entities::ENTITY_IS_PLAYER,
    )
    .into_iter()
    .filter_map(|id| {
        es.with_entity(world, id, |e| {
            (m.kind(e) == Some(super::cachalot_whale::KIND)
                && e.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| e.view().map(|v| (id, dist(at, v.position))))
                .flatten()
        })
        .flatten()
    })
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .map(|(id, _)| id)
}
fn whale_position(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            (e.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| e.view().map(|v| v.position))
                .flatten()
        })
        .flatten()
}
fn flee_speed(distance: f64) -> f64 {
    if distance < 20. { 1.9 } else { 1.3 }
}
fn can_start_avoid(wet: bool, horizontal_collision: bool) -> bool {
    wet && !horizontal_collision
}
pub fn owns(key: u64) -> bool {
    matches!(key, AVOID | MELEE | DEEP)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let p = pos(v.position);
    let wet = water(world, p);
    match key {
        AVOID => match phase {
            goal_phase::CAN_START => {
                if !can_start_avoid(wet, mob.horizontal_collision() == Some(true)) {
                    return false;
                }
                if s.delay > 0 {
                    s.delay -= 1;
                    s.save(mob);
                    return false;
                }
                s.avoid = nearest_whale(world, mob, v.position);
                if s.avoid.is_none() {
                    s.delay = 50 + super::random(50) as u8;
                }
                s.save(mob);
                return s.avoid.is_some();
            }
            goal_phase::CONTINUE => {
                return mob.horizontal_collision() != Some(true)
                    && s.avoid
                        .and_then(|id| whale_position(world, id))
                        .is_some_and(|at| dist(v.position, at) < 60.);
            }
            goal_phase::START | goal_phase::TICK => {
                if let Some(at) = s.avoid.and_then(|id| whale_position(world, id)) {
                    let d = dist(v.position, at);
                    if d > 0. {
                        let length = 12. + super::random(5) as f64;
                        ai.walk_to(
                            mob,
                            std::array::from_fn(|i| {
                                v.position[i] + (v.position[i] - at[i]) * length / d
                            }),
                            flee_speed(d),
                        );
                    }
                }
            }
            goal_phase::STOP => {
                s.avoid = None;
                ai.stop(mob);
            }
            _ => {}
        },
        MELEE => match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => {
                return wet && target(world, mob).is_some();
            }
            goal_phase::START | goal_phase::TICK => {
                if let Some((_, at)) = target(world, mob) {
                    let d = dist(v.position, at);
                    if d < 7.
                        && world
                            .raycast(v.position, at, Some(mob.id()))
                            .is_some_and(|(block, _)| block.is_none())
                    {
                        s.grab = true;
                        ai.look_at(mob, at);
                    } else {
                        ai.walk_to(mob, at, 1.);
                    }
                }
            }
            goal_phase::STOP => {
                s.release();
                ai.stop(mob);
            }
            _ => {}
        },
        DEEP => match phase {
            goal_phase::CAN_START => {
                s.destination = if (wet
                    || world.fluid_id(p).is_some_and(|f| {
                        matches!(f.as_str(), "minecraft:lava" | "minecraft:flowing_lava")
                    }))
                    && mobs::require().is_ok_and(|m| m.passengers(mob).is_empty())
                    && (target(world, mob).is_none() || s.grab)
                    && (!ai.navigating(mob) || super::random(30) == 0)
                {
                    deep_water(world, p)
                } else {
                    None
                };
                s.save(mob);
                return s.destination.is_some();
            }
            goal_phase::START => {
                if let Some(at) = s.destination {
                    ai.walk_to(mob, at, 1.);
                }
            }
            goal_phase::STOP => s.destination = None,
            _ => {}
        },
        _ => return false,
    }
    s.save(mob);
    false
}

#[cfg(test)]
mod tests {
    use super::{BlueSquid, variant};

    #[test]
    fn blue_variant_survives_pressure_changes_and_conversion_guard_retirement() {
        let blue = BlueSquid {
            blue: true,
            conversion_tick: None,
        };
        let bytes = fastnbt::to_bytes(&blue).unwrap();
        let restored: BlueSquid = fastnbt::from_bytes(&bytes).unwrap();
        assert!(restored.conversion_tick.is_none());
        assert_eq!(variant(restored.blue, false), "blue");
        assert_eq!(variant(restored.blue, true), "blue_depressurized");
        assert_eq!(variant(false, true), "depressurized");
        assert_eq!(variant(false, false), "");
    }
}

#[cfg(test)]
mod land_pose_tests {
    use super::land_pose;
    use std::cell::Cell;

    #[test]
    fn known_body_contact_selects_land_without_using_point_fluid() {
        assert!(!land_pose(Some((true, false, false)), || {
            panic!("known body water must not use the fallback")
        }));
        assert!(land_pose(Some((false, true, true)), || {
            panic!("eyes and lava must not replace the body water flag")
        }));
        assert!(land_pose(Some((false, false, false)), || {
            panic!("known dry body must not use the fallback")
        }));
    }

    #[test]
    fn unavailable_body_contact_preserves_the_existing_land_predicate() {
        for wet in [false, true] {
            let reads = Cell::new(0);
            assert_eq!(
                land_pose(None, || {
                    reads.set(reads.get() + 1);
                    wet
                }),
                !wet
            );
            assert_eq!(reads.get(), 1);
        }
    }
}

#[cfg(test)]
mod gravity_water_tests {
    use super::gravity_water;
    use std::cell::Cell;

    #[test]
    fn known_no_ai_skips_gravity_write_and_contact_queries() {
        assert_eq!(
            gravity_water(
                Some(true),
                || panic!("NoAI must not query body contact"),
                || panic!("NoAI must not use the fallback"),
            ),
            None
        );
    }

    #[test]
    fn enabled_ai_uses_known_body_water_only() {
        for (contact, expected) in [
            ((true, false, false), true),
            ((false, true, true), false),
            ((false, false, false), false),
        ] {
            assert_eq!(
                gravity_water(
                    Some(false),
                    || Some(contact),
                    || panic!("known body contact must not use the fallback"),
                ),
                Some(expected)
            );
        }
    }

    #[test]
    fn enabled_ai_unknown_contact_retains_point_water() {
        for wet in [false, true] {
            let reads = Cell::new(0);
            assert_eq!(
                gravity_water(
                    Some(false),
                    || None,
                    || {
                        reads.set(reads.get() + 1);
                        wet
                    },
                ),
                Some(wet)
            );
            assert_eq!(reads.get(), 1);
        }
    }

    #[test]
    fn unknown_no_ai_preserves_the_previous_point_based_write() {
        for wet in [false, true] {
            let reads = Cell::new(0);
            assert_eq!(
                gravity_water(
                    None,
                    || panic!("unknown NoAI must not assume enabled AI"),
                    || {
                        reads.set(reads.get() + 1);
                        wet
                    },
                ),
                Some(wet)
            );
            assert_eq!(reads.get(), 1);
        }
    }
}
