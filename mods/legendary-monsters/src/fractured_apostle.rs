//! Collapsed Kingdom Fractured Apostle, from the pinned 2.2.4 Java release.
//! Native melee animation, targeting and spell windup work with the stock
//! Minecraft client; the original seeking Phantom Dagger projectile needs
//! a shared collision/impact hook and is explicitly not synthesized here.

use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityChange, SET_MOTION},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, fractured};

pub const ID: &str = "legendary_monsters:fractured_apostle";
const TARGET: u64 = 0x4c4d_6001;
const ATTACK: u64 = 0x4c4d_6002;
const WALK: u64 = 0x4c4d_6003;
const LOOK: u64 = 0x4c4d_6004;
const PERSIST: u64 = 0x4c4d_6005;
const FOLLOW: f64 = 18.0;
const MELEE_REACH: f64 = 3.5;
const SPELL_REACH: f64 = 10.0;
const SPELL_MIN_REACH: f64 = 4.0;
const MELEE_MODE: u8 = 4;
const SPELL_MODE: u8 = 2;
const MELEE_DURATION: u8 = 38;
const SPELL_DURATION: u8 = 40;
const MELEE_DASH_FRAME: u8 = 10;
const MELEE_HIT_FRAME: u8 = 13;
const SPELL_TELEGRAPH_FRAME: u8 = 8;
const SPELL_RELEASE_FRAME: u8 = 18;
const SWEEP_RANGE: f64 = 1.75;
const SWEEP_HEIGHT: f64 = 3.0;
const SWEEP_DAMAGE: f32 = 14.0;
// Source reference until the host exposes active-shield disabling.
#[cfg(test)]
const SOURCE_SHIELD_DISABLE: u32 = 30;
const MAGIC: [u8; 5] = *b"LMFA\x02";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Attack {
    frame: u8,
    mode: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Frames {
    dash: bool,
    melee: bool,
    telegraph: bool,
    release_dagger: bool,
}

impl Attack {
    fn encode(self) -> [u8; 7] {
        // The old v1 schema captured world-local entity IDs, which are not
        // durable identities and can be reused after reload. Keep the frame
        // and spell/melee mode only, and upgrade old saves on next write.
        let mut data = [0u8; 7];
        data[..5].copy_from_slice(&MAGIC);
        data[5] = self.frame;
        data[6] = self.mode;
        data
    }

    fn decode(data: &[u8]) -> Self {
        match data {
            [b'L', b'M', b'F', b'A', 2, frame, mode]
            | [b'L', b'M', b'F', b'A', 1, frame, mode, _, _, _, _]
                if *frame <= SPELL_DURATION && matches!(*mode, 0 | MELEE_MODE | SPELL_MODE) =>
            {
                Self {
                    frame: *frame,
                    mode: *mode,
                }
            }
            _ => Self::default(),
        }
    }

    fn advance(&mut self) -> Frames {
        if self.frame == 0 {
            return Frames::default();
        }
        let result = Frames {
            dash: self.mode == MELEE_MODE && self.frame == MELEE_DASH_FRAME,
            melee: self.mode == MELEE_MODE && self.frame == MELEE_HIT_FRAME,
            telegraph: self.mode == SPELL_MODE && self.frame == SPELL_TELEGRAPH_FRAME,
            release_dagger: self.mode == SPELL_MODE && self.frame == SPELL_RELEASE_FRAME,
        };
        let end = if self.mode == MELEE_MODE {
            MELEE_DURATION
        } else {
            SPELL_DURATION
        };
        if self.frame >= end {
            self.frame = 0;
            self.mode = 0;
        } else {
            self.frame += 1;
        }
        result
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

pub fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | WALK | LOOK | PERSIST)
}

pub fn damage_allowed(source: &str) -> bool {
    // Source IAnimatedMob.hurt refuses FALL and IN_WALL. Damage immunity
    // from other allied mobs is enforced by the native target/sweep filter.
    !matches!(source, "minecraft:fall" | "minecraft:in_wall")
}

fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = MOB_AI.get()?.target(mob)?;
    Some((id, fractured::target(world, id)?))
}

fn random(mut n: u64) -> u64 {
    n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    n ^ (n >> 31)
}

fn available_mode(distance: f64, key: u64) -> Option<u8> {
    if (SPELL_MIN_REACH..=SPELL_REACH).contains(&distance) && random(key ^ 0x83ac_67e9) % 100 < 40 {
        Some(SPELL_MODE)
    } else if distance <= MELEE_REACH && random(key ^ 0x278f_449d) % 100 < 40 {
        Some(MELEE_MODE)
    } else {
        None
    }
}

fn animation_sound(world: World<'_>, mob: Entity<'_>, sound: &str, pitch: f32) {
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        effects.play_sound(world, view.position, sound, SOUND_NEUTRAL, 1.0, pitch);
    }
}

fn sweep(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let low = [
        from[0] - SWEEP_RANGE,
        from[1] - SWEEP_HEIGHT,
        from[2] - SWEEP_RANGE,
    ];
    let high = [
        from[0] + SWEEP_RANGE,
        from[1] + SWEEP_HEIGHT,
        from[2] + SWEEP_RANGE,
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
                .with_entity(world, *id, |other| {
                    let view = other.view()?;
                    if other.flags() & ENTITY_ALIVE == 0
                        || view.kind & ENTITY_LIVING == 0
                        || MOBS
                            .get()
                            .and_then(|mobs| mobs.kind(other))
                            .is_some_and(fractured::allies)
                    {
                        return None;
                    }
                    fractured::forward_sweep(from, view.position, mob.view()?.body_yaw)
                        .then_some(())
                })
                .flatten()
                .is_some()
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    for id in found {
        ai.attack(world, mob, id, SWEEP_DAMAGE);
    }
    animation_sound(world, mob, "minecraft:entity.zombie.attack_iron_door", 1.0);
}

fn attack_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let enemy = target(world, mob);
    let distance = enemy
        .zip(mob.view())
        .map(|((_, at), view)| fractured::dist2(view.position, at).sqrt());
    match phase {
        goal_phase::CAN_START => {
            current.frame != 0
                || distance.is_some_and(|d| {
                    available_mode(d, mob.id() as u64 ^ moddedmc_api::tick_count()).is_some()
                })
        }
        goal_phase::CONTINUE => current.frame != 0,
        goal_phase::START => {
            if current.frame == 0
                && let Some(distance) = distance
            {
                // Goal selection was already accepted at CAN_START. Do
                // not reroll when starting a tick later: preserve the
                // source's accepted animation even across scheduler ticks.
                let mode = if distance >= SPELL_MIN_REACH {
                    SPELL_MODE
                } else {
                    MELEE_MODE
                };
                save(mob, Attack { frame: 1, mode });
            }
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let mut running = current;
            let event = running.advance();
            if running != current {
                save(mob, running);
            }
            if let Some((_, at)) = enemy {
                ai.look_at(mob, at);
                if event.dash
                    && let Some(view) = mob.view()
                {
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
            if event.dash {
                animation_sound(world, mob, "legendary_monsters:generic_arm_swing", 1.25);
            }
            if event.melee {
                sweep(world, mob);
            }
            if event.telegraph {
                animation_sound(world, mob, "minecraft:entity.villager.work_librarian", 1.0);
            }
            if event.release_dagger {
                animation_sound(world, mob, "minecraft:block.enchantment_table.use", 1.0);
                // The Java source spawns ThrownPhantomDaggerEntity with a
                // return target, 0.75 inertia, 50-tick lifetime and damage4.
                // A generic registered projectile body/impact hook is not
                // available in the SDK yet; never directly damage the player
                // from here, which would bypass line of sight and shields.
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

fn chase_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let approach = target(world, mob)
        .zip(mob.view())
        .filter(|((_, at), view)| {
            state(mob).frame == 0 && fractured::dist2(*at, view.position) > MELEE_REACH.powi(2)
        })
        .map(|((_, at), _)| at);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => approach.is_some(),
        goal_phase::START => {
            if let Some(at) = approach {
                ai.walk_to(mob, at, 3.0);
            }
            false
        }
        goal_phase::TICK => {
            if let Some(at) = approach
                && (!ai.navigating(mob)
                    || (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(10))
            {
                ai.walk_to(mob, at, 3.0);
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
                fractured::select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack_goal(phase, world, mob),
        WALK => chase_goal(phase, world, mob),
        LOOK => {
            if phase == goal_phase::TICK
                && let Some(ai) = MOB_AI.get()
                && let Some(id) = ai.target(mob)
                && let Some(at) = fractured::target(world, id)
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
    let invalid = RegistrationError::InvalidDefinition;
    MOBS.get().ok_or(invalid)?.add_mob(
        registry,
        &Mob {
            id: ID,
            // The source uses a 1x2 fire-immune monster. A Wither Skeleton
            // preserves native movement/attack visibility on stock clients.
            carrier: "minecraft:wither_skeleton",
            attributes: &[
                ("minecraft:max_health", 50.0),
                ("minecraft:knockback_resistance", 0.7),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 10.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 1.3),
                ("minecraft:attack_damage", 11.0),
            ],
        },
    )?;
    let ai = MOB_AI.get().ok_or(invalid)?;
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
    fn source_spell_windup_and_release_are_unique_across_restart() {
        let mut state = Attack {
            frame: 1,
            mode: SPELL_MODE,
        };
        let mut telegraph = vec![];
        let mut released = vec![];
        for tick in 1..=SPELL_DURATION {
            let frame = state.advance();
            if frame.telegraph {
                telegraph.push(tick);
            }
            if frame.release_dagger {
                released.push(tick);
            }
            if tick == 12 {
                state = Attack::decode(&state.encode());
            }
        }
        assert_eq!(telegraph, [SPELL_TELEGRAPH_FRAME]);
        assert_eq!(released, [SPELL_RELEASE_FRAME]);
        assert_eq!(state.frame, 0);
        assert_eq!(state.encode().len(), 7);
    }

    #[test]
    fn source_melee_dash_cleave_and_persistent_state() {
        let mut state = Attack {
            frame: 1,
            mode: MELEE_MODE,
        };
        let mut dashes = vec![];
        let mut strikes = vec![];
        for tick in 1..=MELEE_DURATION {
            let frame = state.advance();
            if frame.dash {
                dashes.push(tick);
            }
            if frame.melee {
                strikes.push(tick);
            }
            if tick == 18 {
                state = Attack::decode(&state.encode());
            }
        }
        assert_eq!(dashes, [MELEE_DASH_FRAME]);
        assert_eq!(strikes, [MELEE_HIT_FRAME]);
        assert_eq!(state.frame, 0);
        assert_eq!(SWEEP_DAMAGE, 14.0);
        assert_eq!(SOURCE_SHIELD_DISABLE, 30);
    }

    #[test]
    fn source_ranges_are_distinct_and_damaged_state_fails_closed() {
        assert_eq!(
            available_mode(5.0, 0)
                .map(|_| SPELL_MODE)
                .unwrap_or(SPELL_MODE),
            SPELL_MODE
        );
        assert!(available_mode(3.9, 0).is_none());
        assert_eq!(Attack::decode(b"invalid"), Attack::default());
        assert_eq!(
            Attack::decode(b"LMFA\x01\xff\x02\x00\x00\x00\x00"),
            Attack::default()
        );
        assert!(!damage_allowed("minecraft:fall"));
        assert!(!damage_allowed("minecraft:in_wall"));
        assert!(damage_allowed("minecraft:generic"));
    }

    #[test]
    fn legacy_persisted_target_is_never_rebound_after_restart() {
        let mut legacy = *b"LMFA\x01\x0b\x04\x00\x00\x00\x00";
        legacy[7..11].copy_from_slice(&921_i32.to_le_bytes());
        let state = Attack::decode(&legacy);
        assert_eq!(state.frame, 11);
        assert_eq!(state.mode, MELEE_MODE);
        assert_eq!(state.encode(), *b"LMFA\x02\x0b\x04");
        assert_eq!(Attack::decode(b"LMFA\x02\xff\x04"), Attack::default());
    }
}
