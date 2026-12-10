//! Haunted Knight from the pinned 2.2.4 release: the sword and shield
//! encounter's real slash, spin, parry and counterattack state machine.
//! Custom visuals and the stun effect require host/client integration.

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, haunted_guard};
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::{Entity, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};
use std::collections::HashMap;

pub const ID: &str = "legendary_monsters:haunted_knight";
const TARGET: u64 = 0x4c4d_8201;
const ATTACK: u64 = 0x4c4d_8202;
const CHASE: u64 = 0x4c4d_8203;
const WATCH: u64 = 0x4c4d_8204;
const PERSIST: u64 = 0x4c4d_8205;
const LOOK: u64 = 0x4c4d_8206;
const FOLLOW: f64 = 18.0;
const REACH: f64 = 3.0;
const HIT_RADIUS: f64 = 2.5;
const SLASH: u8 = 2;
const SPIN: u8 = 3;
const PARRY_WINDUP: u8 = 4;
const PARRY_FRAME: u8 = 5;
const PARRY_FAIL: u8 = 7;
const PARRY_SUCCESS: u8 = 8;
const MAGIC: [u8; 5] = *b"LMHK\x02";
const HOSTILE_SOUND: u8 = 5;
const STUN_EFFECT: &str = "legendary_monsters:stun";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Combat {
    mode: u8,
    frame: u8,
    variant: u8,
    initialized: bool,
    repath: u8,
}

fn duration(mode: u8) -> u8 {
    match mode {
        SLASH => 39,
        SPIN => 65,
        PARRY_WINDUP => 8,
        // IStateGoal uses attackTicks <= attackfinaltick, so states 5, 7 and
        // 8 remain active for max+1 entity ticks. IAttackGoal uses < max.
        PARRY_FRAME => 26,
        PARRY_FAIL => 12,
        PARRY_SUCCESS => 28,
        _ => 0,
    }
}

fn look_until(mode: u8) -> u8 {
    match mode {
        SLASH => 20,
        SPIN => 40,
        PARRY_WINDUP => 8,
        PARRY_FRAME => 25,
        PARRY_FAIL => 11,
        PARRY_SUCCESS => 27,
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Frame {
    dash: bool,
    hit: bool,
    arc: f64,
    damage: f32,
    collateral: usize,
    stun: bool,
}

impl Combat {
    fn encode(self) -> [u8; 10] {
        let mut out = [0; 10];
        out[..5].copy_from_slice(&MAGIC);
        out[5..].copy_from_slice(&[
            self.mode,
            self.frame,
            self.variant,
            u8::from(self.initialized),
            self.repath,
        ]);
        out
    }

    fn decode(bytes: &[u8]) -> Self {
        match bytes {
            [b'L', b'M', b'H', b'K', 1, mode, frame, variant, 1]
                if (*mode == 0 || duration(*mode) > 0)
                    && *frame <= duration(*mode)
                    && *variant <= 3 =>
            {
                Self {
                    mode: *mode,
                    frame: *frame,
                    variant: *variant,
                    initialized: true,
                    repath: 0,
                }
            }
            [b'L', b'M', b'H', b'K', 2, mode, frame, variant, 1, repath]
                if (*mode == 0 || duration(*mode) > 0)
                    && *frame <= duration(*mode)
                    && *variant <= 3
                    && *repath <= 10 =>
            {
                Self {
                    mode: *mode,
                    frame: *frame,
                    variant: *variant,
                    initialized: true,
                    repath: *repath,
                }
            }
            _ => Self::default(),
        }
    }

    fn start(&mut self, mode: u8) {
        self.mode = mode;
        self.frame = 0;
        self.repath = 0;
    }

    // The original hurt() blocks all damage during the slash's first
    // thirteen frames and consumes a parry exactly once, regardless of
    // damage type. A successful parry immediately enters state 8.
    fn reject_damage(&mut self) -> bool {
        if self.mode == SLASH && self.frame <= 13 {
            return true;
        }
        if (self.mode == PARRY_WINDUP && self.frame > 5) || self.mode == PARRY_FRAME {
            self.start(PARRY_SUCCESS);
            return true;
        }
        false
    }

    fn tick(&mut self) -> Frame {
        if self.mode == 0 {
            return Frame::default();
        }
        if self.frame >= duration(self.mode) {
            // GoalSelector stops one goal and starts the next in the same
            // selector pass, then ticks the new goal immediately. Model that
            // transition frame here so parry-frame/fail states are not one
            // server tick shorter than the released Java goals.
            match self.mode {
                PARRY_WINDUP => self.start_with_frame(PARRY_FRAME, 1),
                PARRY_FRAME => self.start_with_frame(PARRY_FAIL, 1),
                _ => self.start(0),
            }
            return Frame::default();
        }
        self.frame += 1;
        let frame = self.frame;
        let mut event = Frame::default();
        match self.mode {
            SLASH => {
                event.dash = frame == 12;
                event.hit = frame == 15;
            }
            SPIN => {
                event.dash = matches!(frame, 11 | 33);
                event.hit = matches!(frame, 14 | 36);
            }
            PARRY_SUCCESS => {
                event.dash = frame == 5;
                event.hit = frame == 8;
            }
            _ => {}
        }
        if event.hit {
            let counter = self.mode == PARRY_SUCCESS;
            event.arc = if counter { 180.0 } else { 100.0 };
            event.damage = if counter { 13.0 } else { 8.0 };
            event.collateral = if counter { 4 } else { 1 };
            event.stun = counter;
        }
        event
    }

    fn start_with_frame(&mut self, mode: u8, frame: u8) {
        self.mode = mode;
        self.frame = frame;
        self.repath = 0;
    }
}

fn mix(x: u64) -> u64 {
    haunted_guard::mix(x)
}

fn next_repath_delay(seed: u64, tick: u64) -> u8 {
    4 + (mix(seed ^ tick) % 7) as u8
}

fn choose_attack(seed: u64) -> Option<u8> {
    // Three separate source canUse() rolls in registration order.
    if mix(seed) % 100 < 28 {
        Some(SLASH)
    } else if mix(seed ^ 0x99fa_c245_d6e8_567b) % 100 < 28 {
        Some(SPIN)
    } else if mix(seed ^ 0xbe9a_03c2_d77f_03d1) % 100 < 33 {
        Some(PARRY_WINDUP)
    } else {
        None
    }
}

fn seed(mob: Entity<'_>) -> u64 {
    let id = MOBS.get().and_then(|m| m.uuid(mob)).unwrap_or_default();
    u64::from_le_bytes(id[..8].try_into().unwrap_or_default())
        ^ u64::from_le_bytes(id[8..].try_into().unwrap_or_default())
}

fn state(mob: Entity<'_>) -> Combat {
    let mut result = MOBS
        .get()
        .and_then(|m| m.state(mob))
        .map_or_else(Combat::default, |bytes| Combat::decode(&bytes));
    if !result.initialized {
        result.variant = (mix(seed(mob)) % 3) as u8;
        result.initialized = true;
    }
    result
}

fn save(mob: Entity<'_>, state: Combat) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_state(mob, &state.encode());
    }
}

pub(crate) fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    let Ok(fields) = fastnbt::from_bytes::<HashMap<String, Value>>(nbt) else {
        return;
    };
    if let Some(Value::String(id)) = fields.get("id")
        && id != ID
    {
        return;
    }
    let variant = match fields.get("texture") {
        Some(Value::Int(v)) if (0..=3).contains(v) => *v as u8,
        Some(Value::Byte(v)) if (0..=3).contains(v) => *v as u8,
        _ => return,
    };
    let mut next = state(mob);
    next.variant = variant;
    save(mob, next);
}

pub fn damage_allowed(world: World<'_>, mob: Entity<'_>) -> bool {
    let mut combat = state(mob);
    let before = combat;
    if combat.reject_damage() {
        if combat != before {
            save(mob, combat);
        }
        if let (Some(view), Some(effects)) = (mob.view(), EFFECTS.get()) {
            effects.play_sound(
                world,
                view.position,
                "minecraft:item.shield.block",
                HOSTILE_SOUND,
                1.0,
                1.0,
            );
        }
        return false;
    }
    // IAnimatedMonster.hurt prevents damage while carrying passengers.
    MOBS.get()
        .is_none_or(|mobs| mobs.passengers(mob).is_empty())
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    crate::fractured::dist2(a, b)
}

fn select_target(world: World<'_>, mob: Entity<'_>) {
    // Haunted Guard and Haunted Knight use the same released target priorities:
    // Player(1), HurtBy/IronGolem(2), SnowGolem(4).
    haunted_guard::select_target(world, mob);
}

fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    haunted_guard::target(world, mob)
}

fn face(mob: Entity<'_>, at: [f64; 3]) {
    let Some(view) = mob.view() else { return };
    if let Some(ai) = MOB_AI.get() {
        ai.look_at(mob, at);
    }
    let desired = ((at[2] - view.position[2])
        .atan2(at[0] - view.position[0])
        .to_degrees()
        - 90.0) as f32;
    let change = (desired - view.body_yaw + 180.0).rem_euclid(360.0) - 180.0;
    let yaw = view.body_yaw + change.clamp(-30.0, 30.0);
    mob.change(&EntityChange {
        mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
        yaw,
        head_yaw: yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}

fn in_sweep(origin: [f64; 3], to: [f64; 3], half_width: f64, yaw: f32, arc: f64) -> bool {
    let dx = to[0] - origin[0];
    let dz = to[2] - origin[2];
    if dx * dx + dz * dz > HIT_RADIUS * HIT_RADIUS
        || to[1] < origin[1] - 3.0
        || to[1] > origin[1] + 3.0
        || dist2(origin, to) > (HIT_RADIUS + half_width).powi(2)
    {
        return false;
    }
    let angle =
        (dz.atan2(dx).to_degrees() - 90.0 - f64::from(yaw) + 180.0).rem_euclid(360.0) - 180.0;
    angle.abs() <= arc / 2.0
}

fn victims(selected: Option<i32>, mut valid: Vec<i32>, limit: usize) -> Vec<i32> {
    valid.sort_unstable();
    valid.dedup();
    let mut result = Vec::new();
    if let Some(id) = selected
        && valid.contains(&id)
    {
        result.push(id);
    }
    result.extend(
        valid
            .into_iter()
            .filter(|id| Some(*id) != selected)
            .take(limit),
    );
    result
}

fn slash(world: World<'_>, mob: Entity<'_>, event: Frame) {
    let (Some(ai), Some(entities), Some(view), Some(body)) =
        (MOB_AI.get(), ENTITIES.get(), mob.view(), mob.body())
    else {
        return;
    };
    let low = [
        body.min[0] - HIT_RADIUS,
        body.min[1] - 3.0,
        body.min[2] - HIT_RADIUS,
    ];
    let high = [
        body.max[0] + HIT_RADIUS,
        body.max[1] + 3.0,
        body.max[2] + HIT_RADIUS,
    ];
    let valid = entities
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
                    let Some(at) = haunted_guard::area_attack_target(entity) else {
                        return false;
                    };
                    let width = entity.body().map_or(0.0, |b| (b.max[0] - b.min[0]) / 2.0);
                    in_sweep(view.position, at, width, view.body_yaw, event.arc)
                })
                .unwrap_or(false)
        })
        .collect();
    for id in victims(ai.target(mob), valid, event.collateral) {
        if ai.attack(world, mob, id, event.damage) && event.stun {
            // The exact effect ID and duration are retained; the host must
            // register the original custom effect before it can be applied.
            entities.with_entity(world, id, |entity| {
                entity.add_effect(STUN_EFFECT, 15, 0, false, true)
            });
        }
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let enemy = target(world, mob);
    let close = enemy
        .zip(mob.view())
        .is_some_and(|((_, at), view)| dist2(view.position, at) < REACH * REACH);
    let choice = || choose_attack(seed(mob) ^ moddedmc_api::tick_count());
    match phase {
        goal_phase::CAN_START => current.mode != 0 || (close && choice().is_some()),
        goal_phase::CONTINUE => current.mode != 0,
        goal_phase::START => {
            if current.mode == 0
                && close
                && let Some(mode) = choice()
            {
                let mut next = current;
                next.start(mode);
                save(mob, next);
            }
            ai.stop(mob);
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            if current.mode == 0 {
                return false;
            }
            ai.stop(mob);
            let mut next = current;
            let event = next.tick();
            let should_face = current.frame < look_until(current.mode)
                || (next.mode != current.mode
                    && next.mode != 0
                    && next.frame < look_until(next.mode));
            if should_face && let Some((_, at)) = enemy {
                face(mob, at);
            }
            // Persist the consumed frame before triggering external damage;
            // a restart cannot repeat a completed strike.
            save(mob, next);
            if event.dash
                && let (Some((_, at)), Some(view)) = (enemy, mob.view())
            {
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [
                        (at[0] - view.position[0]) * 0.25,
                        0.0,
                        (at[2] - view.position[2]) * 0.25,
                    ],
                    ..Default::default()
                });
            }
            if event.hit {
                slash(world, mob, event);
            }
            false
        }
        _ => false,
    }
}

fn chase(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let enemy = target(world, mob);
    let current = state(mob);
    let idle = current.mode == 0;
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => idle && enemy.is_some(),
        goal_phase::START | goal_phase::TICK => {
            if let (Some((_, at)), Some(_)) = (enemy, mob.view()) {
                ai.look_at(mob, at);
                let mut next = current;
                if !ai.navigating(mob) || next.repath == 0 {
                    ai.walk_to(mob, at, 3.0);
                    next.repath = next_repath_delay(seed(mob), moddedmc_api::tick_count());
                } else {
                    next.repath -= 1;
                }
                if next != current {
                    save(mob, next);
                }
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            if current.repath != 0 {
                let mut next = current;
                next.repath = 0;
                save(mob, next);
            }
            false
        }
        _ => false,
    }
}

pub fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | CHASE | WATCH | PERSIST | LOOK)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                if MOBS
                    .get()
                    .and_then(|m| m.state(mob))
                    .is_none_or(|b| !Combat::decode(&b).initialized)
                {
                    save(mob, state(mob));
                }
                select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        CHASE => chase(phase, world, mob),
        PERSIST => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WATCH => {
            let at = haunted_guard::watch_player(world, mob);
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => {
                    state(mob).mode == 0 && at.is_some()
                }
                goal_phase::TICK => {
                    if let Some(at) = at
                        && let Some(ai) = MOB_AI.get()
                    {
                        ai.look_at(mob, at);
                    }
                    false
                }
                _ => false,
            }
        }
        LOOK => {
            let idle =
                state(mob).mode == 0 && MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none());
            match phase {
                goal_phase::CAN_START => {
                    idle && (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(100)
                }
                goal_phase::CONTINUE => idle && haunted_guard::watch_player(world, mob).is_none(),
                goal_phase::TICK => {
                    if let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) {
                        let theta = (mix(seed(mob) ^ (moddedmc_api::tick_count() / 40)) % 360)
                            as f64
                            * std::f64::consts::PI
                            / 180.0;
                        ai.look_at(
                            mob,
                            [
                                view.position[0] + theta.cos() * 3.0,
                                view.position[1] + 0.5,
                                view.position[2] + theta.sin() * 3.0,
                            ],
                        );
                    }
                    false
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn variant_bonus(variant: u8, seed: u64) -> (&'static str, u8) {
    let (id, min, upper) = match variant {
        1 => ("minecraft:gold_ingot", 1, 6),
        2 => ("minecraft:diamond", -1, 2),
        _ => ("minecraft:iron_ingot", 1, 5),
    };
    let mut count = 0;
    loop {
        let draw = min
            + (mix(seed ^ (count as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
                % (upper - min) as u64) as i32;
        if i32::from(count) > draw {
            break;
        }
        count += 1;
    }
    (id, count)
}

fn death(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let Ok(stacks) = moddedmc_api::stacks::require() else {
        return;
    };
    let (id, count) = variant_bonus(state(mob).variant, seed(mob) ^ moddedmc_api::tick_count());
    // The shared callback currently does not expose doMobLoot. The
    // source variant count is exact; the host's gamerule gate is outstanding.
    for i in 0..count {
        let item = Value::Compound(HashMap::from([
            ("id".to_owned(), Value::String(id.to_owned())),
            ("count".to_owned(), Value::Int(1)),
        ]));
        if let Ok(bytes) = fastnbt::to_bytes(&item) {
            let spread = f64::from(i) * 0.04;
            stacks.spawn(
                world,
                view.position,
                [spread - 0.12, 0.15, 0.12 - spread],
                &bytes,
            );
        }
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = MOBS.get().ok_or(missing)?;
    mobs.add_mob(
        registry,
        &Mob {
            id: ID,
            carrier: "minecraft:wither_skeleton",
            attributes: &[
                ("minecraft:max_health", 50.0),
                ("minecraft:knockback_resistance", 0.7),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 5.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 0.7),
                ("minecraft:attack_damage", 11.0),
            ],
        },
    )?;
    mobs.on_death(registry, ID, death)?;
    if let Ok(structures) = moddedmc_api::mobs::require_structure_mobs() {
        structures.on_load(registry, ID, crate::encounters::structure_init)?;
    }
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.replace_goals(registry, ID)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (CHASE, 2, goal_control::MOVE),
        (WATCH, 2, goal_control::LOOK),
        (PERSIST, 0, 0),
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
    fn exact_source_frames_survive_reload() {
        for (mode, frames, dashes, hits) in [
            (SLASH, 39, vec![12], vec![15]),
            (SPIN, 65, vec![11, 33], vec![14, 36]),
            (PARRY_SUCCESS, 28, vec![5], vec![8]),
        ] {
            let mut c = Combat {
                initialized: true,
                ..Default::default()
            };
            c.start(mode);
            let mut got_dash = Vec::new();
            let mut got_hit = Vec::new();
            for t in 1..=frames {
                let e = c.tick();
                if e.dash {
                    got_dash.push(t);
                }
                if e.hit {
                    got_hit.push(t);
                }
                c = Combat::decode(&c.encode());
            }
            assert_eq!(got_dash, dashes);
            assert_eq!(got_hit, hits);
            assert_eq!(c.mode, mode);
            c.tick();
            assert_eq!(c.mode, 0);
        }
    }
    #[test]
    fn block_window_and_parry_consumed_once() {
        let mut c = Combat {
            initialized: true,
            ..Default::default()
        };
        c.start(SLASH);
        for _ in 0..13 {
            assert!(c.reject_damage());
            c.tick();
        }
        assert!(c.reject_damage());
        c.tick();
        assert!(!c.reject_damage());
        c.start(PARRY_WINDUP);
        for _ in 0..6 {
            assert!(!c.reject_damage());
            c.tick();
        }
        assert!(c.reject_damage());
        assert_eq!(c.mode, PARRY_SUCCESS);
        assert!(!c.reject_damage());
        c = Combat::decode(&c.encode());
        assert_eq!(c.mode, PARRY_SUCCESS);
        for _ in 0..7 {
            assert!(!c.tick().hit);
        }
        let e = c.tick();
        assert!(e.hit && e.stun);
        assert_eq!(e.damage, 13.0);
    }
    #[test]
    fn failed_parry_transitions_and_source_collateral_cap() {
        let mut c = Combat {
            initialized: true,
            ..Default::default()
        };
        c.start(PARRY_WINDUP);
        for _ in 0..8 {
            assert!(!c.tick().hit);
        }
        assert_eq!(c.mode, PARRY_WINDUP);
        assert!(!c.tick().hit);
        assert_eq!(c.mode, PARRY_FRAME);
        for _ in 0..25 {
            assert!(!c.tick().hit);
        }
        assert_eq!(c.frame, 26);
        assert!(!c.tick().hit);
        assert_eq!(c.mode, PARRY_FAIL);
        for _ in 0..11 {
            assert!(!c.tick().hit);
        }
        assert_eq!(c.frame, 12);
        assert!(!c.tick().hit);
        assert_eq!(c.mode, 0);
        assert_eq!(victims(Some(8), vec![1, 2, 2, 3, 8, 9], 1), vec![8, 1]);
        assert_eq!(
            victims(Some(8), vec![1, 2, 2, 3, 8, 9], 4),
            vec![8, 1, 2, 3, 9]
        );
        assert_eq!(victims(Some(10), vec![2, 3], 1), vec![2]);
        assert!(in_sweep([0.0; 3], [0.0, 0.0, 2.0], 0.3, 0.0, 100.0));
        assert!(!in_sweep([0.0; 3], [2.0, 0.0, 0.0], 0.3, 0.0, 100.0));
        assert!(in_sweep([0.0; 3], [2.0, 0.0, 0.0], 0.3, 0.0, 180.0));
        assert!(!in_sweep([0.0; 3], [2.7, 0.0, 0.0], 0.3, 0.0, 180.0));
        assert!(!in_sweep([0.0; 3], [0.0, -3.1, 1.0], 0.3, 0.0, 180.0));
        assert!(!in_sweep([0.0; 3], [0.0, 3.1, 1.0], 0.3, 0.0, 180.0));
    }
    #[test]
    fn variant_bonus_has_source_bounds() {
        for s in 0..1000 {
            assert!((2..=5).contains(&variant_bonus(0, s).1));
            assert!((2..=6).contains(&variant_bonus(1, s).1));
            assert!(variant_bonus(2, s).1 <= 2);
            assert_eq!(variant_bonus(0, s), variant_bonus(3, s));
        }
    }

    #[test]
    fn v1_combat_state_migrates_and_path_refresh_matches_source_delay_range() {
        let legacy = [b'L', b'M', b'H', b'K', 1, SLASH, 15, 2, 1];
        let migrated = Combat::decode(&legacy);
        assert_eq!(migrated.mode, SLASH);
        assert_eq!(migrated.frame, 15);
        assert_eq!(migrated.variant, 2);
        assert_eq!(migrated.repath, 0);
        assert_eq!(Combat::decode(&migrated.encode()), migrated);
        let mut corrupt = migrated;
        corrupt.repath = 11;
        assert_eq!(Combat::decode(&corrupt.encode()), Combat::default());
        for seed in 0..256 {
            for tick in [0, 1, 4, 39, 4096] {
                assert!((4..=10).contains(&next_repath_delay(seed, tick)));
            }
        }
    }
}
