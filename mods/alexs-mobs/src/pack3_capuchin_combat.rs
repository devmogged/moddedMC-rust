//! Capuchin scratch and saved tossed-item projectile combat.
use moddedmc_api::{
    Pos,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, goal_phase, native_target_predicate as predicate},
    mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

pub const MELEE: u64 = 3006;
pub const BALLOON: u64 = 3014;
const KIND: &str = "alexsmobs:capuchin_monkey";
const ATTACK: &str = "alexsmobs:capuchin_attack";
const DECISION: &str = "alexsmobs:capuchin_ranged";
const STRAFE: &str = "alexsmobs:capuchin_strafe";
const DART_TARGET: &str = "alexsmobs:capuchin_dart_target";
const DART_PENDING: &str = "alexsmobs:capuchin_dart_pending";
const DART_TAG: &str = "alexsmobs:monkey_target_with_dart";

fn balloon_kind(kind: &str, tagged: bool) -> bool {
    !kind.is_empty() && (tagged || kind.contains("balloom"))
}

pub(super) fn balloon_candidate(m: mobs::Mobs, entity: Entity<'_>) -> bool {
    let kind = m.kind(entity).unwrap_or_else(|| entity.registry_id());
    balloon_kind(
        kind,
        moddedmc_api::tags::require()
            .is_ok_and(|tags| tags.contains("entity_type", DART_TAG, kind)),
    )
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct DartTarget {
    uuid: [u8; 16],
    unseen: u8,
}

impl DartTarget {
    fn read(mob: Entity<'_>, key: &str) -> Option<Self> {
        serde_json::from_slice(&mob.opaque_data(key)?).ok()
    }

    fn save(self, mob: Entity<'_>, key: &str) -> bool {
        serde_json::to_vec(&self).is_ok_and(|bytes| mob.set_opaque_data(key, &bytes))
    }

    fn observe(&mut self, visible: bool) -> bool {
        self.unseen = if visible {
            0
        } else {
            self.unseen.saturating_add(1)
        };
        self.unseen <= 60
    }
}

fn living(entity: Entity<'_>) -> bool {
    entity
        .view()
        .is_some_and(|v| v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0)
}

fn visible_to(world: World<'_>, mob: Entity<'_>, enemy: Entity<'_>) -> bool {
    if living(enemy) {
        return mob_ai::require_goal_control().is_ok_and(|goals| {
            goals.target_predicates(mob, enemy.id()) & predicate::LINE_OF_SIGHT != 0
        });
    }
    let (Some(from), Some(to)) = (mob.view(), enemy.view()) else {
        return false;
    };
    let mut from = from.position;
    let mut to = to.position;
    from[1] += mob.eye_height().unwrap_or(0.6);
    to[1] += enemy.eye_height().unwrap_or(0.);
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}

pub(super) fn dart_target(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    if super::pack3_capuchin::has_dart(mob)
        && let (Ok(m), Ok(es), Some(state)) = (
            mobs::require(),
            entities::require(),
            DartTarget::read(mob, DART_TARGET),
        )
        && let Some(id) = m.by_uuid(world, &state.uuid)
        && es
            .with_entity(world, id, |e| e.flags() & entities::ENTITY_ALIVE != 0)
            .unwrap_or(false)
    {
        return Some(id);
    }
    mob_ai::require().ok()?.target(mob)
}

pub(super) fn balloon_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(es), Ok(ai), Some(view), Some(body)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
        mob.body(),
    ) else {
        return false;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(16.);
    let distance = |pos: [f64; 3]| -> f64 {
        view.position
            .into_iter()
            .zip(pos)
            .map(|(a, b)| (a - b).powi(2))
            .sum()
    };
    match phase {
        goal_phase::CAN_START => {
            if super::random(40) != 0 {
                return false;
            }
            let nearest = es
                .entities_matching(
                    world,
                    body.min.map(|v| v - range),
                    body.max.map(|v| v + range),
                    mob.id(),
                    0,
                )
                .into_iter()
                .filter_map(|id| {
                    es.with_entity(world, id, |e| {
                        if !balloon_candidate(m, e) {
                            return None;
                        }
                        Some((distance(e.view()?.position), m.uuid(e)?))
                    })
                    .flatten()
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            nearest.is_some_and(|(_, uuid)| DartTarget { uuid, unseen: 0 }.save(mob, DART_PENDING))
        }
        goal_phase::START => {
            if let Some(state) = DartTarget::read(mob, DART_PENDING)
                && let Some(id) = m.by_uuid(world, &state.uuid)
            {
                es.with_entity(world, id, |e| {
                    if living(e) {
                        ai.set_target(world, mob, Some(id));
                    }
                    state.save(mob, DART_TARGET);
                });
            }
            mob.set_opaque_data(DART_PENDING, &[]);
            false
        }
        goal_phase::CONTINUE => {
            let Some(mut state) = DartTarget::read(mob, DART_TARGET) else {
                return false;
            };
            let Some(id) = dart_target(world, mob).or_else(|| m.by_uuid(world, &state.uuid)) else {
                return false;
            };
            es.with_entity(world, id, |e| {
                if e.flags() & entities::ENTITY_ALIVE == 0
                    || m.allied(mob, e)
                    || matches!(m.game_mode(e), Some(1 | 3))
                    || e.view()
                        .is_none_or(|v| distance(v.position) > range * range)
                {
                    return false;
                }
                if !state.observe(visible_to(world, mob, e)) {
                    return false;
                }
                let Some(uuid) = m.uuid(e) else {
                    return false;
                };
                state.uuid = uuid;
                state.save(mob, DART_TARGET)
            })
            .unwrap_or(false)
        }
        goal_phase::STOP => {
            if let Some(state) = DartTarget::read(mob, DART_TARGET)
                && ai
                    .target(mob)
                    .is_some_and(|id| m.by_uuid(world, &state.uuid) == Some(id))
            {
                ai.set_target(world, mob, None);
            }
            mob.set_opaque_data(DART_TARGET, &[]);
            mob.set_opaque_data(DART_PENDING, &[]);
            false
        }
        _ => false,
    }
}

fn alexs_monster_class(kind: &str) -> bool {
    // The released Java entities extending Monster, not merely hostile animals.
    matches!(
        kind,
        "alexsmobs:bone_serpent"
            | "alexsmobs:centipede_head"
            | "alexsmobs:crimson_mosquito"
            | "alexsmobs:dropbear"
            | "alexsmobs:farseer"
            | "alexsmobs:guster"
            | "alexsmobs:mimicube"
            | "alexsmobs:murmur"
            | "alexsmobs:murmur_head"
            | "alexsmobs:rocky_roller"
            | "alexsmobs:skelewag"
            | "alexsmobs:skreecher"
            | "alexsmobs:soul_vulture"
            | "alexsmobs:straddler"
            | "alexsmobs:void_worm"
            | "alexsmobs:warped_mosco"
    )
}

fn monster_class(m: mobs::Mobs, enemy: Entity<'_>) -> bool {
    if let Some(kind) = m.kind(enemy).filter(|k| k.starts_with("alexsmobs:")) {
        return alexs_monster_class(kind);
    }
    mobs::require_lifecycle()
        .ok()
        .and_then(|lifecycle| lifecycle.monster_class(enemy))
        .unwrap_or(false)
}

fn next_ranged_decision(previous: bool, dart: bool, monster: bool) -> bool {
    dart || monster || !previous
}

fn ranged_decision(mob: Entity<'_>) -> bool {
    mob.opaque_data(DECISION).is_some_and(|bytes| bytes == [1])
}

pub(super) fn set_ranged_decision(mob: Entity<'_>, ranged: bool) {
    if ranged_decision(mob) != ranged {
        mob.set_opaque_data(DECISION, &[u8::from(ranged)]);
    }
}

pub(super) fn reset_transient(mob: Entity<'_>) {
    for key in [ATTACK, DECISION, STRAFE, DART_TARGET, DART_PENDING] {
        if mob.opaque_data(key).is_some_and(|bytes| !bytes.is_empty()) {
            mob.set_opaque_data(key, &[]);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Strafe {
    seen: i32,
    ticks: i32,
    clockwise: bool,
    backwards: bool,
}

impl Default for Strafe {
    fn default() -> Self {
        Self {
            seen: 0,
            ticks: -1,
            clockwise: false,
            backwards: false,
        }
    }
}

impl Strafe {
    fn advance(&mut self, distance: f64, max: f64, visible: bool) -> bool {
        if visible != (self.seen > 0) {
            self.seen = 0;
        }
        self.seen = if visible {
            self.seen.saturating_add(1)
        } else {
            self.seen.saturating_sub(1)
        };
        if distance <= max && self.seen >= 20 {
            self.ticks = self.ticks.saturating_add(1);
            true
        } else {
            self.ticks = -1;
            false
        }
    }
}

fn strafe_direction(backwards: bool, distance: f64, max: f64) -> bool {
    if distance > max * 0.75 {
        false
    } else if distance < max * 0.25 {
        true
    } else {
        backwards
    }
}

fn ranged_move(mob: Entity<'_>, position: [f64; 3], distance: f64, max: f64, visible: bool) {
    let Ok(ai) = mob_ai::require() else { return };
    let mut state: Strafe = mob
        .opaque_data(STRAFE)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if state.advance(distance, max, visible) {
        ai.stop(mob);
        if state.ticks >= 20 {
            state.clockwise ^= super::random(10) < 3;
            state.backwards ^= super::random(10) < 3;
            state.ticks = 0;
        }
        state.backwards = strafe_direction(state.backwards, distance, max);
        ai.strafe(
            mob,
            if state.backwards { -0.5 } else { 0.5 },
            if state.clockwise { 0.5 } else { -0.5 },
        );
    } else {
        ai.walk_to(mob, position, 1.);
    }
    if let Ok(data) = serde_json::to_vec(&state) {
        mob.set_opaque_data(STRAFE, &data);
    }
}

#[derive(Clone, Copy)]
struct Attack {
    start: i64,
    target: [u8; 16],
    ranged: bool,
    spent: bool,
}

impl Attack {
    fn load(mob: Entity<'_>) -> Option<Self> {
        let data = mob.opaque_data(ATTACK)?;
        let [0..=1, 0..=1, ..] = data.as_slice() else {
            return None;
        };
        if data.len() != 26 {
            return None;
        }
        Some(Self {
            ranged: data[0] != 0,
            spent: data[1] != 0,
            start: i64::from_le_bytes(data[2..10].try_into().ok()?),
            target: data[10..26].try_into().ok()?,
        })
    }
    fn save(self, mob: Entity<'_>) -> bool {
        let mut data = [0; 26];
        data[0] = self.ranged.into();
        data[1] = self.spent.into();
        data[2..10].copy_from_slice(&self.start.to_le_bytes());
        data[10..].copy_from_slice(&self.target);
        mob.set_opaque_data(ATTACK, &data)
    }
}

fn window(ranged: bool) -> (i64, i64) {
    if ranged { (5, 12) } else { (10, 20) }
}

fn ranged_stats(dart: bool) -> (f64, f32, f64) {
    if dart {
        (1.15, 8., 450.)
    } else {
        (0.75, 4., 225.)
    }
}

fn aim(mut delta: [f64; 3], speed: f64) -> Option<[f64; 3]> {
    delta[1] += delta[0].hypot(delta[2]) * 0.2;
    let len = delta.iter().map(|x| x * x).sum::<f64>().sqrt();
    (len.is_finite() && len > 0.).then(|| delta.map(|x| x * speed / len))
}

fn allowed(world: World<'_>, shooter: Entity<'_>, target: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return false;
    };
    if shooter.id() == target.id() || target.flags() & entities::ENTITY_ALIVE == 0 {
        return false;
    }
    if let Some(owner) = super::pack3::owner(shooter) {
        if mobs.uuid(target) == Some(owner)
            || mobs.pet_owner(target) == Some(owner)
            || super::pack3::owner(target) == Some(owner)
        {
            return false;
        }
        if mobs.by_uuid(world, &owner).is_some_and(|id| {
            entities
                .with_entity(world, id, |player| mobs.allied(player, target))
                .unwrap_or(false)
        }) {
            return false;
        }
    } else if mobs.kind(target) == Some(KIND) {
        return false;
    }
    !mobs.allied(shooter, target)
}

pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&Shot::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Shot {
    tossed_item_owner: Option<[u8; 16]>,
    velocity: [f64; 3],
    dart: bool,
    left_owner: bool,
}

fn unit() -> f64 {
    (super::random(1 << 24) as f64 + 1.) / ((1 << 24) as f64 + 1.)
}

fn spread(velocity: [f64; 3], speed: f64) -> [f64; 3] {
    velocity.map(|v| {
        let gaussian = (-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos();
        v + gaussian * f64::from(0.0075_f32) * 8. * speed
    })
}

fn fire(world: World<'_>, mob: Entity<'_>, target: i32, uuid: [u8; 16], dart: bool) {
    let (Ok(mobs), Ok(entities), Some(view)) = (mobs::require(), entities::require(), mob.view())
    else {
        return;
    };
    let Some(shooter_uuid) = mobs.uuid(mob) else {
        return;
    };
    let mut from = view.position;
    from[1] += mob.eye_height().unwrap_or(0.6) - 0.1;
    let Some(delta) = entities
        .with_entity(world, target, |enemy| {
            if mobs.uuid(enemy) != Some(uuid) || !allowed(world, mob, enemy) {
                return None;
            }
            let view2 = enemy.view()?;
            let mut d = std::array::from_fn(|i| view2.position[i] - view.position[i]);
            d[0] += view2.motion[0];
            d[2] += view2.motion[2];
            d[1] += enemy.eye_height()? - 1.1;
            Some(d)
        })
        .flatten()
    else {
        return;
    };
    let Some(velocity) = aim(delta, ranged_stats(dart).0) else {
        return;
    };
    let shot = Shot {
        tossed_item_owner: Some(shooter_uuid),
        velocity: spread(velocity, ranged_stats(dart).0),
        dart,
        left_owner: false,
    };
    if let Ok(data) = serde_json::to_vec(&shot) {
        super::gust::spawn_projectile(world, "alexsmobs:tossed_item", from, &data);
        if let Ok(fx) = effects::require() {
            fx.play_sound(
                world,
                view.position,
                "minecraft:entity.witch.throw",
                effects::SOUND_NEUTRAL,
                1.,
                0.8 + super::random(1000) as f32 * 0.0004,
            );
            fx.emit_game_event(
                world,
                "minecraft:projectile_shoot",
                view.position,
                Some(mob.id()),
            );
        }
    }
}

pub(super) fn dispense_dart(world: World<'_>, at: [f64; 3], velocity: [f64; 3]) -> bool {
    let shot = Shot {
        tossed_item_owner: None,
        velocity,
        dart: true,
        left_owner: true,
    };
    serde_json::to_vec(&shot)
        .is_ok_and(|data| super::gust::spawn_projectile(world, "alexsmobs:tossed_item", at, &data))
}

pub(super) fn flight_motion(motion: [f64; 3], wet: bool) -> [f64; 3] {
    let mut next = motion.map(|v| v * f64::from(if wet { 0.8_f32 } else { 0.99_f32 }));
    next[1] -= f64::from(0.03_f32);
    next
}

fn tick_shot(world: World<'_>, actor: Entity<'_>, shot: &mut Shot) -> bool {
    let (Ok(m), Ok(es), Some(view)) = (mobs::require(), entities::require(), actor.view()) else {
        return false;
    };
    let owner = shot
        .tossed_item_owner
        .and_then(|uuid| m.by_uuid(world, &uuid));
    let Some((target, block)) = super::hemolymph::impact_sized(
        world,
        actor,
        view.position,
        shot.velocity,
        &mut shot.left_owner,
        owner,
        0.5,
    ) else {
        return false;
    };
    if let (Some(id), Some(owner)) = (target, owner) {
        es.with_entity(world, owner, |shooter| {
            if m.kind(shooter) == Some(KIND) && m.uuid(shooter) == shot.tossed_item_owner {
                es.with_entity(world, id, |target| {
                    if allowed(world, shooter, target) {
                        m.hurt_from(
                            target,
                            actor,
                            shooter,
                            "minecraft:thrown",
                            ranged_stats(shot.dart).1,
                        );
                    }
                });
            }
        });
    }
    if block || (target.is_some() && !shot.dart) {
        if let Ok(fx) = effects::require() {
            fx.particles_with_options(
                world,
                "minecraft:item",
                view.position,
                [0.04; 3],
                0.,
                8,
                effects::ParticleOption::Item(if shot.dart {
                    "alexsmobs:ancient_dart"
                } else {
                    "minecraft:cobblestone"
                }),
                None,
            );
        }
        return false;
    }
    let [x, y, z] = view.position.map(|v| v.floor() as i32);
    let wet = world
        .fluid_id(Pos { x, y, z })
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"));
    actor.set_position(std::array::from_fn(|i| view.position[i] + shot.velocity[i]));
    shot.velocity = flight_motion(shot.velocity, wet);
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shot.velocity,
        ..Default::default()
    });
    true
}

pub(super) fn shot_event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Ok(mut shot) = serde_json::from_slice::<Shot>(data) else {
        return false;
    };
    if tick_shot(event.world, event.actor.entity, &mut shot) {
        if let Ok(data) = serde_json::to_vec(&shot) {
            event.actor.set_data(&data);
        }
    } else {
        event.actor.entity.discard();
    }
    false
}

pub fn pose(world: World<'_>, mob: Entity<'_>) -> &'static str {
    let Some(attack) = Attack::load(mob) else {
        return "";
    };
    let Some(now) = world.game_time() else {
        return "";
    };
    if (0..window(attack.ranged).1).contains(&now.saturating_sub(attack.start)) {
        if attack.ranged { "throw" } else { "scratch" }
    } else {
        ""
    }
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(mobs), Ok(entities), Ok(goals), Some(now), Some(view)) = (
        mob_ai::require(),
        mobs::require(),
        entities::require(),
        mob_ai::require_goal_control(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_opaque_data(ATTACK, &[]);
        mob.set_opaque_data(STRAFE, &[]);
        ai.stop(mob);
        return false;
    }
    if super::pack3_capuchin::sitting(mob) {
        return false;
    }
    let ranged = ranged_decision(mob);
    let Some(target) = (if ranged {
        dart_target(world, mob)
    } else {
        ai.target(mob)
    }) else {
        return false;
    };
    let Some((uuid, position, monster)) = entities
        .with_entity(world, target, |enemy| {
            if !allowed(world, mob, enemy) {
                return None;
            }
            Some((
                mobs.uuid(enemy)?,
                enemy.view()?.position,
                monster_class(mobs, enemy),
            ))
        })
        .flatten()
    else {
        return false;
    };
    if phase != goal_phase::TICK {
        return true;
    }
    let dart = super::pack3_capuchin::has_dart(mob);
    let mounted = mob.vehicle().is_some();
    // Java starts in melee even with a saved dart. A hit or owner riding
    // changes the decision; equipping a dart alone does not.
    let predicates = goals.target_predicates(mob, target);
    let visible = entities
        .with_entity(world, target, |enemy| visible_to(world, mob, enemy))
        .unwrap_or(false);
    let distance: f64 = view
        .position
        .into_iter()
        .zip(position)
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    if !mounted {
        ai.look_at(mob, position);
    }
    if let Some(mut attack) = Attack::load(mob).filter(|a| {
        a.target == uuid && (0..window(a.ranged).1).contains(&now.saturating_sub(a.start))
    }) {
        if !attack.spent && now.saturating_sub(attack.start) == window(attack.ranged).0 {
            attack.spent = true;
            if attack.save(mob) {
                if attack.ranged {
                    fire(world, mob, target, attack.target, dart);
                } else {
                    // EntityCapuchinMonkey.tick strikes its retained living target
                    // at frame ten without another range or sight check.
                    mob.change(&entities::EntityChange {
                        mask: entities::SET_MOTION,
                        motion: super::pack3::capuchin_lunge(view.motion, view.yaw),
                        ..Default::default()
                    });
                    let damage = mobs::require_lifecycle()
                        .ok()
                        .and_then(|lifecycle| {
                            lifecycle.attribute_base(mob, "minecraft:attack_damage")
                        })
                        .unwrap_or(2.) as f32;
                    entities.with_entity(world, target, |enemy| {
                        if mobs.uuid(enemy) != Some(uuid) || !allowed(world, mob, enemy) {
                            return;
                        }
                        if let Some(v) = enemy.view() {
                            enemy.change(&entities::EntityChange {
                                mask: entities::SET_MOTION,
                                motion: super::pack3::gorilla_knockback(
                                    v.motion,
                                    view.position,
                                    v.position,
                                    enemy
                                        .attribute_value("minecraft:knockback_resistance")
                                        .unwrap_or(0.),
                                    v.on_ground,
                                ),
                                ..Default::default()
                            });
                        }
                        mobs.hurt_from(enemy, mob, mob, "minecraft:mob_attack", damage);
                    });
                }
                set_ranged_decision(
                    mob,
                    next_ranged_decision(ranged_decision(mob), dart, monster),
                );
            }
        }
    } else if visible
        && (ranged
            || (!super::pack3_capuchin::head_tilt(world, mob)
                && predicates & predicate::IN_MELEE_RANGE != 0))
    {
        if ranged {
            super::pack3_capuchin::clear_tilt(mob);
        }
        Attack {
            start: now,
            target: uuid,
            ranged,
            spent: false,
        }
        .save(mob);
    }
    if !mounted {
        if ranged {
            ranged_move(mob, position, distance, ranged_stats(dart).2, visible);
        } else {
            if mob.opaque_data(STRAFE).is_some_and(|b| !b.is_empty()) {
                mob.set_opaque_data(STRAFE, &[]);
            }
            if predicates & predicate::IN_MELEE_RANGE != 0 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, position, 1.);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn balloon_selection_and_unseen_memory_match_source() {
        assert!(balloon_kind("example:balloom", false));
        assert!(balloon_kind("minecraft:end_crystal", true));
        assert!(!balloon_kind("example:balloon", false));
        assert!(!balloon_kind("", true));
        let mut target = DartTarget {
            uuid: [1; 16],
            unseen: 0,
        };
        for _ in 0..60 {
            assert!(target.observe(false));
        }
        assert!(!target.observe(false));
        assert!(target.observe(true));
        assert_eq!(target.unseen, 0);
    }
    #[test]
    fn monsters_and_darts_keep_the_ranged_decision() {
        assert!(next_ranged_decision(true, false, true));
        assert!(next_ranged_decision(true, true, false));
        assert!(!next_ranged_decision(true, false, false));
        assert!(next_ranged_decision(false, false, false));
        assert!(alexs_monster_class("alexsmobs:warped_mosco"));
        assert!(!alexs_monster_class("alexsmobs:enderiophage"));
    }
    #[test]
    fn strafing_uses_source_squared_distance_thresholds() {
        assert!(strafe_direction(false, 56., 225.));
        assert!(!strafe_direction(true, 169., 225.));
        assert!(strafe_direction(true, 100., 225.));
        assert!(!strafe_direction(false, 100., 225.));
    }
    #[test]
    fn strafe_clock_starts_at_zero_after_twenty_visible_ticks() {
        let mut state = Strafe::default();
        for _ in 0..19 {
            assert!(!state.advance(100., 225., true));
            assert_eq!(state.ticks, -1);
        }
        assert!(state.advance(100., 225., true));
        assert_eq!(state.ticks, 0);
        for frame in 1..=20 {
            assert!(state.advance(100., 225., true));
            assert_eq!(state.ticks, frame);
        }
        assert!(!state.advance(100., 225., false));
        assert_eq!((state.seen, state.ticks), (-1, -1));
        assert!(!state.advance(100., 225., true));
        assert_eq!(state.seen, 1);
        state.seen = 20;
        assert!(!state.advance(226., 225., true));
        assert_eq!(state.ticks, -1);
    }
    #[test]
    fn tossed_item_saves_dart_and_uses_water_drag() {
        let shot = Shot {
            tossed_item_owner: Some([4; 16]),
            velocity: flight_motion([1., 0., 0.], true),
            dart: true,
            left_owner: true,
        };
        let restored: Shot = serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
        assert_eq!(restored.tossed_item_owner, Some([4; 16]));
        let dispensed = Shot {
            tossed_item_owner: None,
            ..shot
        };
        let saved = serde_json::to_vec(&dispensed).unwrap();
        assert!(
            serde_json::from_slice::<Shot>(&saved)
                .unwrap()
                .tossed_item_owner
                .is_none()
        );
        assert!(restored.dart && restored.left_owner);
        assert!((restored.velocity[0] - 0.8).abs() < 1e-7);
        assert!((restored.velocity[1] + 0.03).abs() < 1e-7);
        assert!((flight_motion([1., 0., 0.], false)[0] - 0.99).abs() < 1e-7);
    }
    #[test]
    fn source_attack_frames_damage_and_launch_speed() {
        assert_eq!(window(true), (5, 12));
        assert_eq!(window(false), (10, 20));
        for (dart, speed, damage, range) in [(true, 1.15, 8., 450.), (false, 0.75, 4., 225.)] {
            assert_eq!(ranged_stats(dart), (speed, damage, range));
            let v = aim([10., 0., 0.], speed).unwrap();
            assert!((v[0].hypot(v[1]) - speed).abs() < 1e-9);
            assert!((v[1] / v[0] - 0.2).abs() < 1e-9);
        }
        assert!(aim([0.; 3], 1.).is_none());
    }
}
