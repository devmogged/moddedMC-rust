//! Warped Fungussus (pinned Legendary Monsters 2.2.4). Native target,
//! 15/30-tick delayed melee, inherited short-range swing, random teleport
//! and per-entity saved combat timers; unmodified clients see a skeleton.

use crate::{ENTITIES, MOB_AI, MOBS};
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

pub const ID: &str = "legendary_monsters:warped_fungussus";
const TARGET: u64 = 0x4c4d_3001;
const ATTACK: u64 = 0x4c4d_3002;
const WANDER: u64 = 0x4c4d_3003;
const LOOK: u64 = 0x4c4d_3004;
const PERSIST: u64 = 0x4c4d_3005;
const FOLLOW: f64 = 30.0;
const HIT_DAMAGE: f32 = 7.0;
// The source compares linear distanceTo with the literal 3*6, not distance².
const SCRIPTED_HIT_DISTANCE: f64 = 18.0;
const VANILLA_HIT_DISTANCE: f64 = 2.5;
const FIRST_DELAY: u8 = 15;
const REPEAT_DELAY: u8 = 30;
const VANILLA_DELAY: u8 = 20;
const TELEPORT_ATTEMPTS: u64 = 10;
const TELEPORT_RANGE: f64 = 10.0;
const MAGIC: [u8; 5] = *b"LMFG\x01";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Clock {
    scripted: u8,
    vanilla: u8,
    animation: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Hits {
    vanilla: bool,
    scripted: bool,
}

impl Clock {
    fn encode(self) -> [u8; 8] {
        let mut bytes = [0u8; 8];
        bytes[..5].copy_from_slice(&MAGIC);
        bytes[5] = self.scripted;
        bytes[6] = self.vanilla;
        bytes[7] = u8::from(self.animation);
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        if bytes.len() != 8
            || bytes[..5] != MAGIC
            || bytes[5] > REPEAT_DELAY
            || bytes[6] > VANILLA_DELAY
            || bytes[7] > 1
        {
            return Self::default();
        }
        Self {
            scripted: bytes[5],
            vanilla: bytes[6],
            animation: bytes[7] != 0,
        }
    }

    // The source calls super.checkAndPerformAttack first, which can land a
    // separate vanilla melee swing before its own scripted 15/30-tick hit.
    fn advance(&mut self, distance: Option<f64>) -> Hits {
        let Some(distance) = distance else {
            self.scripted = 0;
            self.animation = false;
            return Hits::default();
        };
        self.vanilla = self.vanilla.saturating_sub(1);
        let vanilla = distance <= VANILLA_HIT_DISTANCE && self.vanilla == 0;
        if vanilla {
            self.vanilla = VANILLA_DELAY;
        }
        if distance > SCRIPTED_HIT_DISTANCE {
            self.scripted = REPEAT_DELAY;
            self.animation = false;
            return Hits {
                vanilla,
                scripted: false,
            };
        }
        if self.scripted == 0 {
            self.scripted = FIRST_DELAY;
        }
        self.scripted -= 1;
        self.animation = self.scripted <= FIRST_DELAY;
        let scripted = self.scripted == 0;
        if scripted {
            self.scripted = REPEAT_DELAY;
            self.animation = false;
        }
        Hits { vanilla, scripted }
    }
}

fn state(mob: Entity<'_>) -> Clock {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .map_or(Clock::default(), |bytes| Clock::decode(&bytes))
}

fn save(mob: Entity<'_>, clock: Clock) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_state(mob, &clock.encode());
    }
}

pub fn damage_allowed(source: &str) -> bool {
    !matches!(
        source,
        "minecraft:fall" | "minecraft:lava" | "minecraft:in_fire" | "minecraft:on_fire"
    )
}

pub fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | WANDER | LOOK | PERSIST)
}

fn distance_squared(from: [f64; 3], to: [f64; 3]) -> f64 {
    from.into_iter().zip(to).map(|(a, b)| (a - b).powi(2)).sum()
}

fn candidate(entity: Entity<'_>) -> Option<(u8, [f64; 3])> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if view.kind & ENTITY_PLAYER != 0 {
        return MOBS
            .get()?
            .game_mode(entity)
            .filter(|mode| *mode == 0 || *mode == 2)
            .map(|_| (0, view.position));
    }
    match crate::vanilla_type_path(entity.type_id()) {
        "iron_golem" | "snow_golem" => Some((1, view.position)),
        _ => None,
    }
}

fn target_at(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    ENTITIES
        .get()?
        .with_entity(world, id, |entity| candidate(entity).map(|(_, at)| at))?
}

fn best_target(
    origin: [f64; 3],
    candidates: impl IntoIterator<Item = (i32, u8, [f64; 3])>,
) -> Option<i32> {
    candidates
        .into_iter()
        .filter_map(|(id, priority, at)| {
            let distance = distance_squared(origin, at);
            (distance <= FOLLOW * FOLLOW).then_some((priority, distance, id))
        })
        .min_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        })
        .map(|(_, _, id)| id)
}

fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let retaliator = ai.last_hurt_by(mob).map(|(id, _)| id).filter(|id| {
        *id != mob.id()
            && target_at(world, *id).is_some_and(|at| distance_squared(from, at) <= FOLLOW * FOLLOW)
    });
    let target = retaliator.or_else(|| {
        let min = from.map(|x| x - FOLLOW);
        let max = from.map(|x| x + FOLLOW);
        let ranked = entities
            .entities_matching(
                world,
                min,
                max,
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                let (priority, at) = entities.with_entity(world, id, candidate)??;
                Some((id, priority, at))
            });
        best_target(from, ranked)
    });
    if ai.target(mob) != target {
        ai.set_target(world, mob, target);
    }
}

fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = MOB_AI.get()?.target(mob)?;
    Some((id, target_at(world, id)?))
}

fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn teleport_randomly(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    for index in 0..TELEPORT_ATTEMPTS {
        let seed = mix((mob.id() as u64).rotate_left(22) ^ moddedmc_api::tick_count() ^ index);
        let unit = |value: u64| ((value >> 11) as f64) / 9_007_199_254_740_992.0;
        let at = [
            view.position[0] + (unit(seed) - 0.5) * TELEPORT_RANGE,
            view.position[1],
            view.position[2] + (unit(mix(seed)) - 0.5) * TELEPORT_RANGE,
        ];
        if !at.iter().all(|v| v.is_finite())
            || at[0].abs() > 29_999_995.0
            || at[2].abs() > 29_999_995.0
            || at[1] < -20_000.0
            || at[1] > 20_000.0
        {
            continue;
        }
        let pos = moddedmc_api::Pos {
            x: at[0].floor() as i32,
            y: at[1].floor() as i32,
            z: at[2].floor() as i32,
        };
        let below = moddedmc_api::Pos {
            y: pos.y - 1,
            ..pos
        };
        if world
            .collision_shape(pos)
            .is_some_and(|shape| shape.is_empty())
            && world
                .collision_shape(below)
                .is_some_and(|shape| !shape.is_empty())
        {
            mob.set_position(at);
            mob.reset_fall_distance();
            break;
        }
    }
}

fn attack_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let target = target(world, mob);
    match phase {
        goal_phase::CAN_START => target.is_some() || current.scripted != 0,
        goal_phase::CONTINUE => target.is_some(),
        goal_phase::START => {
            if current.scripted == 0 {
                save(
                    mob,
                    Clock {
                        scripted: FIRST_DELAY,
                        ..current
                    },
                );
            }
            false
        }
        goal_phase::TICK => {
            let current_target = target.and_then(|(_, at)| {
                let from = mob.view()?.position;
                Some((distance_squared(from, at).sqrt(), at))
            });
            let mut clock = current;
            let events = clock.advance(current_target.map(|(distance, _)| distance));
            if clock != current {
                save(mob, clock);
            }
            if let Some((id, at)) = target {
                ai.look_at(mob, at);
                if let Some((distance, _)) = current_target
                    && distance > VANILLA_HIT_DISTANCE
                    && (!ai.navigating(mob)
                        || (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(10))
                {
                    ai.walk_to(mob, at, 3.0);
                }
                if events.vanilla {
                    ai.attack(world, mob, id, HIT_DAMAGE);
                }
                if events.scripted {
                    ai.attack(world, mob, id, HIT_DAMAGE);
                    if mix(mob.id() as u64 ^ moddedmc_api::tick_count()) & 1 == 0 {
                        teleport_randomly(world, mob);
                    }
                }
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            if target.is_none() {
                save(mob, Clock::default());
            }
            false
        }
        _ => false,
    }
}

fn wander_goal(phase: u32, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    match phase {
        goal_phase::CAN_START => {
            ai.target(mob).is_none()
                && (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(115)
        }
        goal_phase::CONTINUE => ai.target(mob).is_none() && ai.navigating(mob),
        goal_phase::START => {
            if let Some(view) = mob.view() {
                let seed = mix(mob.id() as u64 ^ moddedmc_api::tick_count());
                let delta = |offset| (mix(seed ^ offset) % 17) as f64 - 8.0;
                ai.walk_to(
                    mob,
                    [
                        view.position[0] + delta(19),
                        view.position[1],
                        view.position[2] + delta(37),
                    ],
                    3.0,
                );
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

fn idle_look(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    if ai.target(mob).is_some() {
        return;
    }
    let low = view.position.map(|x| x - 3.0);
    let high = view.position.map(|x| x + 3.0);
    let closest = entities
        .entities_matching(
            world,
            low,
            high,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            let at = entities.with_entity(world, id, |entity| {
                let data = entity.view()?;
                (data.kind & ENTITY_PLAYER != 0).then_some(data.position)
            })??;
            Some((id, distance_squared(view.position, at), at))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    if let Some((_, _, at)) = closest {
        ai.look_at(mob, at);
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack_goal(phase, world, mob),
        WANDER => wander_goal(phase, mob),
        LOOK => {
            if phase == goal_phase::TICK {
                idle_look(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        PERSIST => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    MOBS.get().ok_or(missing)?.add_mob(
        registry,
        &Mob {
            id: ID,
            // Source 1x2.5 fire-immune mob; fire-immune Wither Skeleton is
            // a close stock-client-compatible carrier (0.7x2.4).
            carrier: "minecraft:wither_skeleton",
            attributes: &[
                ("minecraft:max_health", 100.0),
                ("minecraft:knockback_resistance", 1.0),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 10.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 1.0),
                ("minecraft:attack_damage", 7.0),
            ],
        },
    )?;
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.replace_goals(registry, ID)?;
    for (key, priority, controls) in [
        (PERSIST, 0, 0),
        (TARGET, 1, goal_control::TARGET),
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (LOOK, 2, goal_control::LOOK),
        (WANDER, 3, goal_control::MOVE),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_scripted_and_inherited_melee_are_independent() {
        let mut clock = Clock {
            scripted: FIRST_DELAY,
            ..Clock::default()
        };
        let mut scripted = vec![];
        let mut vanilla = vec![];
        for tick in 1..=75 {
            let hits = clock.advance(Some(2.0));
            if hits.scripted {
                scripted.push(tick);
            }
            if hits.vanilla {
                vanilla.push(tick);
            }
            if tick == 12 {
                clock = Clock::decode(&clock.encode());
            }
        }
        assert_eq!(scripted, [15, 45, 75]);
        assert_eq!(vanilla, [1, 21, 41, 61]);
    }

    #[test]
    fn retreat_resets_scripted_clock_and_survives_restart() {
        let mut clock = Clock {
            scripted: 4,
            vanilla: 3,
            animation: true,
        };
        assert!(!clock.advance(Some(SCRIPTED_HIT_DISTANCE + 0.01)).scripted);
        assert!(!clock.animation);
        assert_eq!(clock.scripted, REPEAT_DELAY);
        assert_eq!(Clock::decode(&clock.encode()), clock);
        clock.advance(None);
        assert_eq!(clock.scripted, 0);
    }

    #[test]
    fn source_damage_filters_and_untrusted_state() {
        for damage in [
            "minecraft:fall",
            "minecraft:lava",
            "minecraft:in_fire",
            "minecraft:on_fire",
        ] {
            assert!(!damage_allowed(damage));
        }
        assert!(damage_allowed("minecraft:generic"));
        assert_eq!(Clock::decode(b"invalid"), Clock::default());
        assert_eq!(Clock::decode(b"LMFG\x01\xff\x00\x00"), Clock::default());
    }

    #[test]
    fn source_players_rank_ahead_of_nearer_golems() {
        assert_eq!(
            best_target(
                [0.0; 3],
                [
                    (2, 1, [1.0, 0.0, 0.0]),
                    (3, 0, [15.0, 0.0, 0.0]),
                    (4, 0, [31.0, 0.0, 0.0]),
                ]
            ),
            Some(3)
        );
        assert_eq!(TELEPORT_ATTEMPTS, 10);
        assert_eq!(TELEPORT_RANGE, 10.0);
    }
}
