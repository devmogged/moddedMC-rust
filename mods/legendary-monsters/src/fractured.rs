//! Collapsed Kingdom Fractured entity (pinned 2.2.4): short-range 35-tick
//! melee, dash frame5, 180°/15-damage cleave frame11 and possessed-armor
//! teammate immunity. Uses a stock fire-immune Wither Skeleton carrier.

use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_MOTION},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS};

pub const ID: &str = "legendary_monsters:fractured";
const TARGET: u64 = 0x4c4d_4001;
const ATTACK: u64 = 0x4c4d_4002;
const WALK: u64 = 0x4c4d_4003;
const LOOK: u64 = 0x4c4d_4004;
const PERSIST: u64 = 0x4c4d_4005;
const FOLLOW: f64 = 18.0;
const REACH: f64 = 3.5;
const ATTACK_DURATION: u8 = 35;
const DASH_FRAME: u8 = 5;
const IMPACT_FRAME: u8 = 11;
const SWEEP_RADIUS: f64 = 1.75;
const SWEEP_HEIGHT: f64 = 3.0;
const HIT_DAMAGE: f32 = 15.0; // 14 source damage + 1 default config multiplier
// Source reference until the host exposes active-shield disabling.
#[cfg(test)]
const SOURCE_SHIELD_DISABLE: u32 = 30;
const MAGIC: [u8; 5] = *b"LMFR\x02";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Attack {
    frame: u8,
}

impl Attack {
    // Entity IDs are allocated per running world, so serializing an ID from
    // before a restart risks binding a saved attack to a different entity.
    // v2 keeps only the original animation frame; v1 loads frame only.
    fn encode(self) -> [u8; 6] {
        let mut result = [0; 6];
        result[..5].copy_from_slice(&MAGIC);
        result[5] = self.frame;
        result
    }

    fn decode(bytes: &[u8]) -> Self {
        match bytes {
            [b'L', b'M', b'F', b'R', 2, frame] if *frame <= ATTACK_DURATION => {
                Self { frame: *frame }
            }
            [b'L', b'M', b'F', b'R', 1, frame, _, _, _, _] if *frame <= ATTACK_DURATION => {
                Self { frame: *frame }
            }
            _ => Self::default(),
        }
    }

    fn advance(&mut self) -> (bool, bool) {
        if self.frame == 0 {
            return (false, false);
        }
        let dash = self.frame == DASH_FRAME;
        let sweep = self.frame == IMPACT_FRAME;
        self.frame = if self.frame >= ATTACK_DURATION {
            0
        } else {
            self.frame + 1
        };
        (dash, sweep)
    }
}

fn state(mob: Entity<'_>) -> Attack {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .map_or(Attack::default(), |bytes| Attack::decode(&bytes))
}

fn save(mob: Entity<'_>, attack: Attack) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_state(mob, &attack.encode());
    }
}

pub fn damage_allowed(damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:in_wall")
}

pub fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | WALK | LOOK | PERSIST)
}

pub(crate) fn allies(id: &str) -> bool {
    matches!(
        id,
        "legendary_monsters:haunted_guard"
            | "legendary_monsters:haunted_knight"
            | "legendary_monsters:posessed_paladin"
            | "legendary_monsters:beheaded_knight"
            | "legendary_monsters:resurrected_knight"
            | "legendary_monsters:fractured_apostle"
            | ID
    )
}

pub(crate) fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn candidate(entity: Entity<'_>) -> Option<(u8, [f64; 3])> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if MOBS
        .get()
        .and_then(|mobs| mobs.kind(entity))
        .is_some_and(allies)
    {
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
        "iron_golem" => Some((1, view.position)),
        "snow_golem" => Some((2, view.position)),
        _ => None,
    }
}

pub(crate) fn target(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    ENTITIES
        .get()?
        .with_entity(world, id, |entity| candidate(entity).map(|(_, at)| at))?
}

fn nearest(origin: [f64; 3], ranked: impl IntoIterator<Item = (i32, u8, [f64; 3])>) -> Option<i32> {
    ranked
        .into_iter()
        .filter_map(|(id, priority, at)| {
            let d = dist2(origin, at);
            (d <= FOLLOW * FOLLOW).then_some((priority, d, id))
        })
        .min_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        })
        .map(|(_, _, id)| id)
}

pub(crate) fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let origin = view.position;
    let retaliator = ai.last_hurt_by(mob).map(|(id, _)| id).filter(|id| {
        *id != mob.id() && target(world, *id).is_some_and(|at| dist2(at, origin) <= FOLLOW * FOLLOW)
    });
    let preferred = retaliator.or_else(|| {
        let low = origin.map(|x| x - FOLLOW);
        let high = origin.map(|x| x + FOLLOW);
        nearest(
            origin,
            entities
                .entities_matching(
                    world,
                    low,
                    high,
                    mob.id(),
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                )
                .into_iter()
                .filter_map(|id| {
                    let (priority, at) = entities.with_entity(world, id, candidate)??;
                    Some((id, priority, at))
                }),
        )
    });
    if ai.target(mob) != preferred {
        ai.set_target(world, mob, preferred);
    }
}

pub(crate) fn forward_sweep(from: [f64; 3], to: [f64; 3], yaw: f32) -> bool {
    let dx = to[0] - from[0];
    let dz = to[2] - from[2];
    let range = (dx * dx + dz * dz).sqrt();
    if range > SWEEP_RADIUS || (to[1] - from[1]).abs() > SWEEP_HEIGHT {
        return false;
    }
    let candidate_yaw = dz.atan2(dx).to_degrees() - 90.0;
    ((candidate_yaw - f64::from(yaw) + 180.0).rem_euclid(360.0) - 180.0).abs() <= 90.0
}

fn sweep(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let low = [
        from[0] - SWEEP_RADIUS,
        from[1] - SWEEP_HEIGHT,
        from[2] - SWEEP_RADIUS,
    ];
    let high = [
        from[0] + SWEEP_RADIUS,
        from[1] + SWEEP_HEIGHT,
        from[2] + SWEEP_RADIUS,
    ];
    let mut found: Vec<_> = entities
        .entities_matching(
            world,
            low,
            high,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter(|id| {
            entities
                .with_entity(world, *id, |entity| {
                    let view = entity.view()?;
                    if entity.flags() & ENTITY_ALIVE == 0
                        || view.kind & ENTITY_LIVING == 0
                        || MOBS
                            .get()
                            .and_then(|mobs| mobs.kind(entity))
                            .is_some_and(allies)
                    {
                        return None;
                    }
                    forward_sweep(from, view.position, mob.view()?.body_yaw).then_some(())
                })
                .flatten()
                .is_some()
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    for id in found {
        ai.attack(world, mob, id, HIT_DAMAGE);
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            from,
            "minecraft:entity.player.attack.sweep",
            SOUND_NEUTRAL,
            1.0,
            0.6,
        );
    }
}

fn attack_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let enemy = ai
        .target(mob)
        .and_then(|id| target(world, id).map(|at| (id, at)));
    match phase {
        goal_phase::CAN_START => {
            current.frame != 0
                || enemy.zip(mob.view()).is_some_and(|((_, at), view)| {
                    dist2(at, view.position) < REACH * REACH && (mix(moddd_tick(mob)) % 35) < 16
                })
        }
        goal_phase::CONTINUE => current.frame != 0,
        goal_phase::START => {
            if current.frame == 0 {
                save(mob, Attack { frame: 1 });
            }
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let mut running = current;
            let (dash, impact) = running.advance();
            if running != current {
                save(mob, running);
            }
            if let Some((_, at)) = enemy {
                ai.look_at(mob, at);
                if dash && let Some(view) = mob.view() {
                    mob.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: [
                            (at[0] - view.position[0]) * 0.25,
                            0.0,
                            (at[2] - view.position[2]) * 0.25,
                        ],
                        ..EntityChange::default()
                    });
                }
            }
            if impact {
                sweep(world, mob);
            }
            false
        }
        goal_phase::STOP => {
            if current.frame == 0 {
                save(mob, Attack::default());
            }
            false
        }
        _ => false,
    }
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn moddd_tick(mob: Entity<'_>) -> u64 {
    moddedmc_api::tick_count() ^ (mob.id() as u64).rotate_left(13)
}

fn chase_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let at = ai.target(mob).and_then(|id| target(world, id));
    let approach = at
        .zip(mob.view())
        .filter(|(position, view)| {
            state(mob).frame == 0 && dist2(*position, view.position) > REACH * REACH
        })
        .map(|(position, _)| position);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => approach.is_some(),
        goal_phase::START => {
            if let Some(position) = approach {
                ai.walk_to(mob, position, 3.0);
            }
            false
        }
        goal_phase::TICK => {
            if let Some(position) = approach
                && (!ai.navigating(mob) || moddd_tick(mob).is_multiple_of(10))
            {
                ai.walk_to(mob, position, 3.0);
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

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack_goal(phase, world, mob),
        WALK => chase_goal(phase, world, mob),
        LOOK => {
            if phase == goal_phase::TICK
                && let Some(ai) = MOB_AI.get()
                && let Some(id) = ai.target(mob)
                && let Some(at) = target(world, id)
            {
                ai.look_at(mob, at);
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
            // Source is 1x2 and fire-immune. Wither Skeleton keeps both
            // properties visible to a completely stock 26.3 client.
            carrier: "minecraft:wither_skeleton",
            attributes: &[
                ("minecraft:max_health", 40.0),
                ("minecraft:knockback_resistance", 0.7),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 10.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 1.3),
                ("minecraft:attack_damage", 11.0),
            ],
        },
    )?;
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.replace_goals(registry, ID)?;
    for (key, priority, controls) in [
        (PERSIST, 0, 0),
        (TARGET, 1, goal_control::TARGET),
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (WALK, 2, goal_control::MOVE),
        (LOOK, 3, goal_control::LOOK),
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
    fn exact_source_windup_and_dash_survive_restart() {
        let mut attack = Attack { frame: 1 };
        let mut dash_at = vec![];
        let mut impact_at = vec![];
        for tick in 1..=ATTACK_DURATION {
            let (dash, impact) = attack.advance();
            if dash {
                dash_at.push(tick);
            }
            if impact {
                impact_at.push(tick);
            }
            if tick == 7 {
                attack = Attack::decode(&attack.encode());
            }
        }
        assert_eq!(dash_at, [DASH_FRAME]);
        assert_eq!(impact_at, [IMPACT_FRAME]);
        assert_eq!(attack.frame, 0);
        assert_eq!(attack.encode().len(), 6);
        assert_eq!(Attack::decode(b"invalid"), Attack::default());
    }

    #[test]
    fn prior_saved_world_ids_are_discarded_without_restarting_attack() {
        let mut old = *b"LMFR\x01\x0a\x00\x00\x00\x00";
        old[6..10].copy_from_slice(&441_i32.to_le_bytes());
        let restored = Attack::decode(&old);
        assert_eq!(restored.frame, 10);
        assert_eq!(restored.encode(), *b"LMFR\x02\x0a");
        assert_eq!(Attack::decode(b"LMFR\x02\xff"), Attack::default());
    }
    #[test]
    fn source_cone_and_damage_immunities_are_distinct() {
        assert!(forward_sweep([0.0; 3], [0.0, 0.0, 1.5], 0.0));
        assert!(!forward_sweep([0.0; 3], [0.0, 0.0, -1.5], 0.0));
        assert!(!forward_sweep([0.0; 3], [0.0, 3.1, 1.5], 0.0));
        assert!(!damage_allowed("minecraft:fall"));
        assert!(!damage_allowed("minecraft:in_wall"));
        assert!(damage_allowed("minecraft:generic"));
        assert!(allies(ID));
        assert!(!allies("legendary_monsters:warped_fungussus"));
        assert_eq!(SOURCE_SHIELD_DISABLE, 30);
        assert_eq!(HIT_DAMAGE, 15.0);
    }
}
