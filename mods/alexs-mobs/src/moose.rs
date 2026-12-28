//! Moose from Alex's Mobs 1.22.9 (EntityMoose and MooseAIJostle).
use super::{pack2_items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:moose";
pub const TARGET: u64 = 640204;
pub const MELEE: u64 = 640205;
pub const JOSTLE: u64 = 640206;
pub const TEMPT: u64 = 0x4d4f_4f01;
const FOOD: &str = "alexsmobs:moose_breedables";
const DAY: u32 = 24000;
// DefaultBiomes.java:259-277. Modern snowy tags and explicit stock equivalents.
const BIOMES: &str = "#minecraft:is_overworld&#forge:is_snowy&#forge:is_wasteland|#minecraft:is_overworld&#forge:is_snowy&#minecraft:is_taiga|minecraft:snowy_plains|minecraft:ice_spikes|minecraft:snowy_taiga|biomesoplenty:snowy_coniferous_forest|biomesoplenty:snowy_fir_clearing|minecraft:snowy_maple_woods|terralith:alpine_grove|terralith:snowy_badlands|terralith:snowy_maple_forest|terralith:snowy_shield|terralith:wintry_forest|terralith:wintry_lowlands|terralith:gravel_desert|terralith:skylands_winter|biomesoplenty:snowblossom_grove";
type Identity = (i32, [u8; 16]);

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct State {
    antlered: bool,
    antler_ticks: u32,
    cooldown: u32,
    snowy: bool,
    permanent_snow: bool,
    snow_ticks: u32,
    attack_frame: u8,
    grass_frame: u8,
    last_hit: Option<i32>,
    target: Option<Identity>,
    partner: Option<Identity>,
    jostle_ticks: u32,
    direction: bool,
    tempt_cooldown: u8,
}
impl Default for State {
    fn default() -> Self {
        Self {
            antlered: true,
            antler_ticks: 0,
            cooldown: 0,
            snowy: false,
            permanent_snow: false,
            snow_ticks: 0,
            attack_frame: 0,
            grass_frame: 0,
            last_hit: None,
            target: None,
            partner: None,
            jostle_ticks: 0,
            direction: false,
            tempt_cooldown: 0,
        }
    }
}
impl State {
    fn stop_temptation(&mut self) {
        self.tempt_cooldown = 100;
    }
    fn advance_temptation(&mut self) {
        self.tempt_cooldown = self.tempt_cooldown.saturating_sub(1);
    }
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| Self {
                antler_ticks: antler_delay(true, random(3) as u32),
                cooldown: 100 + random(40) as u32,
                ..Default::default()
            })
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        crate::save_mob_state(mob, self)
    }
    // EntityMoose.java:206-218. Returns true only when the antler is shed.
    fn advance_antlers(&mut self, roll: u32) -> bool {
        self.antler_ticks = self.antler_ticks.saturating_sub(1);
        if self.antler_ticks != 0 {
            return false;
        }
        self.antlered = !self.antlered;
        self.antler_ticks = antler_delay(self.antlered, roll);
        !self.antlered
    }
    // MooseAIJostle.java:28-45,140-142: the initiator and active pair
    // do not need to be animation-free.
    fn jostle_ready(&self) -> bool {
        self.antlered && self.cooldown == 0
    }
    // EntityMoose.java:413-415: only a newly selected partner must
    // have no animation or existing partner.
    fn available_jostle_partner(&self) -> bool {
        self.jostle_ready()
            && self.attack_frame == 0
            && self.grass_frame == 0
            && self.partner.is_none()
    }
}
fn antler_delay(antlered: bool, roll: u32) -> u32 {
    (if antlered { 7 } else { 2 } + roll) * DAY
}
fn position(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn block(world: World<'_>, p: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[p], &mut state) {
        return None;
    }
    content::require().ok()?.describe_state(state[0])
}
fn floor_allowed(id: &str, light: u8) -> bool {
    matches!(id, "minecraft:grass_block" | "minecraft:snow")
        || (id == "minecraft:snow_block" && light > 8)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // EntityMoose.java:83-94: brightness applies only to snow blocks.
    block(
        world,
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
    )
    .is_some_and(|s| {
        floor_allowed(
            s.split('[').next().unwrap_or(&s),
            world.raw_brightness(check.position, 0).unwrap_or(0),
        )
    })
}
fn baby(mob: Entity<'_>) -> bool {
    mobs::require()
        .ok()
        .and_then(|m| m.age(mob))
        .is_some_and(|a| a < 0)
}
fn identity(mob: Entity<'_>) -> Option<Identity> {
    Some((mob.id(), mobs::require().ok()?.uuid(mob)?))
}
fn predator(e: Entity<'_>) -> bool {
    mobs::require().is_ok_and(|m| {
        matches!(
            super::mob_type::logical_kind(m, e),
            "minecraft:wolf" | super::pack6a::ORCA
        )
    })
}
fn attack_damage(base: f32, antlered: bool, predator: bool) -> f32 {
    if predator {
        2.
    } else if antlered {
        base
    } else {
        3.
    }
}
pub fn hurt(world: World<'_>, mob: Entity<'_>, amount: f32) -> bool {
    // EntityMoose.java:255-264: wolf and orca damage is amplified before mitigation.
    if let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require())
        && let Some((id, _)) = ai.damage_source()
        && es.with_entity(world, id, predator).unwrap_or(false)
    {
        mob.set_incoming_damage((amount + 1.) * 3.);
    }
    true
}
fn valid_target(mob: Entity<'_>, e: Entity<'_>) -> bool {
    e.id() != mob.id()
        && e.flags() & entities::ENTITY_ALIVE != 0
        && !mobs::require().is_ok_and(|m| m.allied(mob, e) || matches!(m.game_mode(e), Some(1 | 3)))
        && mob_ai::require_goal_control().is_ok_and(|g| {
            g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
        })
}
fn select_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        if let Some(attacker) = es
            .with_entity(world, id, |e| {
                valid_target(mob, e).then(|| identity(e)).flatten()
            })
            .flatten()
        {
            // AnimalAIHurtByTargetNotBaby.java:17-29.
            if baby(mob) {
                for other in es.entities_matching(
                    world,
                    [
                        v.position[0] - 32.,
                        v.position[1] - 10.,
                        v.position[2] - 32.,
                    ],
                    [
                        v.position[0] + 32.,
                        v.position[1] + 10.,
                        v.position[2] + 32.,
                    ],
                    mob.id(),
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                ) {
                    es.with_entity(world, other, |e| {
                        if m.kind(e) == Some(KIND) && !baby(e) && ai.target(e).is_none() {
                            let mut other = State::load(e);
                            other.target = Some(attacker);
                            if other.save(e) {
                                ai.set_target(world, e, Some(id));
                            }
                        }
                    });
                }
            } else {
                s.target = Some(attacker);
            }
        }
    }
    if baby(mob)
        || s.target.is_some_and(|(id, uuid)| {
            !es.with_entity(world, id, |e| {
                identity(e) == Some((id, uuid))
                    && valid_target(mob, e)
                    && e.view()
                        .is_some_and(|t| pack2_items::distance(v.position, t.position) <= 32.)
            })
            .unwrap_or(false)
        })
    {
        s.target = None;
    }
    ai.set_target(world, mob, s.target.map(|(id, _)| id));
}
fn push(e: Entity<'_>, from: [f64; 3], strength: f64, vertical: f64) {
    let Some(v) = e.view() else {
        return;
    };
    let dx = v.position[0] - from[0];
    let dz = v.position[2] - from[2];
    let d = dx.hypot(dz);
    if d > 0. {
        e.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                v.motion[0] / 2. + dx / d * strength,
                vertical,
                v.motion[2] / 2. + dz / d * strength,
            ],
            ..Default::default()
        });
    }
}
// MooseAIJostle computes the horizontal squared-sum in float precision.
#[derive(Debug, PartialEq)]
enum JostleMotion {
    Approach,
    BackOff,
    Strafe(f32),
}

fn jostle_motion(dx: f64, dz: f64, direction: bool) -> Option<JostleMotion> {
    let dx = dx as f32;
    let dz = dz as f32;
    let distance = f64::from(dx * dx + dz * dz).sqrt();
    if distance.is_nan() {
        return None;
    }
    Some(if distance < 4.0 {
        JostleMotion::BackOff
    } else if distance > 4.5 {
        JostleMotion::Approach
    } else {
        JostleMotion::Strafe(if direction { -0.2 } else { 0.2 })
    })
}

fn eligible(mob: Entity<'_>, s: &State) -> bool {
    !baby(mob)
        && s.jostle_ready()
        && mob.flags() & entities::ENTITY_ALIVE != 0
        && mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none())
}
fn find_partner(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    if !eligible(mob, s) {
        return false;
    }
    let (Ok(es), Ok(m), Some(v), Some(me)) = (
        entities::require(),
        mobs::require(),
        mob.view(),
        identity(mob),
    ) else {
        return false;
    };
    if let Some((id, uuid)) = s.partner {
        if es
            .with_entity(world, id, |e| {
                let other = State::load(e);
                identity(e) == Some((id, uuid)) && eligible(e, &other) && other.partner == Some(me)
            })
            .unwrap_or(false)
        {
            return true;
        }
        s.partner = None;
    }
    if random(30) != 0 {
        return false;
    }
    let mut nearest = 16.;
    for id in es.entities_matching(
        world,
        v.position.map(|p| p - 16.),
        v.position.map(|p| p + 16.),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        if let Some(Some((d, partner))) = es.with_entity(world, id, |e| {
            if m.kind(e) != Some(KIND) {
                return None;
            }
            let other = State::load(e);
            if !eligible(e, &other) || !other.available_jostle_partner() {
                return None;
            }
            Some((
                pack2_items::distance(v.position, e.view()?.position),
                identity(e)?,
            ))
        }) && d <= nearest
        {
            nearest = d;
            s.partner = Some(partner);
        }
    }
    let Some((id, _)) = s.partner else {
        return false;
    };
    s.direction = random(2) == 0;
    es.with_entity(world, id, |e| {
        let mut other = State::load(e);
        other.partner = Some(me);
        other.direction = s.direction;
        other.save(e)
    })
    .unwrap_or(false)
}
fn end_jostle(world: World<'_>, mob: Entity<'_>, s: &mut State, finished: bool) {
    if let (Some((id, uuid)), Ok(es)) = (s.partner, entities::require()) {
        es.with_entity(world, id, |e| {
            if identity(e) == Some((id, uuid)) {
                let mut other = State::load(e);
                if other.partner == identity(mob) {
                    other.partner = None;
                    other.jostle_ticks = 0;
                    if finished {
                        other.cooldown = 500 + random(2000) as u32;
                    }
                    other.save(e);
                }
            }
        });
    }
    s.partner = None;
    s.jostle_ticks = 0;
    if finished {
        s.cooldown = 500 + random(2000) as u32;
    }
}
pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | MELEE | JOSTLE | TEMPT)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let mut s = State::load(mob);
    if key == TARGET {
        if phase == goal_phase::TICK {
            select_target(world, mob, &mut s);
            s.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == JOSTLE {
            end_jostle(world, mob, &mut s, false);
            s.save(mob);
        }
        if key == TEMPT {
            s.stop_temptation();
            s.save(mob);
        }
        return false;
    }
    if key == TEMPT {
        if phase == goal_phase::CAN_START && s.tempt_cooldown > 0 {
            return false;
        }
        let Ok(m) = mobs::require() else {
            return false;
        };
        let Some((_, at)) = pack2_items::nearest(world, mob, 10., |e| {
            e.registry_id() == "minecraft:player"
                && e.flags() & entities::ENTITY_ALIVE != 0
                && m.game_mode(e) != Some(3)
                && [e.player_selected_slot(), Some(40)]
                    .into_iter()
                    .flatten()
                    .any(|slot| {
                        e.player_inventory_item(slot)
                            .is_some_and(|id| pack2_items::tagged(FOOD, &id))
                    })
        }) else {
            return false;
        };
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return true;
        }
        if phase == goal_phase::TICK {
            ai.look_at(mob, at);
            if pack2_items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, at, 1.1);
            }
        }
        return false;
    }
    if key == JOSTLE {
        if phase == goal_phase::CAN_START {
            let yes = find_partner(world, mob, &mut s);
            s.save(mob);
            return yes;
        }
        let Some((id, uuid)) = s.partner else {
            return false;
        };
        if !eligible(mob, &s) {
            return false;
        }
        let mut finished = false;
        let valid = es
            .with_entity(world, id, |e| {
                let mut other = State::load(e);
                if identity(e) != Some((id, uuid))
                    || !eligible(e, &other)
                    || other.partner != identity(mob)
                {
                    return false;
                }
                let Some(t) = e.view() else {
                    return false;
                };
                if phase == goal_phase::TICK {
                    ai.look_at(mob, t.position);
                    let dx = v.position[0] - t.position[0];
                    let dz = v.position[2] - t.position[2];
                    match jostle_motion(dx, dz, s.direction) {
                        Some(JostleMotion::Approach) => {
                            ai.walk_to(mob, t.position, 1.);
                        }
                        Some(JostleMotion::BackOff) => {
                            ai.stop(mob);
                            ai.strafe(mob, -0.5, 0.);
                        }
                        Some(JostleMotion::Strafe(side)) => {
                            ai.strafe(mob, 0., side);
                            if random(55) == 0 && v.on_ground {
                                push(mob, t.position, 0.2, 0.3);
                            }
                            if random(25) == 0
                                && v.on_ground
                                && let Ok(fx) = effects::require()
                            {
                                fx.play_sound(
                                    world,
                                    v.position,
                                    "alexsmobs:moose_jostle",
                                    0,
                                    1.,
                                    1.,
                                );
                            }
                            if s.jostle_ticks.is_multiple_of(60) || random(80) == 0 {
                                s.direction = !s.direction;
                                other.direction = s.direction;
                            }
                            s.jostle_ticks += 1;
                            other.jostle_ticks += 1;
                            other.save(e);
                            finished =
                                s.jostle_ticks > 1000 || (v.position[1] - t.position[1]).abs() > 2.;
                            if finished {
                                if v.on_ground {
                                    push(mob, t.position, 0.9, 0.3);
                                }
                                if t.on_ground {
                                    push(e, v.position, 0.9, 0.3);
                                }
                            }
                        }
                        None => {}
                    }
                }
                true
            })
            .unwrap_or(false);
        if finished {
            end_jostle(world, mob, &mut s, true);
        }
        s.save(mob);
        return valid && !finished;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    if baby(mob) {
        return false;
    }
    es.with_entity(world, id, |e| {
        if !valid_target(mob, e) {
            return false;
        }
        if phase == goal_phase::TICK
            && let Some(t) = e.view()
        {
            ai.look_at(mob, t.position);
            ai.walk_to(mob, t.position, 1.1);
            // Native MeleeAttackGoal's reach is approximated by the carrier distance.
            if s.attack_frame == 0
                && s.grass_frame == 0
                && pack2_items::distance(v.position, t.position) < 2.7
            {
                s.attack_frame = 1;
                s.save(mob);
            }
        }
        true
    })
    .unwrap_or(false)
}
// RenderMoose uses the same adult-antler predicate independently for the
// base and the optional snow layer. A calf never wears the antlered textures.
fn coat_keys(antlered: bool, snowy: bool, calf: bool) -> (&'static str, &'static str) {
    match (antlered && !calf, snowy) {
        (true, true) => ("antlered", "snowy_antlered"),
        (true, false) => ("antlered", ""),
        (false, true) => ("", "snowy"),
        (false, false) => ("", ""),
    }
}

fn publish_visual(world: World<'_>, mob: Entity<'_>, state: &State) {
    let (variant, overlay) = coat_keys(state.antlered, state.snowy, baby(mob));
    let pose = if state.attack_frame > 0 {
        "attack"
    } else if state.grass_frame > 0 {
        "eat_grass"
    } else {
        ""
    };
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, mob, pose, variant);
    }
    if let Ok(client) = moddedmc_api::client_presentation::require() {
        client.set_mob_overlay(world, mob, overlay);
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    mob.set_step_height(1.1);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 1, 1., ""),
            (native::FOLLOW_PARENT, 6, 1.1, ""),
            (native::LOOK_AT_ENTITY, 8, 15., "minecraft:player"),
            (native::LOOK_AROUND, 8, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    s.cooldown = s.cooldown.saturating_sub(1);
    s.advance_temptation();
    if s.advance_antlers(if s.antler_ticks <= 1 {
        random(3) as u32
    } else {
        0
    }) {
        let nbt = super::MobNbt::from([
            (
                "id".into(),
                fastnbt::Value::String("alexsmobs:moose_antler".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
        ]);
        if let (Ok(st), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&nbt)) {
            st.spawn(world, v.position, [0.; 3], &bytes);
        }
    }
    if let Some(id) = ai.target(mob) {
        if s.partner.is_some() {
            end_jostle(world, mob, &mut s, false);
        }
        if s.attack_frame == 8 {
            es.with_entity(world, id, |e| {
                if valid_target(mob, e) {
                    let base = mobs::require_lifecycle()
                        .ok()
                        .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
                        .unwrap_or(7.5) as f32;
                    let amount = attack_damage(base, s.antlered, predator(e));
                    // EntityMoose.java:223-232 passes target-minus-self into vanilla knockback,
                    // whose subtraction pulls the target toward the moose.
                    if let Some(t) = e.view() {
                        let resistance = e
                            .attribute_value("minecraft:knockback_resistance")
                            .unwrap_or(0.)
                            .clamp(0., 1.);
                        let dx = v.position[0] - t.position[0];
                        let dz = v.position[2] - t.position[2];
                        let d = dx.hypot(dz);
                        if d > 0. && resistance < 1. {
                            let strength = 1. - resistance;
                            e.change(&EntityChange {
                                mask: entities::SET_MOTION,
                                motion: [
                                    t.motion[0] / 2. + dx / d * strength,
                                    if t.on_ground {
                                        (t.motion[1] / 2. + strength).min(0.4)
                                    } else {
                                        t.motion[1]
                                    },
                                    t.motion[2] / 2. + dz / d * strength,
                                ],
                                ..Default::default()
                            });
                        }
                    }
                    e.hurt_by(mob.id(), "minecraft:mob_attack", amount);
                }
            });
        }
    } else if s.grass_frame == 0 && s.attack_frame == 0 && s.partner.is_none() && random(120) == 0 {
        let p = position(v.position);
        if block(world, Pos { y: p.y - 1, ..p })
            .is_some_and(|b| b.split('[').next() == Some("minecraft:grass_block"))
            && random(3) == 0
        {
            s.grass_frame = 1;
        }
    }
    if s.attack_frame > 0 {
        s.attack_frame = if s.attack_frame >= 15 {
            0
        } else {
            s.attack_frame + 1
        };
    }
    if s.grass_frame > 0 {
        s.grass_frame = if s.grass_frame >= 30 {
            0
        } else {
            s.grass_frame + 1
        };
    }
    s.snow_ticks = s.snow_ticks.saturating_sub(1);
    if s.snow_ticks == 0 || mob.age() == Some(1) {
        s.snow_ticks = 200 + random(400) as u32;
        if s.snowy {
            if !s.permanent_snow {
                s.snowy = false;
            } // Source's server-side condition is unconditional.
        } else {
            // EntityGrizzlyBear.isSnowingAt also checks the heightmap and
            // the biome's temperature at the animal's actual elevation.
            s.snowy = world.snowing_at(position(v.position)) == Some(true);
        }
    }
    s.save(mob);
    publish_visual(world, mob, &s);
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(raw)) =
        (click.mob, click.player, mobs::require(), click.stack.read())
    else {
        return UseResult::Pass;
    };
    let item = pack2_items::item(&raw).unwrap_or_default();
    let mut s = State::load(mob);
    let Some(v) = mob.view() else {
        return UseResult::Pass;
    };
    if pack2_items::tagged(FOOD, &item) {
        // EntityMoose.java:129-139: only eligible adults have a one-in-five feeding success.
        if m.age(mob) == Some(0) && m.is_in_love(mob) == Some(false) {
            if random(5) == 0 {
                return if m.feed_breeding(mob, player, &mut click.stack) {
                    UseResult::Success
                } else {
                    UseResult::Fail
                };
            }
            if let Ok(fx) = effects::require() {
                fx.particles(
                    click.world,
                    "minecraft:smoke",
                    v.position,
                    [0.85, 1.2, 0.85],
                    0.02,
                    7,
                );
            }
        }
        return UseResult::Fail;
    }
    let shovel = tags::require().is_ok_and(|t| t.contains("item", "minecraft:shovels", &item));
    let sound = if item == "minecraft:snow" && !s.snowy {
        s.snowy = true;
        s.permanent_snow = true;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        "minecraft:block.snow.place"
    } else if shovel && s.snowy {
        s.snowy = false;
        s.permanent_snow = false;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative
            && let Ok(st) = stacks::require()
            && let Some(worn) = st.damage(&raw, 1)
        {
            if worn.is_empty() {
                click.stack.shrink(1);
            } else {
                click.stack.write(&worn);
            }
        }
        "minecraft:block.snow.break"
    } else if item == "minecraft:bucket" || item == "minecraft:wheat" {
        return UseResult::Fail; // Suppress cow-specific interaction.
    } else {
        return UseResult::Pass;
    };
    publish_visual(click.world, mob, &s);
    if let Ok(fx) = effects::require() {
        fx.play_sound(click.world, v.position, sound, 0, 1., 1.);
        fx.emit_game_event(
            click.world,
            "minecraft:entity_interact",
            v.position,
            Some(mob.id()),
        );
    }
    UseResult::Success
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/moose");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_presentation()?;
    moddedmc_api::client_presentation::require()?;
    content::require()?.require_extension(content::WorldExtension::LocalSnow)?;
    entities::require()?.require_extension(entities::EntitiesExtension::IncomingDamage)?;
    entities::require()?.require_extension(entities::EntitiesExtension::PlayerInventory)?;
    mobs::require_loot()?.require_select_default()?;
    stacks::require()?.require_damage()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cow",
            attributes: &[
                ("minecraft:max_health", 55.),
                ("minecraft:attack_damage", 7.5),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:knockback_resistance", 0.5),
                ("minecraft:follow_range", 32.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.7, 2.4, 2.4 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 9,
            min_count: 3,
            max_count: 4,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (MELEE, 4, goal_control::MOVE | goal_control::LOOK),
        // TARGET would put this in the host's separate target selector.
        // Retaliation independently cancels jostling, as in EntityMoose.tick.
        (JOSTLE, 2, goal_control::MOVE | goal_control::LOOK),
        (TEMPT, 7, goal_control::MOVE | goal_control::LOOK),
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
    super::release_goals::register(reg, KIND)?;
    m.on_death(reg, KIND, death)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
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
        "alexsmobs:moose_idle",
        "alexsmobs:moose_hurt",
        "alexsmobs:moose_hurt",
        "minecraft:entity.cow.step",
    )
}

#[cfg(test)]
mod tests {
    use super::{JostleMotion::*, jostle_motion};

    #[test]
    fn snowy_antler_cycle_survives_save_and_keeps_calf_coat() {
        use super::{DAY, State, coat_keys};

        fn reload(state: &State) -> State {
            serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
        }

        for roll in 0..3 {
            let mut state = State {
                antler_ticks: 2,
                snowy: true,
                permanent_snow: true,
                ..State::default()
            };
            assert!(!state.advance_antlers(0));
            assert_eq!(state.antler_ticks, 1);
            let mut state = reload(&state);
            assert!(state.antlered);
            assert_eq!(state.antler_ticks, 1);
            assert!(state.snowy && state.permanent_snow);
            assert_eq!(coat_keys(state.antlered, state.snowy, true), ("", "snowy"));

            assert!(state.advance_antlers(roll));
            let mut state = reload(&state);
            assert!(!state.antlered);
            assert_eq!(state.antler_ticks, (2 + roll) * DAY);
            assert!(state.snowy && state.permanent_snow);
            assert_eq!(coat_keys(state.antlered, state.snowy, false), ("", "snowy"));
            assert!(!state.advance_antlers(0));
            assert_eq!(state.antler_ticks, (2 + roll) * DAY - 1);

            state.antler_ticks = 1;
            assert!(!state.advance_antlers(roll));
            let state = reload(&state);
            assert!(state.antlered);
            assert_eq!(state.antler_ticks, (7 + roll) * DAY);
            assert!(state.snowy && state.permanent_snow);
            assert_eq!(
                coat_keys(state.antlered, state.snowy, false),
                ("antlered", "snowy_antlered")
            );
            assert_eq!(coat_keys(state.antlered, state.snowy, true), ("", "snowy"));
        }
    }

    #[test]
    fn snowy_coat_is_an_overlay_and_calves_never_show_antlers() {
        use super::coat_keys;
        assert_eq!(coat_keys(true, true, false), ("antlered", "snowy_antlered"));
        assert_eq!(coat_keys(true, false, false), ("antlered", ""));
        for (antlered, calf) in [(false, false), (true, true), (false, true)] {
            assert_eq!(coat_keys(antlered, true, calf), ("", "snowy"));
            assert_eq!(coat_keys(antlered, false, calf), ("", ""));
        }
    }

    #[test]
    fn jostling_strafes_inclusively_at_both_spacing_limits() {
        assert_eq!(jostle_motion(0., 0., false), Some(BackOff));
        assert_eq!(jostle_motion(3.99, 0., true), Some(BackOff));
        assert_eq!(jostle_motion(4., 0., false), Some(Strafe(0.2)));
        assert_eq!(jostle_motion(4.5, 0., true), Some(Strafe(-0.2)));
        assert_eq!(jostle_motion(4.51, 0., false), Some(Approach));
    }
}

#[cfg(test)]
mod jostle_motion_tests {
    use super::{JostleMotion, jostle_motion};

    #[test]
    fn jostle_uses_source_float_boundaries_and_local_sides() {
        for (dx, dz, direction, expected) in [
            (0.0, 0.0, false, JostleMotion::BackOff),
            (-3.9, 0.0, true, JostleMotion::BackOff),
            (4.0, 0.0, false, JostleMotion::Strafe(0.2)),
            (0.0, -4.5, true, JostleMotion::Strafe(-0.2)),
            (4.0 - 1e-8, 0.0, true, JostleMotion::Strafe(-0.2)),
            (4.5 + 1e-8, 0.0, false, JostleMotion::Strafe(0.2)),
            (4.500_1, 0.0, false, JostleMotion::Approach),
            (3.0, 4.0, true, JostleMotion::Approach),
        ] {
            assert_eq!(jostle_motion(dx, dz, direction), Some(expected));
        }
        assert_eq!(jostle_motion(f64::NAN, 0.0, false), None);
    }
}
