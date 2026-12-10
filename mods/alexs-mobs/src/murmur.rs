//! Murmur and its independently moving head (Alex's Mobs 1.22.9).
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind, native_target_predicate},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:murmur";
pub const HEAD: &str = "alexsmobs:murmur_head";
pub const LEAVE: u64 = 0x4d55_1001;
pub const WANDER: u64 = 0x4d55_1002;
pub const ATTACK: u64 = 0x4d55_1003;
const BIOMES: &str = "#minecraft:is_overworld&!#minecraft:is_ocean&!#forge:is_mushroom&!minecraft:deep_dark|terralith:cave/andesite_caves|terralith:cave/desert_caves|terralith:cave/diorite_caves|terralith:cave/granite_caves|terralith:cave/ice_caves|terralith:cave/infested_caves|terralith:cave/thermal_caves|terralith:cave/crystal_caves|terralith:cave/frostfire_caves|terralith:cave/mantle_caves|terralith:cave/deep_caves|terralith:cave/tuff_caves|minecraft:cherry_grove|biomesoplenty:snowblossom_grove";
const HEIGHT: f64 = 1.45_f32 as f64;
const KIMONO: &str = "alexsmobs:unsettling_kimono";

pub(super) fn undead(tags: tags::Tags, kind: &str) -> bool {
    // These registered mod types report MobType.UNDEAD in the release.
    matches!(
        kind,
        "alexsmobs:bone_serpent"
            | "alexsmobs:bone_serpent_part"
            | "alexsmobs:soul_vulture"
            | "alexsmobs:skelewag"
            | KIND
            | HEAD
    ) || tags.contains("entity_type", "minecraft:undead", kind)
}

fn item_target_veto(_: World<'_>, mob: Entity<'_>, candidate: Entity<'_>, _: u32) -> bool {
    let kind = mobs::require()
        .ok()
        .and_then(|m| m.kind(mob))
        .unwrap_or_else(|| mob.registry_id());
    // Custom mobs may use a carrier outside the native arthropod tag.
    let arthropod = if kind.starts_with("alexsmobs:") {
        matches!(
            kind,
            "alexsmobs:endergrade"
                | "alexsmobs:crimson_mosquito"
                | "alexsmobs:centipede_head"
                | "alexsmobs:centipede_body"
                | "alexsmobs:centipede_tail"
                | "alexsmobs:cockroach"
                | "alexsmobs:mantis_shrimp"
                | "alexsmobs:lobster"
                | "alexsmobs:leafcutter_ant"
                | "alexsmobs:tarantula_hawk"
                | "alexsmobs:triops"
                | "alexsmobs:fly"
                | "alexsmobs:warped_mosco"
        )
    } else {
        mob.is_arthropod() == Some(true)
    };
    if arthropod
        && effects::require()
            .is_ok_and(|fx| fx.has_effect(candidate, super::brewing::BUG_PHEROMONES) == Some(true))
        && !mobs::require()
            .ok()
            .and_then(|m| m.last_hurt_by_mob(mob))
            .is_some_and(|(id, _)| id == candidate.id())
    {
        return false;
    }
    let Ok(tags) = tags::require() else {
        return true;
    };
    if !undead(tags, kind) || tags.contains("entity_type", "alexsmobs:ignores_kimono", kind) {
        return true;
    }
    if mob_ai::require().is_ok_and(|ai| {
        ai.last_hurt_by(mob)
            .is_some_and(|(id, _)| id == candidate.id())
    }) {
        return true;
    }
    !moddedmc_api::equipment::require()
        .ok()
        .and_then(|equipment| equipment.living_armor(candidate))
        .is_some_and(|armor| armor[1] == KIMONO)
}

fn kimono_components() -> fastnbt::Value {
    use fastnbt::Value;
    fn text(value: &str) -> Value {
        Value::String(value.into())
    }
    fn map(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
        Value::Compound(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }
    // AMItemRegistry.java:53,199,336; ItemModArmor.java:110–117.
    let attributes = [
        ("minecraft:armor", "alexsmobs:unsettling_kimono/armor", 3.),
        (
            "minecraft:block_interaction_range",
            "alexsmobs:unsettling_kimono/block_reach",
            2.,
        ),
        (
            "minecraft:entity_interaction_range",
            "alexsmobs:unsettling_kimono/entity_reach",
            2.,
        ),
    ]
    .map(|(attribute, id, amount)| {
        map([
            ("type", text(attribute)),
            ("id", text(id)),
            ("amount", Value::Double(amount)),
            ("operation", text("add_value")),
            ("slot", text("chest")),
        ])
    });
    map([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(16 * 8)),
        ("minecraft:damage", Value::Int(0)),
        ("minecraft:enchantable", map([("value", Value::Int(15))])),
        (
            "minecraft:repairable",
            map([("items", text("#minecraft:wool"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            map([
                ("slot", text("chest")),
                ("equip_sound", text("minecraft:item.armor.equip_leather")),
                ("asset_id", text("minecraft:leather")),
            ]),
        ),
    ])
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    partner: Option<[u8; 16]>,
    destinations: [Option<[f64; 3]>; 2],
    time: u32,
    cooldown: u8,
    extended: bool,
    angry: bool,
    emerge: [f64; 3],
}
impl State {
    fn load(e: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(e))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, e: Entity<'_>) {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(e, &b);
        }
    }
    fn begin(&mut self, position: [f64; 3]) {
        self.time = 0;
        self.cooldown = 0;
        self.emerge = [position[0], position[1] + 0.5, position[2]];
        self.extended = true;
        self.angry = false;
    }
    fn stop(&mut self) {
        self.time = 0;
        self.extended = false;
        self.angry = false;
    }
    fn step(&mut self, body_distance: f64) -> bool {
        self.extended = body_distance <= 64. && self.cooldown == 0;
        let roar = self.extended && self.time > 30 && !self.angry;
        if self.extended && self.time > 30 {
            self.angry = true;
        } else if self.cooldown > 0 && body_distance <= 64. {
            self.angry = false;
        }
        roar
    }
    fn advance(&mut self) {
        self.time = self.time.saturating_add(1);
        self.cooldown = self.cooldown.saturating_sub(1);
    }
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}
fn circle(origin: [f64; 3], target_y: f64, time: u32) -> [f64; 3] {
    let angle = (30. * f64::from(time)).to_radians();
    [
        origin[0] - 2.5 * angle.sin(),
        (origin[1] + 2.).max(target_y),
        origin[2] + 2.5 * angle.cos(),
    ]
}
fn neck(body: [f64; 3]) -> [f64; 3] {
    [body[0], body[1] + HEIGHT - 0.4 + 0.55, body[2]]
}
fn toward(from: [f64; 3], to: [f64; 3], speed: f64) -> [f64; 3] {
    let d = distance(from, to);
    if d < 1e-8 {
        [0.; 3]
    } else {
        std::array::from_fn(|i| (to[i] - from[i]) * speed / d)
    }
}
fn alive(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
}
fn orphan_expired(age: Option<i32>) -> bool {
    age.is_some_and(|age| age > 20)
}
fn partner(world: World<'_>, e: Entity<'_>, s: &State, kind: &str) -> Option<i32> {
    let m = mobs::require().ok()?;
    let id = m.by_uuid(world, &s.partner?)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |other| {
            (m.kind(other) == Some(kind) && State::load(other).partner == m.uuid(e)).then_some(id)
        })
        .flatten()
}
fn sound(world: World<'_>, at: [f64; 3], id: &str, volume: f32) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, at, id, 5, volume, 1.);
    }
}
fn target_valid(world: World<'_>, e: Entity<'_>, id: i32, linked: Option<i32>) -> bool {
    linked != Some(id)
        && mob_ai::require_goal_control()
            .is_ok_and(|g| g.target_predicates(e, id) & native_target_predicate::CAN_ATTACK != 0)
        && entities::require().is_ok_and(|es| es.with_entity(world, id, alive).unwrap_or(false))
}
fn choose_target(world: World<'_>, e: Entity<'_>, linked: Option<i32>) {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), e.view()) else {
        return;
    };
    if ai
        .target(e)
        .is_some_and(|id| target_valid(world, e, id, linked))
    {
        return;
    }
    ai.set_target(world, e, None);
    let player = random(10) == 0;
    let villager = random(30) == 0;
    if !player && !villager {
        return;
    }
    let best = es
        .entities_matching(
            world,
            v.position.map(|x| x - 48.),
            v.position.map(|x| x + 48.),
            e.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            if !target_valid(world, e, id, linked) {
                return None;
            }
            es.with_entity(world, id, |other| {
                let priority = match other.registry_id() {
                    "minecraft:player" if player => 0,
                    "minecraft:villager" | "minecraft:wandering_trader" if villager => 1,
                    _ => return None,
                };
                let d = distance(v.position, other.view()?.position);
                (d <= 48.).then_some((id, priority, d))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
    if let Some((id, _, _)) = best {
        ai.set_target(world, e, Some(id));
    }
}
fn body_tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(g), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require_goal_control(),
        e.view(),
    ) else {
        return;
    };
    let mut s = State::load(e);
    if e.age() == Some(1) {
        g.add(e, native_goal_kind::SWIM, 0, 1., "");
        g.add(e, native_goal_kind::REVENGE, 0, 1., "");
    }
    if alive(e)
        && partner(world, e, &s, HEAD).is_none()
        && let Some(own) = m.uuid(e)
        && let Some(id) = m.spawn(world, HEAD, neck(v.position))
        && let Some(uuid) = es
            .with_entity(world, id, |head| {
                let hs = State {
                    partner: Some(own),
                    ..State::default()
                };
                hs.save(head);
                m.set_no_gravity(head, true);
                m.uuid(head)
            })
            .flatten()
    {
        s.partner = Some(uuid);
    }
    e.change(&abi::EntityChange {
        mask: abi::SET_BODY_YAW | abi::SET_HEAD_YAW,
        body_yaw: v.yaw,
        head_yaw: v.yaw + (v.head_yaw - v.yaw).clamp(-70., 70.),
        ..Default::default()
    });
    s.save(e);
}
fn head_tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Ok(g), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob_ai::require_goal_control(),
        e.view(),
    ) else {
        return;
    };
    let mut s = State::load(e);
    m.set_no_gravity(e, true);
    if let Ok(loot) = mobs::require_loot() {
        loot.suppress(e);
    }
    if e.age() == Some(1) {
        g.add(e, native_goal_kind::REVENGE, 1, 1., "");
        g.add(e, native_goal_kind::LOOK_AROUND, 8, 1., "");
        g.add(
            e,
            native_goal_kind::LOOK_AT_ENTITY,
            9,
            6.,
            "minecraft:player",
        );
    }
    let linked = partner(world, e, &s, KIND);
    choose_target(world, e, linked);
    if let Some(id) = linked {
        es.with_entity(world, id, |body| {
            if !alive(body) {
                ai.set_target(world, e, None);
                s.stop();
                return;
            }
            if let Some(t) = ai
                .target(e)
                .filter(|&t| target_valid(world, body, t, Some(e.id())))
            {
                ai.set_target(world, body, Some(t));
            } else if let Some(t) = ai
                .target(body)
                .filter(|&t| target_valid(world, e, t, Some(id)))
            {
                ai.set_target(world, e, Some(t));
            }
            if !s.extended
                && let Some(b) = body.view()
            {
                let at = neck(b.position);
                let motion = if distance(v.position, at) < 1. {
                    e.set_position(at);
                    [0.; 3]
                } else {
                    toward(
                        v.position,
                        at,
                        if ai.target(e).is_some() { 0.3 } else { 0.15 },
                    )
                };
                e.change(&abi::EntityChange {
                    mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW,
                    motion,
                    yaw: b.yaw,
                    body_yaw: b.yaw,
                    ..Default::default()
                });
            }
        });
    } else if orphan_expired(e.age()) {
        e.discard();
        return;
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            e,
            if s.extended { "extended" } else { "" },
            if s.angry { "angry" } else { "" },
        );
    }
    // Ambient audio is suppressed while the head is attacking.
    if !s.extended && !s.angry && random(1000) == 0 {
        sound(world, v.position, "alexsmobs:murmur_idle", 1.);
    }
    s.save(e);
}
pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    if mobs::require().is_ok_and(|m| m.kind(e) == Some(HEAD)) {
        head_tick(world, e);
    } else {
        body_tick(world, e);
    }
}
fn pos(v: [f64; 3]) -> Pos {
    Pos {
        x: v[0].floor() as i32,
        y: v[1].floor() as i32,
        z: v[2].floor() as i32,
    }
}
fn wet(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn land(world: World<'_>, p: Pos, range: i32, leaving: bool) -> Option<[f64; 3]> {
    let offset = |r: i32| random((2 * r + 1) as u64) as i32 - r;
    (0..if leaving { 80 } else { 10 }).find_map(|_| {
        let q = Pos {
            x: p.x + offset(range),
            y: p.y + offset(7),
            z: p.z + offset(range),
        };
        if world.block_solid(q) != Some(false)
            || world.block_solid(Pos { y: q.y + 1, ..q }) != Some(false)
            || !world.face_sturdy(Pos { y: q.y - 1, ..q }, 1)
            || wet(world, q)
        {
            return None;
        }
        if leaving
            && (-2..=2).any(|x| {
                (-2..=2).any(|z| {
                    (-1..=0).any(|y| {
                        wet(
                            world,
                            Pos {
                                x: q.x + x,
                                y: q.y + y,
                                z: q.z + z,
                            },
                        )
                    })
                })
            })
        {
            return None;
        }
        Some([f64::from(q.x) + 0.5, f64::from(q.y), f64::from(q.z) + 0.5])
    })
}
fn attack_goal(phase: u32, world: World<'_>, e: Entity<'_>, s: &mut State) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), e.view()) else {
        return false;
    };
    let body = partner(world, e, s, KIND);
    let target = ai.target(e).filter(|&id| target_valid(world, e, id, body));
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => return target.is_some(),
        goal_phase::START => {
            s.begin(v.position);
            sound(world, v.position, "alexsmobs:murmur_neck", 3.);
        }
        goal_phase::STOP => {
            s.stop();
            ai.stop(e);
        }
        goal_phase::TICK => {
            if let Some(id) = target {
                let target_pos = es
                    .with_entity(world, id, |t| {
                        let p = t.view()?.position;
                        let mut eye = p;
                        eye[1] += t.eye_height().unwrap_or(1.);
                        Some((p, eye))
                    })
                    .flatten();
                if let Some((p, eye)) = target_pos {
                    let body_distance = body
                        .and_then(|b| {
                            es.with_entity(world, b, |body| {
                                let d = distance(body.view()?.position, p);
                                if d > 16. && s.time > 30 {
                                    ai.set_target(world, body, Some(id));
                                    ai.walk_to(body, p, 1.35);
                                }
                                Some(d)
                            })
                            .flatten()
                        })
                        .unwrap_or(0.);
                    let was_extended = s.extended;
                    if s.step(body_distance) {
                        sound(world, v.position, "alexsmobs:murmur_anger", 1.5);
                        if let Ok(fx) = effects::require() {
                            fx.emit_game_event(
                                world,
                                "minecraft:entity_roar",
                                v.position,
                                Some(e.id()),
                            );
                        }
                    }
                    if s.extended {
                        if !was_extended {
                            sound(world, v.position, "alexsmobs:murmur_neck", 3.);
                        }
                        let (at, speed) = if s.time > 30 {
                            (eye, 1.3)
                        } else {
                            (circle(s.emerge, eye[1], s.time), 0.7)
                        };
                        let delta = toward(v.position, at, speed * 0.05);
                        // shortcut: the SDK lacks the Java flying navigator/no-physics toggle;
                        // accelerate directly and retain native collision.
                        let motion = std::array::from_fn(|i| v.motion[i] + delta[i]);
                        e.change(&abi::EntityChange {
                            mask: abi::SET_MOTION,
                            motion,
                            ..Default::default()
                        });
                        if distance(v.position, eye) < 1.5
                            && mob_ai::require_goal_control().is_ok_and(|g| {
                                g.target_predicates(e, id) & native_target_predicate::LINE_OF_SIGHT
                                    != 0
                            })
                        {
                            sound(world, v.position, "alexsmobs:murmur_attack", 1.);
                            s.cooldown = 5 + random(15) as u8;
                            ai.attack(world, e, id, 5.);
                        }
                    }
                    ai.look_at(e, eye);
                    s.advance();
                }
            }
        }
        _ => {}
    }
    false
}
pub fn owns(key: u64) -> bool {
    matches!(key, LEAVE | WANDER | ATTACK)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, e: Entity<'_>) -> bool {
    let mut s = State::load(e);
    if key == ATTACK {
        let result = attack_goal(phase, world, e, &mut s);
        s.save(e);
        return result;
    }
    let (Ok(ai), Some(v)) = (mob_ai::require(), e.view()) else {
        return false;
    };
    let slot = usize::from(key == WANDER);
    let result = match phase {
        goal_phase::CAN_START => {
            let leaving = key == LEAVE;
            if (leaving
                && wet(world, pos(v.position))
                && (ai.target(e).is_some() || random(30) == 0))
                || (!leaving && random(55) == 0)
            {
                s.destinations[slot] = land(
                    world,
                    pos(v.position),
                    if leaving { 23 } else { 14 },
                    leaving,
                );
                s.destinations[slot].is_some()
            } else {
                false
            }
        }
        goal_phase::CONTINUE => s.destinations[slot]
            .is_some_and(|at| ai.navigating(e) && (key != LEAVE || !wet(world, pos(at)))),
        goal_phase::START | goal_phase::TICK => {
            if let Some(at) = s.destinations[slot] {
                ai.walk_to(e, at, 1.);
            }
            false
        }
        goal_phase::STOP => {
            s.destinations[slot] = None;
            ai.stop(e);
            false
        }
        _ => false,
    };
    s.save(e);
    result
}
fn spawn_site(y: i32, max_y: i32, ignore_height: bool, sky: bool, dark: bool) -> bool {
    !sky && dark && (y <= max_y || ignore_height)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    let ignore = tags::require().is_ok_and(|t| {
        t.contains(
            "worldgen/biome",
            "alexsmobs:spawns_murmurs_ignore_height",
            check.biome,
        )
    });
    spawn_site(
        p.y,
        super::config::murmur_spawn_height(),
        ignore || check.biome == "minecraft:cherry_grove",
        world.can_see_sky(p),
        world.monster_spawn_dark(p) == Some(true),
    ) && world.face_sturdy(Pos { y: p.y - 1, ..p }, 1)
}
pub fn hurt(world: World<'_>, e: Entity<'_>, damage: &str, amount: f32) -> bool {
    if matches!(damage, "minecraft:in_wall" | "minecraft:fall") {
        return false;
    }
    let s = State::load(e);
    let Some(id) = partner(world, e, &s, KIND) else {
        return true;
    };
    let Ok(es) = entities::require() else {
        return true;
    };
    let source = mob_ai::require().ok().and_then(|a| a.damage_source());
    !es.with_entity(world, id, |body| {
        if let Some((causing, direct)) = source {
            if causing >= 0
                && direct >= 0
                && let Ok(m) = mobs::require()
                && let Some(result) = es
                    .with_entity(world, causing, |c| {
                        es.with_entity(world, direct, |d| {
                            m.hurt_from(body, d, c, damage, amount * 0.5)
                        })
                    })
                    .flatten()
                    .flatten()
            {
                return result;
            }
            if causing >= 0 {
                return body.hurt_by(causing, damage, amount * 0.5).unwrap_or(false);
            }
        }
        body.hurt(damage, amount * 0.5)
    })
    .unwrap_or(false)
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(e, "alexsmobs:entities/murmur");
    }
}
fn head_death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(e);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    for ext in [
        WorldExtension::Surface,
        WorldExtension::MonsterSpawnDark,
        WorldExtension::FaceSturdy,
        WorldExtension::BlockSolid,
        WorldExtension::FluidId,
    ] {
        content::require()?.require_extension(ext)?;
    }
    let es = entities::require()?;
    for ext in [
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::Damage,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::MobGeometry,
    ] {
        es.require_extension(ext)?;
    }
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mobs::require_loot()?.require_select_default()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_target_veto()?;
    moddedmc_api::equipment::require()?.require_living_armor()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    tags::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mob_ai::require_target_veto()
        .map_err(missing)?
        .register(reg, item_target_veto)?;
    let m = mobs::require().map_err(missing)?;
    let ai = mob_ai::require().map_err(missing)?;
    let es = entities::require().map_err(missing)?;
    let fx = effects::require().map_err(missing)?;
    let lifecycle = mobs::require_lifecycle().map_err(missing)?;
    for (kind, geometry, resistance) in [
        // shortcut: host geometry rejects eyes above the hitbox (Java uses 1.2 * height).
        (KIND, [0.7, 1.45, 1.45], 0.3_f32 as f64),
        (HEAD, [0.55, 0.55, 0.55 * 0.35], 0.),
    ] {
        m.add_mob(
            reg,
            &Mob {
                id: kind,
                carrier: "minecraft:husk",
                attributes: &[
                    ("minecraft:max_health", 30.),
                    ("minecraft:follow_range", 48.),
                    ("minecraft:attack_damage", 3.),
                    ("minecraft:movement_speed", 0.2_f32 as f64),
                    ("minecraft:knockback_resistance", resistance),
                ],
            },
        )?;
        es.mob_geometry(reg, kind, geometry, false, "")?;
        ai.replace_goals(reg, kind)?;
        lifecycle.configure(reg, kind, 0, Some(super::pack5::lifecycle_tick), None)?;
    }
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 5,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    for (kind, key, priority, controls) in [
        (KIND, LEAVE, 1, goal_control::MOVE | goal_control::LOOK),
        (KIND, WANDER, 2, goal_control::MOVE),
        (HEAD, ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key,
                priority,
                controls,
            },
        )?;
    }
    ai.on_hurt(reg, HEAD, super::hurt_veto)?;
    m.on_death(reg, KIND, death)?;
    m.on_death(reg, HEAD, head_death)?;
    fx.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:murmur_hurt",
        "alexsmobs:murmur_hurt",
        "",
    )?;
    fx.mob_sounds(reg, HEAD, "", "", "", "")?;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:leather_chestplate".into()),
        ),
        ("components".into(), kimono_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: KIMONO,
            display_name: "Unsettling Kimono",
            carrier: "minecraft:leather_chestplate",
            model: "minecraft:item/leather_chestplate",
        },
        &defaults,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orphaned_head_grace_period_uses_entity_age() {
        assert!(!orphan_expired(Some(0)));
        assert!(!orphan_expired(Some(20)));
        assert!(orphan_expired(Some(21)));
        assert!(orphan_expired(Some(200)));
        assert!(!orphan_expired(None));
    }
    #[test]
    fn kimono_adds_two_blocks_of_both_reach_attributes_when_worn() {
        use fastnbt::Value;
        let Value::Compound(c) = kimono_components() else {
            panic!("components")
        };
        assert_eq!(c["minecraft:max_damage"], Value::Int(128));
        let Value::Compound(repair) = &c["minecraft:repairable"] else {
            panic!("repair")
        };
        assert_eq!(repair["items"], Value::String("#minecraft:wool".into()));
        let Value::List(attributes) = &c["minecraft:attribute_modifiers"] else {
            panic!("attributes")
        };
        assert_eq!(attributes.len(), 3);
        for (attribute, (name, amount)) in attributes.iter().zip([
            ("minecraft:armor", 3.),
            ("minecraft:block_interaction_range", 2.),
            ("minecraft:entity_interaction_range", 2.),
        ]) {
            let Value::Compound(attribute) = attribute else {
                panic!("attribute")
            };
            assert_eq!(attribute["type"], Value::String(name.into()));
            assert_eq!(attribute["amount"], Value::Double(amount));
            assert_eq!(attribute["operation"], Value::String("add_value".into()));
            assert_eq!(attribute["slot"], Value::String("chest".into()));
        }
    }
    #[test]
    fn underground_height_and_cherry_exception() {
        assert!(spawn_site(-30, -30, false, false, true));
        assert!(!spawn_site(-29, -30, false, false, true));
        assert!(spawn_site(80, -30, true, false, true));
        assert!(!spawn_site(-60, -30, true, true, true));
        assert!(!spawn_site(-60, -30, true, false, false));
    }
    #[test]
    fn head_circles_then_attacks_retracts_and_reemerges() {
        let mut s = State::default();
        s.begin([0.; 3]);
        for _ in 0..=30 {
            assert!(!s.step(16.));
            s.advance();
        }
        assert!(s.step(16.));
        assert!(s.angry);
        assert!(!s.step(16.));
        s.cooldown = 5;
        for _ in 0..5 {
            assert!(!s.step(16.));
            assert!(!s.extended);
            s.advance();
        }
        assert!(s.step(16.));
        assert!(!s.step(65.));
        assert!(!s.extended);
        s.stop();
        assert!(!s.angry);
    }
    #[test]
    fn neck_and_circle_geometry() {
        assert!((neck([0.; 3])[1] - 1.6).abs() < 1e-6);
        let a = circle([0.; 3], 1., 3);
        assert!((a[0] + 2.5).abs() < 1e-6);
        assert!((a[1] - 2.).abs() < 1e-6);
        assert!(a[2].abs() < 1e-6);
        assert_eq!(toward([0.; 3], [0.; 3], 0.3), [0.; 3]);
    }
}
