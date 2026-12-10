//! Cave centipede from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, Difficulty, World, WorldExtension},
    effects, entities,
    entities::Entity,
    mob_ai::{
        self, Goal, goal_control, goal_phase, native_goal_kind as native,
        native_target_predicate as predicate,
    },
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:centipede_head";
pub const TARGET: u64 = 640207;
pub const MELEE: u64 = 640208;
pub const FLEE_LIGHT: u64 = 640209;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    target: Option<(i32, [u8; 16])>,
    last_hit: Option<i32>,
    retaliation: bool,
    unseen_since: Option<i64>,
    next_attack: i64,
    segments: u8,
    flee: Option<[f64; 3]>,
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
}

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

fn prey_replaces_best(candidate: (u8, f64), best: (u8, f64), range_sq: f64) -> bool {
    candidate.1 < range_sq && candidate < best
}

fn select_target(world: World<'_>, mob: Entity<'_>, state: &mut State) {
    let (Ok(ai), Ok(g), Ok(es), Ok(m), Some(v), Some(now)) = (
        mob_ai::require(),
        mob_ai::require_goal_control(),
        entities::require(),
        mobs::require(),
        mob.view(),
        world.game_time(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(32.);
    let valid = |e: Entity<'_>| {
        e.id() != mob.id()
            && !m.allied(mob, e)
            && e.flags() & entities::ENTITY_ALIVE != 0
            && !matches!(m.game_mode(e), Some(1 | 3))
            && g.target_predicates(mob, e.id()) & predicate::CAN_ATTACK != 0
    };
    let visible = |id| g.target_predicates(mob, id) & predicate::LINE_OF_SIGHT != 0;
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && state.last_hit != Some(hit)
    {
        state.last_hit = Some(hit);
        if let Some(target) = es
            .with_entity(world, id, |e| {
                valid(e).then(|| m.uuid(e).map(|uuid| (id, uuid))).flatten()
            })
            .flatten()
        {
            state.target = Some(target);
            state.retaliation = true;
            state.unseen_since = None;
        }
    }
    if let Some((id, uuid)) = state.target {
        let retained = es
            .with_entity(world, id, |e| {
                valid(e)
                    && m.uuid(e) == Some(uuid)
                    && e.view()
                        .is_some_and(|t| distance_sq(v.position, t.position) <= range * range)
            })
            .unwrap_or(false);
        if visible(id) {
            state.unseen_since = None;
        } else if state.unseen_since.is_none() {
            state.unseen_since = Some(now);
        }
        let memory = if state.retaliation { 300 } else { 60 };
        if retained
            && state
                .unseen_since
                .is_none_or(|since| now.saturating_sub(since) <= memory)
        {
            if ai.target(mob) != Some(id) {
                ai.set_target(world, mob, Some(id));
            }
            return;
        }
        state.target = None;
        state.retaliation = false;
        state.unseen_since = None;
    }
    let hunt_players = super::random(20) == 0;
    let hunt_villagers = super::random(20) == 0;
    let hunt_roaches = super::random(45) == 0;
    if hunt_players || hunt_villagers || hunt_roaches {
        let mut best = (u8::MAX, range * range);
        for id in es.entities_matching(
            world,
            v.position.map(|p| p - range),
            v.position.map(|p| p + range),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ) {
            es.with_entity(world, id, |e| {
                // Independent equal-priority Java goals run in registration order.
                let priority = if hunt_players && e.registry_id() == "minecraft:player" {
                    0
                } else if hunt_villagers
                    && matches!(
                        e.registry_id(),
                        "minecraft:villager" | "minecraft:wandering_trader"
                    )
                {
                    1
                } else if hunt_roaches && m.kind(e) == Some("alexsmobs:cockroach") {
                    2
                } else {
                    return;
                };
                if !valid(e) || !visible(id) {
                    return;
                }
                if let (Some(t), Some(uuid)) = (e.view(), m.uuid(e)) {
                    let dist = distance_sq(v.position, t.position);
                    let candidate = (priority, dist);
                    if prey_replaces_best(candidate, best, range * range) {
                        best = candidate;
                        state.target = Some((id, uuid));
                    }
                }
            });
        }
    }
    ai.set_target(world, mob, state.target.map(|(id, _)| id));
}

fn poison_ticks(difficulty: Option<Difficulty>) -> u32 {
    match difficulty {
        Some(Difficulty::Hard) => 400,
        Some(Difficulty::Normal) => 200,
        _ => 60,
    }
}

fn block_pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}

fn find_light_shelter(
    origin: Pos,
    mut random: impl FnMut(u64) -> u64,
    mut brightness: impl FnMut(Pos) -> Option<u8>,
) -> Option<[f64; 3]> {
    for _ in 0..10 {
        let candidate = Pos {
            x: origin.x + random(20) as i32 - 10,
            y: origin.y + random(6) as i32 - 3,
            z: origin.z + random(20) as i32 - 10,
        };
        if brightness(candidate).is_some_and(|light| light < 5) {
            return Some([
                f64::from(candidate.x) + 0.5,
                f64::from(candidate.y),
                f64::from(candidate.z) + 0.5,
            ]);
        }
    }
    None
}

pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | MELEE | FLEE_LIGHT)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let mut state = State::load(mob);
    if key == TARGET {
        if phase == goal_phase::TICK {
            select_target(world, mob, &mut state);
            state.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Ok(ai), Ok(g), Ok(es), Some(v), Some(now)) = (
        mob_ai::require(),
        mob_ai::require_goal_control(),
        entities::require(),
        mob.view(),
        world.game_time(),
    ) else {
        return false;
    };
    if key == FLEE_LIGHT {
        match phase {
            goal_phase::CAN_START => {
                if ai.target(mob).is_some()
                    || super::random(75) != 0
                    || world.raw_brightness(block_pos(v.position), 0).unwrap_or(0) < 5
                {
                    return false;
                }
                if let Some(shelter) =
                    find_light_shelter(block_pos(v.position), super::random, |candidate| {
                        world.raw_brightness(candidate, 0)
                    })
                {
                    state.flee = Some(shelter);
                    state.save(mob);
                    return true;
                }
            }
            goal_phase::START => {
                if let Some(p) = state.flee {
                    ai.walk_to(mob, p, 1.);
                }
            }
            goal_phase::CONTINUE => return ai.navigating(mob),
            goal_phase::STOP => {
                ai.stop(mob);
                state.flee = None;
                state.save(mob);
            }
            _ => {}
        }
        return false;
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    let flags = g.target_predicates(mob, id);
    if flags & predicate::CAN_ATTACK == 0 {
        return false;
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return true;
    }
    if phase != goal_phase::TICK {
        return false;
    }
    let Some(position) = es
        .with_entity(world, id, |e| e.view().map(|t| t.position))
        .flatten()
    else {
        return false;
    };
    ai.look_at(mob, position);
    if flags & predicate::IN_MELEE_RANGE == 0 || flags & predicate::LINE_OF_SIGHT == 0 {
        if !ai.navigating(mob) || now % 10 == 0 {
            ai.walk_to(mob, position, 1.4);
        }
    } else {
        ai.stop(mob);
        if now >= state.next_attack {
            state.next_attack = now + 20;
            state.save(mob);
            let damage = mob.attribute_value("minecraft:attack_damage").unwrap_or(8.) as f32;
            if ai.attack(world, mob, id, damage) {
                es.with_entity(world, id, |target| {
                    target.add_effect(
                        "minecraft:poison",
                        poison_ticks(world.difficulty()) as i32,
                        1,
                        false,
                        true,
                    )
                });
                if let Ok(fx) = effects::require() {
                    fx.play_sound(world, v.position, "alexsmobs:centipede_attack", 5, 1., 1.);
                    fx.emit_game_event(
                        world,
                        "minecraft:entity_interact",
                        v.position,
                        Some(mob.id()),
                    );
                }
            }
        }
    }
    false
}

pub fn tick(_: World<'_>, mob: Entity<'_>) {
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::WANDER, 2, 1., ""),
            (native::LOOK_AT_ENTITY, 3, 6., "minecraft:player"),
            (native::LOOK_AROUND, 4, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    mob.set_step_height(3.);
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    let mut state = State::load(mob);
    if !(5..=8).contains(&state.segments) {
        state.segments = 5 + super::random(4) as u8;
        state.save(mob);
    }
    // shortcut: straight, level hit regions until the host can render and animate
    // the released linked body and tail with terrain-following segment transforms.
    let (sin, cos) = f64::from(v.yaw).to_radians().sin_cos();
    let regions: Vec<_> = (0..=state.segments)
        .map(|i| {
            let offset = f64::from(i) * 0.9;
            let x = sin * offset;
            let z = -cos * offset;
            abi::MultipartRegion {
                min: [x - 0.45, 0., z - 0.45],
                max: [x + 0.45, 0.9, z + 0.45],
                damage_multiplier: 1.,
            }
        })
        .collect();
    m.set_multipart_regions(mob, &regions);
}

// DefaultBiomes.CAVES_MONSTER. Explicit cave biomes are independent alternatives.
const BIOMES: &str = "#minecraft:is_overworld&!#forge:no_default_monsters&!#minecraft:is_ocean&!#forge:is_mushroom&!minecraft:mushroom_fields&!minecraft:deep_dark|terralith:cave/andesite_caves|terralith:cave/desert_caves|terralith:cave/diorite_caves|terralith:cave/granite_caves|terralith:cave/ice_caves|terralith:cave/infested_caves|terralith:cave/thermal_caves|terralith:cave/crystal_caves|terralith:cave/frostfire_caves|terralith:cave/mantle_caves|terralith:cave/deep_caves|terralith:cave/tuff_caves";

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // The carrier supplies ordinary monster placement and darkness checks.
    check.position.y <= super::config::cave_centipede_spawn_height()
        && !world.can_see_sky(check.position)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/centipede_head");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::Surface)?;
    content::require()?.require_extension(WorldExtension::MobWorldQueries)?;
    content::require()?.require_extension(WorldExtension::RawBrightness)?;
    mobs::require()?.require_extension(MobsExtension::MultipartRegions)?;
    mob_ai::require_goal_control()?;
    mobs::require_loot()?.require_select_default()?;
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
            carrier: "minecraft:spider",
            attributes: &[
                ("minecraft:max_health", 35.),
                ("minecraft:follow_range", 32.),
                ("minecraft:armor", 6.),
                ("minecraft:attack_damage", 8.),
                ("minecraft:knockback_resistance", 0.5),
                ("minecraft:movement_speed", 0.22_f32 as f64),
                ("minecraft:step_height", 3.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.9, 0.9, 0.765], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 8,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: true,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (FLEE_LIGHT, 5, goal_control::MOVE),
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
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:centipede_hurt",
        "alexsmobs:centipede_hurt",
        "alexsmobs:centipede_walk",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prey_acquisition_prefers_registration_order_then_distance() {
        let range_sq = 32.0_f64.powi(2);
        let mut best = (u8::MAX, range_sq);
        for candidate in [(2, 1.), (1, 16.), (0, 100.), (2, 0.5), (0, 25.), (0, 36.)] {
            if prey_replaces_best(candidate, best, range_sq) {
                best = candidate;
            }
        }
        assert_eq!(best.0, 0);
        assert!((best.1 - 25.).abs() < 1e-9);
        assert!(!prey_replaces_best((0, range_sq), (2, 1.), range_sq));
    }

    #[test]
    fn flee_light_selects_first_dark_sample_at_bottom_center() {
        let origin = Pos {
            x: 10,
            y: 20,
            z: 30,
        };
        let mut offsets = [0, 0, 0, 10, 3, 10, 19, 5, 19].into_iter();
        let mut sampled = Vec::new();
        let shelter = find_light_shelter(
            origin,
            |bound| {
                let value = offsets.next().unwrap();
                assert!(value < bound);
                value
            },
            |pos| {
                sampled.push((pos.x, pos.y, pos.z));
                match sampled.len() {
                    1 => Some(5),
                    2 => None,
                    _ => Some(4),
                }
            },
        )
        .unwrap();
        assert_eq!(sampled, [(0, 17, 20), (10, 20, 30), (19, 22, 39)]);
        for (actual, expected) in shelter.into_iter().zip([19.5, 22., 39.5]) {
            assert!((actual - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn flee_light_stops_after_ten_unsuitable_samples() {
        let mut samples = 0;
        assert!(
            find_light_shelter(
                Pos { x: 0, y: 0, z: 0 },
                |_| 0,
                |_| {
                    samples += 1;
                    Some(5)
                }
            )
            .is_none()
        );
        assert_eq!(samples, 10);
    }
}
