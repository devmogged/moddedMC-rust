//! Magnetic Caves 2.0.2: the Magnetron forms from physical blocks, not Golem AI.

use std::collections::HashMap;

mod locomotion;
pub(crate) use locomotion::move_control;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_IS_PLAYER, ENTITY_LIVING, EntityChange, MobNavigator, SET_HEAD_YAW,
        SET_MOTION,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control},
    mobs, tags,
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "alexscaves:magnetron";
const SAVED: &str = "alexscaves:magnetron_form";
const WEAPONS: &str = "alexscaves:magnetron_weapons";
const MAGNETIC: &str = "alexscaves:ferromagnetic_blocks";
const EXEMPT: &str = "alexscaves:resists_magnetron_body_building";
const FORM_SOUND: &str = "alexscaves:magnetron_assemble";
const ATTACK_SOUND: &str = "alexscaves:magnetron_attack";
const PARTS: usize = 10;
const FORM_TIME: i64 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Material {
    Weapon,
    Magnetic,
    General,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Part {
    state: String,
    taken: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Formation {
    ready: i64,
    parts: Vec<Option<Part>>,
}

impl Formation {
    fn load(mob: Entity<'_>) -> Option<Self> {
        serde_json::from_slice(&mob.opaque_data(SAVED)?).ok()
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        serde_json::to_vec(self).is_ok_and(|data| mob.set_opaque_data(SAVED, &data))
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for ext in [
        WorldExtension::GameTime,
        WorldExtension::DescribeState,
        WorldExtension::Survival,
        WorldExtension::EntityBlockBreak,
        WorldExtension::CollisionShape,
        WorldExtension::DimensionMinimumY,
    ] {
        content.require_extension(ext)?;
    }
    let es = entities::require()?;
    es.require_opaque_data()?;
    es.require_extension(EntitiesExtension::Movement)?;
    es.require_extension(EntitiesExtension::Data)?;
    let ai = mob_ai::require()?;
    for ext in [
        MobAiExtension::Combat,
        MobAiExtension::NavigatorSelection,
        MobAiExtension::RuntimeNavigator,
        MobAiExtension::VanillaGoals,
    ] {
        ai.require_extension(ext)?;
    }
    mobs::require_behavior()?;
    mob_ai::require_steering()?;
    mob_ai::require_goals()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    mobs::require_lifecycle()?;
    let types = mobs::require()?;
    for ext in [
        mobs::MobsExtension::Taming,
        mobs::MobsExtension::CombatHistory,
        mobs::MobsExtension::DeathSource,
        mobs::MobsExtension::ProjectileImpactActions,
    ] {
        types.require_extension(ext)?;
    }
    types.require_extension(mobs::MobsExtension::NaturalSpawns)?;
    content.require_extension(WorldExtension::MonsterSpawnDark)?;
    mobs::require_health()?.require_attributes()?;
    tags::require()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let types = mobs::require().map_err(missing)?;
    // Older hosts can still load every other Cave mechanic. Never activate
    // paid formation on a host that could consume a limb but not return it.
    if types
        .require_extension(mobs::MobsExtension::FallingBlockPreflight)
        .is_err()
    {
        return Ok(());
    }
    let api = mob_ai::require().map_err(missing)?;
    api.replace_goals(reg, ID)?;
    api.configure_navigator(reg, ID, MobNavigator::Ground)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(reg, ID, crate::mob_catalog::move_control)?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<locomotion::Hover>(
            reg,
            &Goal {
                kind: ID,
                key: 0x6d61_676e_6574_686f,
                priority: 5,
                controls: 0,
            },
        )?;
    api.on_hurt(reg, ID, crate::mob_catalog::before_hurt)?;
    let goals = mob_ai::require_goals().map_err(missing)?;
    goals.add(reg, ID, 0, NativeGoal::Swim)?;
    goals.add(
        reg,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    goals.add(
        reg,
        ID,
        3,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    goals.add(reg, ID, 3, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(missing)?;
    timed.add_stroll(reg, ID, 2, 1., 45)?;
    timed.add_target(
        reg,
        ID,
        2,
        NearestTarget {
            target: "minecraft:player",
            check_interval: 10,
            check_visibility: true,
            check_can_navigate: false,
        },
    )?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Pursuit>(
            reg,
            &Goal {
                kind: ID,
                key: 0x7768_6565_6c73_6c6d,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    types.on_death(reg, ID, die)
}

/// 2.0.2 Magnetron: Monster.checkMonsterSpawnRules on ground. The biome's
/// named native cost owns density; tuning the weight cannot reproduce it.
pub(crate) fn register_natural(
    reg: &mut Registry<'_>,
    callback: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_spawn(
            reg,
            &mobs::Spawn {
                kind: ID,
                biomes: "alexscaves:magnetic_caves",
                category: mobs::SpawnCategory::Monster,
                weight: 80,
                min_count: 1,
                max_count: 1,
                location: mobs::SpawnLocation::OnGroundDefaultMob,
                carrier_rules: false,
            },
            callback,
        )
}

fn zig(n: i32) -> impl Iterator<Item = i32> {
    std::iter::once(0).chain((1..=n).flat_map(|v| [v, -v]))
}

fn positions(center: Pos) -> impl Iterator<Item = Pos> {
    // High to low, with the release's alternating-sign ring order.
    (-4..=3).rev().flat_map(move |dy| {
        (0..15).flat_map(move |r| {
            zig(r).flat_map(move |dx| {
                zig(r)
                    .filter(move |dz| dx.abs() == r || dz.abs() == r)
                    .map(move |dz| Pos {
                        x: center.x + dx,
                        y: center.y + dy,
                        z: center.z + dz,
                    })
            })
        })
    })
}

#[derive(Clone, Debug)]
struct Pickup {
    pos: Pos,
    state: u32,
    selector: String,
}

fn choose(
    center: Pos,
    mut inspect: impl FnMut(Pos) -> Option<(Material, u32, String)>,
    mut roll: impl FnMut() -> f32,
) -> Vec<Pickup> {
    let mut picked = Vec::<Pickup>::with_capacity(PARTS + 2);
    // The original helper returns after size > limit, not >=. A third weapon
    // can thus precede the otherwise magnetic body candidates.
    for (kind, limit, chance) in [
        (Material::Weapon, 2, 1.),
        (Material::Magnetic, PARTS - 2, 1.),
        (Material::General, 0, 0.3),
    ] {
        if kind == Material::General && picked.len() >= PARTS {
            break;
        }
        let allowance = if kind == Material::General {
            PARTS - picked.len()
        } else {
            limit
        };
        let before = picked.len();
        for pos in positions(center) {
            if picked.iter().any(|block| block.pos == pos) {
                continue;
            }
            let Some((material, state, selector)) = inspect(pos) else {
                continue;
            };
            // TAG_MAGNETIC also includes some weapons, but never choose a cell twice.
            let matches = match kind {
                Material::Weapon => material == Material::Weapon,
                Material::Magnetic => material != Material::General,
                Material::General => true,
            };
            if matches && roll() < chance {
                picked.push(Pickup {
                    pos,
                    state,
                    selector,
                });
                if picked.len() - before > allowance {
                    break;
                }
            }
        }
    }
    picked.truncate(PARTS);
    picked
}

fn classify(
    world: World<'_>,
    pos: Pos,
    state: u32,
    tags: tags::Tags,
) -> Option<(Material, String)> {
    let selector = crate::CONTENT.get()?.describe_state(state)?;
    let id = selector.split('[').next()?;
    if matches!(
        id,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) || tags.contains("block", EXEMPT, id)
        || world.destroy_speed(pos)? < 0.
    {
        return None;
    }
    let kind = if tags.contains("block", WEAPONS, id) {
        Material::Weapon
    } else if tags.contains("block", MAGNETIC, id) {
        Material::Magnetic
    } else {
        Material::General
    };
    Some((kind, selector))
}

fn form(world: World<'_>, mob: Entity<'_>) -> Option<Formation> {
    if let Some(current) = Formation::load(mob) {
        return Some(current);
    }
    let (Some(view), Some(now), Ok(tags), Ok(mobs), Ok(health)) = (
        mob.view(),
        world.game_time(),
        tags::require(),
        mobs::require(),
        mobs::require_health(),
    ) else {
        return None;
    };
    if mob.flags() & ENTITY_ALIVE == 0 || mobs::require_lifecycle().ok()?.no_ai(mob) == Some(true) {
        return None;
    }
    let mut known = HashMap::new();
    let cells = choose(
        Pos::from_coords(view.position),
        |pos| {
            let state = world.block_state(pos)?;
            let (kind, selector) = known
                .entry(state)
                .or_insert_with(|| classify(world, pos, state, tags))
                .as_ref()?;
            // Do not steal block entities (and everything a real player stored in them).
            // The final protected native transition rechecks the same state and world.
            if mobs.can_spawn_falling_block(world, state, Some(pos)) != Some(true) {
                return None;
            }
            Some((*kind, state, selector.clone()))
        },
        || mob.combat_random_float().unwrap_or(0.5),
    );
    let mut frame = Formation {
        ready: now + i64::from(mob.age().unwrap_or(FORM_TIME as i32)).min(FORM_TIME),
        parts: vec![None; PARTS],
    };
    if !frame.save(mob) {
        return None;
    }
    if cells.len() == PARTS {
        let grief = mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true);
        for (slot, block) in frame.parts.iter_mut().zip(cells) {
            let taken = grief
                && mobs.can_spawn_falling_block(world, block.state, Some(block.pos)) == Some(true)
                && world.break_block_as_entity(mob, block.pos, block.state, false) == Some(true);
            *slot = Some(Part {
                state: block.selector,
                taken,
            });
        }
        let _ = frame.save(mob);
    }
    if health.set_attribute(mob, "minecraft:max_health", 80.) {
        health.set_attribute(mob, "minecraft:knockback_resistance", 1.);
        health.set(mob, 80.);
    }
    sound(world, mob, FORM_SOUND);
    Some(frame)
}

// The released body tick independently starts forming for a live player
// target strictly inside eight blocks in three dimensions. Melee's separate
// tighter horizontal trigger and the accepted-hurt trigger remain unchanged.
fn ordinary_player_near(own: [f64; 3], target: [f64; 3]) -> bool {
    let dx = own[0] - target[0];
    let dy = own[1] - target[1];
    let dz = own[2] - target[2];
    ((dx * dx + dy * dy + dz * dz).sqrt() as f32) < 8.
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(es), Some(now)) = (mobs::require(), entities::require(), world.game_time())
    else {
        return;
    };
    if Formation::load(mob).is_some() {
        return;
    }
    if let (Some(own), Ok(ai)) = (mob.view(), mob_ai::require())
        && let Some(id) = ai.target(mob)
        && es.with_entity(world, id, |target| {
            target.flags() & (ENTITY_IS_PLAYER | ENTITY_ALIVE)
                == (ENTITY_IS_PLAYER | ENTITY_ALIVE)
                && target
                    .view()
                    .is_some_and(|view| ordinary_player_near(own.position, view.position))
        }) == Some(true)
        && form(world, mob).is_some()
    {
        return;
    }
    let Some((attacker, hurt_at)) = mobs.last_hurt_by_mob(mob) else {
        return;
    };
    // Combat history is taken after acceptance, never just from an incoming hit.
    // The native combat history already reports world game ticks.
    if !(0..=1).contains(&now.saturating_sub(hurt_at)) {
        return;
    }
    if es.with_entity(world, attacker, |attacker| {
        attacker.flags() & ENTITY_IS_PLAYER != 0
            && mobs.game_mode(attacker).is_some_and(|mode| mode != 1)
    }) == Some(true)
    {
        form(world, mob);
    }
}

fn sound(world: World<'_>, mob: Entity<'_>, id: &str) {
    if let (Ok(audio), Some(view)) = (effects::require(), mob.view()) {
        audio.play_sound(world, view.position, id, SOUND_HOSTILE, 1., 1.);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Swing {
    Left,
    Right,
    Slam,
}

#[derive(Default)]
struct Pursuit {
    swing: Option<(Swing, i64)>,
    rest_until: i64,
}

fn separation(a: [f64; 3], b: [f64; 3]) -> f64 {
    let x = a[0] - b[0];
    let z = a[2] - b[2];
    (x * x + z * z).sqrt().max((a[1] - b[1]).abs() * 0.75)
}

fn bonus(hand: Option<&Part>, tags: tags::Tags) -> f32 {
    let Some(id) = hand.and_then(|part| part.state.split('[').next()) else {
        return 0.;
    };
    if tags.contains("block", "minecraft:anvil", id) {
        6.
    } else if id == "minecraft:stonecutter" {
        4.
    } else if tags.contains("block", WEAPONS, id) {
        2.
    } else {
        0.
    }
}

fn launch(target: Entity<'_>, source: [f64; 3], strong: bool) {
    let Some(view) = target.view() else { return };
    let dx = view.position[0] - source[0];
    let dz = view.position[2] - source[2];
    let denom = (dx * dx + dz * dz).max(0.001);
    let xz = if strong { 1. } else { 0.5 };
    let y = if strong { 0.5 } else { 0.2 };
    if view.on_ground {
        target.change(&EntityChange {
            mask: SET_MOTION,
            motion: [
                view.motion[0] + dx / denom * xz,
                view.motion[1] + y,
                view.motion[2] + dz / denom * xz,
            ],
            ..EntityChange::default()
        });
    }
}

fn strike(world: World<'_>, mob: Entity<'_>, prey: Entity<'_>, frame: &Formation, swing: Swing) {
    let (Some(own), Ok(tags), Ok(ai), Ok(mobs), Ok(es)) = (
        mob.view(),
        tags::require(),
        mob_ai::require(),
        mobs::require(),
        entities::require(),
    ) else {
        return;
    };
    // 2.0.2 duplicates the left-hand damage operand in both pose and hit methods.
    // The hand-specific magnet launch still uses the actual side's block state.
    let left = frame.parts.get(1).and_then(Option::as_ref);
    let base = 2. + bonus(left, tags);
    if swing != Swing::Slam {
        let hand = frame
            .parts
            .get(usize::from(swing == Swing::Left))
            .and_then(Option::as_ref);
        let strong = hand
            .and_then(|part| part.state.split('[').next())
            .is_some_and(|id| {
                matches!(id, "alexscaves:azure_magnet" | "alexscaves:scarlet_magnet")
            });
        ai.attack(world, mob, prey.id(), base);
        launch(prey, own.position, strong);
        return;
    }
    let yaw = f64::from(own.body_yaw).to_radians();
    let origin = Pos::from_coords(own.position);
    let mut ground = origin.y;
    for y in (world.min_y().unwrap_or(-64)..=origin.y).rev() {
        let pos = Pos { y, ..origin };
        let Some(shape) = world.collision_shape(pos) else {
            return;
        };
        if !shape.is_empty() {
            ground = y + 1;
            break;
        }
    }
    let center = [
        own.position[0] - 2. * yaw.sin(),
        f64::from(ground),
        own.position[2] + 2. * yaw.cos(),
    ];
    let lo = [center[0] - 5., center[1] - 1., center[2] - 5.];
    let hi = [center[0] + 5., center[1] + 2., center[2] + 5.];
    for id in es.entities_in(world, lo, hi, mob.id()) {
        es.with_entity(world, id, |target| {
            if target.flags() & ENTITY_ALIVE != 0
                && target
                    .view()
                    .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
                && crate::mob_catalog::logical_entity_id(target) != ID
                && !mobs.allied(mob, target)
            {
                ai.attack(world, mob, id, base * 2. - 2.);
                launch(target, own.position, true);
            }
        });
    }
}

impl StatefulGoal for Pursuit {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require()
            .ok()
            .and_then(|ai| ai.target(mob))
            .is_some()
    }
    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.swing = None;
        self.rest_until = 0;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
            ai.set_aggressive(mob, false);
        }
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(own), Some(now), Ok(ai), Ok(es)) = (
            mob.view(),
            world.game_time(),
            mob_ai::require(),
            entities::require(),
        ) else {
            return;
        };
        let Some(id) = ai.target(mob) else { return };
        es.with_entity(world, id, |prey| {
            let Some(view) = prey.view() else { return };
            ai.look_at(mob, view.position);
            let dx = own.position[0] - view.position[0];
            let dz = own.position[2] - view.position[2];
            let frame = Formation::load(mob).or_else(|| {
                (dx * dx + dz * dz < 10.)
                    .then(|| form(world, mob))
                    .flatten()
            });
            if frame.is_none() || locomotion::valid_destination(world, own.position, view.position)
            {
                ai.walk_to(mob, view.position, 1.);
            } else {
                ai.stop(mob);
            }
            let Some(frame) = frame.filter(|f| now >= f.ready) else {
                return;
            };
            let gap = separation(own.position, view.position);
            let yaw = -((-dx).atan2(-dz) as f32).to_degrees();
            mob.change(&EntityChange {
                mask: SET_HEAD_YAW,
                head_yaw: yaw,
                ..EntityChange::default()
            });
            if let Some((swing, started)) = self.swing {
                if (started + 9..=self.rest_until).contains(&now) && gap < 7.5 {
                    strike(world, mob, prey, &frame, swing);
                }
                if now >= self.rest_until {
                    self.swing = None;
                    ai.set_aggressive(mob, false);
                }
                return;
            }
            if gap >= 5. || now < self.rest_until {
                return;
            }
            let Ok(tags) = tags::require() else { return };
            let armed = bonus(frame.parts.get(1).and_then(Option::as_ref), tags) != 0.;
            let swing = if mob.combat_random_float().unwrap_or(0.5) < if armed { 0.6 } else { 0.4 }
            {
                if mob.combat_random_int(2) == Some(0) {
                    Swing::Left
                } else {
                    Swing::Right
                }
            } else {
                Swing::Slam
            };
            self.swing = Some((swing, now));
            ai.set_aggressive(mob, true);
            self.rest_until = now + if swing == Swing::Slam { 15 } else { 10 };
            sound(world, mob, ATTACK_SOUND);
        });
    }
}

fn die(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Some(view), Some(content)) = (mobs::require(), mob.view(), crate::CONTENT.get())
    else {
        return;
    };
    let Some(source) = mobs.death_source(mob) else {
        return;
    };
    let recent_player = mobs.kill_credit(mob).is_some_and(|id| {
        entities::require().is_ok_and(|entities| {
            entities.with_entity(world, id, |killer| killer.flags() & ENTITY_IS_PLAYER != 0)
                == Some(true)
        })
    });
    if source.causing.is_none() && source.direct.is_none() && !recent_player {
        return;
    }
    if let Some(state) = crate::heart::dry_horizontal(view.yaw)
        && mobs.can_spawn_falling_block(world, state, None) == Some(true)
    {
        let at = Pos::from_coords(view.position);
        mobs.spawn_falling_block(
            world,
            [
                f64::from(at.x) + 0.5,
                view.position[1] + 0.1,
                f64::from(at.z) + 0.5,
            ],
            state,
        );
    }
    if mobs.boolean_gamerule(world, "minecraft:mob_griefing") != Some(true) {
        return;
    }
    if let Some(frame) = Formation::load(mob) {
        for (slot, limb) in frame.parts.into_iter().enumerate() {
            let Some(part) = limb.filter(|part| part.taken) else {
                continue;
            };
            let Some(state) = content.state(&part.state) else {
                continue;
            };
            if mobs.can_spawn_falling_block(world, state, None) != Some(true) {
                continue;
            }
            let side = if slot % 2 == 0 { 1. } else { -1. };
            let angle = f64::from(view.body_yaw).to_radians();
            let out = side * if slot < 2 { 1.15 } else { 0.65 };
            let height = if slot < 2 {
                1.3
            } else {
                2. - (slot / 2) as f64 * 0.35
            };
            mobs.spawn_falling_block(
                world,
                [
                    view.position[0] + angle.cos() * out,
                    view.position[1] + height,
                    view.position[2] + angle.sin() * out,
                ],
                state,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const CENTER: Pos = Pos {
        x: -7,
        y: 150,
        z: 13,
    };
    fn at(dx: i32, dy: i32, dz: i32) -> Pos {
        Pos {
            x: CENTER.x + dx,
            y: CENTER.y + dy,
            z: CENTER.z + dz,
        }
    }

    #[test]
    fn release_survey_walks_eight_complete_layers_outwards_in_order() {
        let cells = positions(CENTER).collect::<Vec<_>>();
        assert_eq!(cells.len(), 8 * 29 * 29);
        assert_eq!(
            cells.iter().copied().collect::<HashSet<_>>().len(),
            cells.len()
        );
        assert_eq!(cells[0], at(0, 3, 0));
        assert_eq!(cells[1], at(0, 3, 1));
        assert_eq!(cells[2], at(0, 3, -1));
        assert!(cells.contains(&at(-14, -4, -14)));
    }

    #[test]
    fn live_player_body_formation_uses_strict_spatial_eight() {
        let origin = [0., 0., 0.];
        assert!(ordinary_player_near(origin, [7., 0., 0.]));
        assert!(!ordinary_player_near(origin, [8., 0., 0.]));
        assert!(!ordinary_player_near(origin, [0., 8., 0.]));
        assert!(!ordinary_player_near(origin, [6., 6., 0.]));
        assert!(ordinary_player_near(origin, [3., 6., 3.]));
    }

    #[test]
    fn weapons_precede_magnetic_parts_and_no_position_is_charged_twice() {
        let items = choose(
            CENTER,
            |pos| {
                let delta = pos.x - CENTER.x;
                if pos.y != CENTER.y || pos.z != CENTER.z || !(-5..=7).contains(&delta) {
                    return None;
                }
                let class = match delta {
                    2..=4 => Material::Weapon,
                    -5..=-1 => Material::Magnetic,
                    _ => Material::General,
                };
                Some((class, delta.unsigned_abs(), delta.to_string()))
            },
            || 0.,
        );
        assert_eq!(items.len(), PARTS);
        assert_eq!(
            items[..3].iter().map(|p| p.pos).collect::<Vec<_>>(),
            [at(2, 0, 0), at(3, 0, 0), at(4, 0, 0)]
        );
        assert_eq!(
            items.iter().map(|p| p.pos).collect::<HashSet<_>>().len(),
            PARTS
        );
    }
}
