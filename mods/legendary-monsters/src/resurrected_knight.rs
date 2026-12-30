//! Collapsed Kingdom knight wake, pursuit, Beheaded uppercut, damage gates and idle lifecycle in 2.2.4.
//! The two knights have separate save identities. Their eggs remain disabled.
mod uppercut;
pub(crate) use uppercut::require;

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    mob_ai::{Goal, goal_control, goal_phase},
    mobs,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, arena, haunted_guard, knight_settings, mini_boss};

pub const ID: &str = "legendary_monsters:resurrected_knight";
pub const BEHEADED_ID: &str = "legendary_monsters:beheaded_knight";

#[derive(Clone, Copy)]
struct Knight {
    id: &'static str,
    marker: &'static [u8; 4],
    death_ticks: u8,
    goals: [u64; 4],
}

const KNIGHTS: [Knight; 2] = [
    Knight {
        id: ID,
        marker: b"LMR\x01",
        death_ticks: 100,
        goals: [0x4c4d_9b01, 0x4c4d_9b02, 0x4c4d_9b03, 0x4c4d_9b04],
    },
    Knight {
        id: BEHEADED_ID,
        marker: b"LMB\x01",
        death_ticks: 60,
        goals: [0x4c4d_9c01, 0x4c4d_9c02, 0x4c4d_9c03, 0x4c4d_9c04],
    },
];

fn knight(id: &str) -> Option<Knight> {
    KNIGHTS.into_iter().find(|knight| knight.id == id)
}

fn goal_owner(key: u64) -> Option<(Knight, usize)> {
    KNIGHTS.into_iter().find_map(|knight| {
        knight
            .goals
            .into_iter()
            .position(|k| k == key)
            .map(|index| (knight, index))
    })
}

// Both exact release IAttackGoal constructors use 45 ticks and <10 blocks.
// Resurrected runs 9 → 10 → 0; Beheaded runs 8 → 9 → 0. Their NBT
// stores either sleeping frame as a boolean, not the transient attack state.
const WAKE_TICKS: i32 = 45;
const WAKE_RANGE: f64 = 10.0;
const FOLLOW_RANGE: f64 = 30.0;
const DAMAGE_CAP: f32 = 21.0;
const HOME: &str = "legendary_monsters:knight_home";
static STATES: arena::Runtime<Runtime> = arena::Runtime::new();

#[derive(Default)]
struct Runtime {
    targeting: arena::TargetState,
    partner: Option<[u8; 16]>,
    wake_started: Option<i32>,
    uppercut: Option<u8>,
    repath_at: u64,
    healing: mini_boss::IdleHealing,
    home: Option<[f64; 3]>,
    returning: mini_boss::HomeReturn,
}

#[derive(Debug, Default, PartialEq)]
struct Saved {
    asleep: bool,
    texture_variant: i32,
}

impl Saved {
    fn from_structure(nbt: &[u8]) -> Option<Self> {
        let fields = fastnbt::from_bytes::<HashMap<String, Value>>(nbt).ok()?;
        Some(Self {
            asleep: fields.get("is_Sleep") == Some(&Value::Byte(1)),
            texture_variant: match fields.get("texture_variant") {
                Some(Value::Int(value)) => *value,
                _ => 0,
            },
        })
    }

    fn encode(&self, knight: Knight) -> [u8; 9] {
        let mut bytes = [0; 9];
        bytes[..4].copy_from_slice(knight.marker);
        bytes[4] = u8::from(self.asleep);
        bytes[5..].copy_from_slice(&self.texture_variant.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8], knight: Knight) -> Option<Self> {
        if bytes.len() != 9 || !bytes.starts_with(knight.marker) || bytes[4] > 1 {
            return None;
        }
        Some(Self {
            asleep: bytes[4] != 0,
            texture_variant: i32::from_le_bytes(bytes[5..].try_into().ok()?),
        })
    }
}

fn saved(mob: Entity<'_>, knight: Knight) -> Option<Saved> {
    let bytes = MOBS.get()?.state(mob)?;
    if bytes.is_empty() {
        return Some(Saved::default());
    }
    Saved::decode(&bytes, knight)
}

fn asleep(mob: Entity<'_>, knight: Knight) -> bool {
    saved(mob, knight).is_some_and(|state| state.asleep)
}

fn show(knight: Knight, world: World<'_>, mob: Entity<'_>, action: Option<&str>) {
    let state = saved(mob, knight);
    let pose = action.unwrap_or_else(|| {
        if state.as_ref().is_some_and(|s| s.asleep) {
            "sleep"
        } else {
            "idle"
        }
    });
    let variant = match state.map(|s| s.texture_variant) {
        Some(2) => "2",
        Some(3) => "3",
        _ => "",
    };
    arena::show(world, mob, pose, variant);
}

pub(crate) fn beheaded_asleep(mob: Entity<'_>) -> bool {
    asleep(mob, KNIGHTS[1])
}

pub(crate) fn spawned_from_structure(kind: &str, mob: Entity<'_>, nbt: &[u8]) {
    if let (Some(mobs), Some(knight), Some(state)) =
        (MOBS.get(), knight(kind), Saved::from_structure(nbt))
    {
        mobs.set_state(mob, &state.encode(knight));
        if let Some(view) = mob.view() {
            // The four actual Collapsed Kingdom Knight template records have
            // no entity-owned posX/Y/Z; their placed block is the release home.
            let _ = mini_boss::record_home(mob, view.position, HOME);
        }
    }
}

fn wake_finished(started: i32, now: i32) -> bool {
    now.saturating_sub(started) >= WAKE_TICKS
}

fn in_wake_range(distance_squared: f64) -> bool {
    (0.0..WAKE_RANGE.powi(2)).contains(&distance_squared)
}

fn ready_to_wake(knight: Knight, world: World<'_>, mob: Entity<'_>) -> bool {
    if !asleep(mob, knight) {
        return false;
    }
    let (Some(view), Some((_, at))) = (mob.view(), haunted_guard::target(world, mob)) else {
        return false;
    };
    in_wake_range(arena::distance_squared(view.position, at))
}

fn wake(knight: Knight, phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => ready_to_wake(knight, world, mob),
        goal_phase::CONTINUE => {
            let started = STATES.with(mob, |state| state.wake_started).flatten();
            started
                .zip(mob.age())
                .is_some_and(|(start, now)| !wake_finished(start, now))
        }
        goal_phase::START => {
            STATES.with(mob, |state| state.wake_started = mob.age());
            show(knight, world, mob, Some("awaken"));
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            arena::hold(mob);
            false
        }
        goal_phase::STOP => {
            let started = STATES
                .with(mob, |state| state.wake_started.take())
                .flatten();
            // The release persists both sleep and wake windup as sleeping. A reload
            // starts the wake goal anew rather than preserving its attack frame.
            if started
                .zip(mob.age())
                .is_some_and(|(start, now)| wake_finished(start, now))
                && let (Some(mobs), Some(mut state)) = (MOBS.get(), saved(mob, knight))
            {
                state.asleep = false;
                mobs.set_state(mob, &state.encode(knight));
            }
            show(knight, world, mob, None);
            false
        }
        _ => false,
    }
}

// detectDuoFight(10) reads the previous Beheaded Knight before assigning the
// next one in the inflated box. The first encounter only establishes the link.
// With no candidates, keep the copied armor and the transient link unchanged.
fn duo_source(
    partner: &mut Option<[u8; 16]>,
    nearby: impl Iterator<Item = [u8; 16]>,
) -> Option<[u8; 16]> {
    nearby.fold(None, |_, next| partner.replace(next))
}

fn sync_armor(world: World<'_>, mob: Entity<'_>, partner: &mut Option<[u8; 16]>, waking: bool) {
    let (Some(entities), Some(mobs), Some(body)) = (ENTITIES.get(), MOBS.get(), mob.body()) else {
        return;
    };
    let candidates = entities.entities_matching(
        world,
        body.min.map(|v| v - 10.0),
        body.max.map(|v| v + 10.0),
        mob.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING,
    );
    let nearby = candidates.into_iter().filter_map(|id| {
        entities.with_entity(world, id, |other| {
            if mobs.kind(other) == Some(BEHEADED_ID) {
                mobs.uuid(other)
            } else {
                None
            }
        })?
    });
    let Some(source) = duo_source(partner, nearby) else {
        return;
    };
    let Some(variant) = mobs.by_uuid(world, &source).and_then(|id| {
        entities.with_entity(world, id, |other| {
            if mobs.kind(other) != Some(BEHEADED_ID) {
                return None;
            }
            Some(saved(other, KNIGHTS[1])?.texture_variant)
        })?
    }) else {
        return;
    };
    if let Some(mut state) = saved(mob, KNIGHTS[0])
        && state.texture_variant != variant
    {
        state.texture_variant = variant;
        if mobs.set_state(mob, &state.encode(KNIGHTS[0])) {
            show(KNIGHTS[0], world, mob, waking.then_some("awaken"));
        }
    }
}

fn update_lifecycle(knight: Knight, world: World<'_>, mob: Entity<'_>) {
    let (Some(age), Some(mobs)) = (mob.age(), MOBS.get()) else {
        return;
    };
    // The release samples its current target before choosing a new one.
    let engaged = MOB_AI.get().and_then(|ai| ai.target(mob)).is_some();
    let awake = !asleep(mob, knight);
    let Some((cached, mut partner, waking)) =
        STATES.with(mob, |s| (s.home, s.partner, s.wake_started.is_some()))
    else {
        return;
    };
    if knight.id == ID {
        sync_armor(world, mob, &mut partner, waking);
    }
    let view = mob.view();
    let home = cached.or_else(|| mini_boss::record_home(mob, view.as_ref()?.position, HOME));
    let Some((heal, return_to_home)) = STATES.with(mob, |s| {
        s.home = home;
        s.partner = partner;
        let idle = awake && s.uppercut.is_none();
        let heal = knight_settings::tick(&mut s.healing, age, engaged, idle);
        let away = home
            .zip(view.as_ref())
            .is_some_and(|(home, view)| mini_boss::outside_home_range(view.position, home));
        (heal, s.returning.tick(engaged, away))
    }) else {
        return;
    };
    // Healing uses the startup choice; home return retains the generated default.
    if heal {
        mobs.heal(mob, mini_boss::IDLE_HEAL_AMOUNT);
    }
    if crate::release_settings::CAN_BOSSES_TELEPORT_BACK_TO_SPAWN
        && return_to_home
        && let (Some(home), Some(view)) = (home, view)
    {
        mini_boss::travel_home(world, mob, home, view.yaw, view.pitch);
    }
}

fn admitted(
    sleeping: bool,
    kind: &str,
    amount: f32,
    bypass: bool,
    height_delta: Option<f64>,
) -> Option<f32> {
    if sleeping
        || matches!(kind, "minecraft:fall" | "minecraft:in_wall")
        || height_delta.is_some_and(|delta| delta.abs() >= 4.0)
    {
        return None;
    }
    // IAnimatedMiniBoss's reduction factor is 1 for this species.
    Some(if bypass {
        amount
    } else {
        amount.min(DAMAGE_CAP)
    })
}

pub(crate) fn damage_allowed(
    species: &str,
    world: World<'_>,
    mob: Entity<'_>,
    kind: &str,
    amount: f32,
) -> bool {
    let Some(knight) = knight(species) else {
        return true;
    };
    // Both capped and bypass hits reach IAnimatedMonster.hurt's vehicle check.
    if MOBS
        .get()
        .is_some_and(|mobs| !mobs.passengers(mob).is_empty())
    {
        return false;
    }
    let delta =
        haunted_guard::target(world, mob).and_then(|(_, at)| Some(at[1] - mob.view()?.position[1]));
    apply_admitted_damage(
        admitted(
            asleep(mob, knight),
            kind,
            amount,
            mini_boss::bypasses_invulnerability(kind),
            delta,
        ),
        amount,
        |hit| mob.set_incoming_damage(hit),
    )
}

fn apply_admitted_damage(
    admitted: Option<f32>,
    original: f32,
    mut set_damage: impl FnMut(f32) -> Option<bool>,
) -> bool {
    admitted.is_some_and(|hit| hit == original || set_damage(hit) == Some(true))
}

pub fn owns_goal(key: u64) -> bool {
    key == uppercut::KEY || goal_owner(key).is_some()
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if key == uppercut::KEY {
        return uppercut::goal(phase, world, mob);
    }
    let Some((knight, index)) = goal_owner(key) else {
        return false;
    };
    match index {
        0 => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
                show(knight, world, mob, None);
            }
            if phase == goal_phase::TICK {
                update_lifecycle(knight, world, mob);
                if let Some(previous) = STATES.with(mob, |state| state.targeting) {
                    let next = arena::select_target_in_range(
                        world,
                        mob,
                        previous,
                        2,
                        FOLLOW_RANGE,
                        arena::player_and_golem_priority,
                    );
                    STATES.with(mob, |state| state.targeting = next);
                }
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        1 => wake(knight, phase, world, mob),
        2 => {
            if matches!(phase, goal_phase::START | goal_phase::TICK) {
                arena::hold(mob);
            }
            asleep(mob, knight) && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        // IMoveGoal(false, 3.0) runs below wake and sleep. The path delay
        // belongs to the goal and ends with the current session.
        3 => arena::chase(
            phase,
            world,
            mob,
            phase == goal_phase::CAN_START && asleep(mob, knight),
            || {
                STATES
                    .with(mob, |state| state.repath_at)
                    .unwrap_or_default()
            },
            |next| {
                STATES.with(mob, |state| state.repath_at = next);
            },
        ),
        _ => false,
    }
}

fn death(world: World<'_>, mob: Entity<'_>) {
    let Some(knight) = MOBS.get().and_then(|mobs| mobs.kind(mob)).and_then(knight) else {
        return;
    };
    show(knight, world, mob, Some("death"));
    // The two tickDeath overrides remove their carriers at distinct deadlines.
    if let Ok(health) = mobs::require_health() {
        health.set_death_animation_ticks(mob, knight.death_ticks);
    }
}

fn beheaded_tick(world: World<'_>, mob: Entity<'_>) {
    // BeheadedKnightEntity.tick ejects riders even with NoAI. Only grab states
    // 11 and 12 retain them, and neither state is available in this port yet.
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return;
    };
    for rider in mobs.passengers(mob).into_iter().rev() {
        entities.with_entity(world, rider, |passenger| passenger.stop_riding());
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    let body = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
    let structures = mobs::require_structure_mobs().map_err(|_| missing)?;
    mobs::require_lifecycle().map_err(|_| missing)?.configure(
        registry,
        BEHEADED_ID,
        0,
        Some(beheaded_tick),
        None,
    )?;
    for knight in KNIGHTS {
        for (key, priority, controls) in [
            (knight.goals[0], 1, goal_control::TARGET),
            (knight.goals[1], 0, body),
            (knight.goals[2], 1, body),
            (knight.goals[3], 2, goal_control::MOVE | goal_control::LOOK),
        ] {
            ai.add_goal(
                registry,
                &Goal {
                    kind: knight.id,
                    key,
                    priority,
                    controls,
                },
            )?;
        }
        structures.on_load(registry, knight.id, crate::encounters::structure_init)?;
        ai.on_hurt(registry, knight.id, crate::encounters::hurt)?;
        MOBS.get()
            .ok_or(missing)?
            .on_death(registry, knight.id, death)?;
    }
    ai.add_goal(
        registry,
        &Goal {
            kind: BEHEADED_ID,
            key: uppercut::KEY,
            priority: 1,
            controls: body,
        },
    )?;
    EFFECTS.get().ok_or(missing)?.on_effect(
        registry,
        BEHEADED_ID,
        crate::encounters::effect_allowed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_sleep_retains_exact_release_variant_field() {
        let nbt = fastnbt::to_bytes(&HashMap::from([
            ("is_Sleep", Value::Byte(1)),
            ("texture_variant", Value::Int(2)),
            ("TextureVariant", Value::Int(81)),
        ]))
        .unwrap();
        let from_structure = Saved::from_structure(&nbt).unwrap();
        assert_eq!(
            from_structure,
            Saved {
                asleep: true,
                texture_variant: 2
            }
        );
        let [resurrected, beheaded] = KNIGHTS;
        assert_eq!(
            from_structure.encode(resurrected),
            *b"LMR\x01\x01\x02\0\0\0"
        );
        assert_eq!(from_structure.encode(beheaded), *b"LMB\x01\x01\x02\0\0\0");
        for (knight, other) in [(resurrected, beheaded), (beheaded, resurrected)] {
            let sleep = from_structure.encode(knight);
            let mut awake = Saved::decode(&sleep, knight).unwrap();
            awake.asleep = false;
            assert_eq!(Saved::decode(&awake.encode(knight), knight), Some(awake));
            assert!(Saved::decode(&sleep, other).is_none());
            let mut malformed = sleep;
            malformed[4] = 2;
            assert!(Saved::decode(&malformed, knight).is_none());
        }
    }

    #[test]
    fn duo_reads_the_previous_partner_only_when_a_beheaded_knight_is_present() {
        let gold = [2; 16];
        let diamond = [3; 16];
        let mut link = None;
        assert_eq!(duo_source(&mut link, [gold].into_iter()), None);
        assert_eq!(duo_source(&mut link, [gold].into_iter()), Some(gold));
        assert_eq!(duo_source(&mut link, std::iter::empty()), None);
        assert_eq!(duo_source(&mut link, [diamond].into_iter()), Some(gold));
        assert_eq!(duo_source(&mut link, [diamond].into_iter()), Some(diamond));
        assert_eq!(
            duo_source(&mut link, [gold, diamond].into_iter()),
            Some(gold)
        );
        assert_eq!(link, Some(diamond));
    }

    #[test]
    fn goal_keys_are_species_scoped_and_unknown_keys_do_not_route() {
        for knight in KNIGHTS {
            for (index, key) in knight.goals.into_iter().enumerate() {
                let (owner, found) = goal_owner(key).unwrap();
                assert_eq!((owner.id, found), (knight.id, index));
            }
        }
        assert!(!owns_goal(0x4c4d_9c00));
        assert!(knight("minecraft:wither_skeleton").is_none());
    }

    #[test]
    fn death_deadlines_do_not_alias_the_vanilla_carrier_or_each_other() {
        assert_eq!(knight(ID).map(|spec| spec.death_ticks), Some(100));
        assert_eq!(knight(BEHEADED_ID).map(|spec| spec.death_ticks), Some(60));
        assert_eq!(
            knight("minecraft:wither_skeleton").map(|spec| spec.death_ticks),
            None
        );
    }

    #[test]
    fn wake_requires_strict_range_and_forty_five_world_ticks() {
        assert!(in_wake_range(99.9));
        assert!(!in_wake_range(100.));
        assert!(!in_wake_range(f64::NAN));
        assert!(!wake_finished(1_000, 1_044));
        assert!(wake_finished(1_000, 1_045));
        assert!(!wake_finished(1_000, 999));
    }

    #[test]
    fn capped_knight_damage_requires_a_confirmed_host_rewrite() {
        for (reply, applied) in [(Some(true), true), (Some(false), false), (None, false)] {
            let mut written = Vec::new();
            let capped = admitted(false, "minecraft:generic", 44.0, false, Some(3.0));
            assert_eq!(
                apply_admitted_damage(capped, 44.0, |hit| {
                    written.push(hit);
                    reply
                }),
                applied
            );
            assert_eq!(written, [21.0]);
        }

        let blocked = admitted(false, "minecraft:generic", 44.0, false, Some(4.0));
        assert!(!apply_admitted_damage(blocked, 44.0, |_| {
            panic!("blocked hit was rewritten")
        }));
        let bypass = admitted(false, "minecraft:out_of_world", 44.0, true, None);
        assert!(apply_admitted_damage(bypass, 44.0, |_| {
            panic!("unchanged hit was rewritten")
        }));
    }

    #[test]
    fn sleep_refuses_bypass_and_waking_only_caps_the_ordinary_hit() {
        assert_eq!(
            admitted(true, "minecraft:out_of_world", 44.0, true, None),
            None
        );
        assert_eq!(
            admitted(false, "minecraft:out_of_world", 44.0, true, None),
            Some(44.0)
        );
        assert_eq!(
            admitted(false, "minecraft:generic", 44.0, false, Some(4.0)),
            None
        );
        assert_eq!(
            admitted(false, "minecraft:generic", 44.0, false, Some(-4.0)),
            None
        );
        assert_eq!(
            admitted(false, "minecraft:generic", 44.0, false, Some(3.99)),
            Some(21.0)
        );
        assert_eq!(
            admitted(false, "minecraft:magic", 12.0, false, None),
            Some(12.0)
        );
        for kind in ["minecraft:fall", "minecraft:in_wall"] {
            assert_eq!(admitted(false, kind, 12.0, false, None), None);
        }
    }
}
