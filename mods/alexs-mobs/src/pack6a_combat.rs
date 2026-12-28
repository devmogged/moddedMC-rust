//! Hammerhead hunting and lobster retaliation from the 1.22.9 entities.
use super::{
    pack6a::{LOBSTER, ORCA, SHARK},
    random,
};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs, stacks, tags,
};

pub(super) const TARGET: u64 = 20;
pub(super) const CIRCLE: u64 = 21;
pub(super) const PINCH: u64 = 22;
pub(super) const ORCA_MELEE: u64 = 16;
const ORCA_SWIM: u64 = 23;
pub(super) const SHARK_AVOID: u64 = 64951;
const ORCA_IDLE_JUMP: u64 = 63090;
const ORCA_SWIM_PLAYER: &str = "alexsmobs:orca_swim_player";

pub fn owns(key: u64) -> bool {
    matches!(
        key,
        TARGET | CIRCLE | PINCH | ORCA_MELEE | ORCA_SWIM | SHARK_AVOID | ORCA_IDLE_JUMP
    )
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (kind, key, priority, controls) in [
        (SHARK, TARGET, 1, goal_control::TARGET),
        (LOBSTER, TARGET, 1, goal_control::TARGET),
        (ORCA, TARGET, 1, goal_control::TARGET),
        (SHARK, CIRCLE, 1, goal_control::MOVE | goal_control::LOOK),
        (SHARK, SHARK_AVOID, 9, goal_control::MOVE),
        (LOBSTER, PINCH, 0, 0),
        (ORCA, ORCA_SWIM, 2, goal_control::MOVE | goal_control::LOOK),
        (
            ORCA,
            ORCA_IDLE_JUMP,
            5,
            goal_control::MOVE | goal_control::JUMP,
        ),
        (ORCA, ORCA_MELEE, 6, goal_control::MOVE | goal_control::LOOK),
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
    Ok(())
}

#[derive(Clone, Copy)]
struct State {
    target: i32,
    uuid: [u8; 16],
    last_hit: i32,
    elapsed: u16,
    limit: u16,
    radius: f32,
    clockwise: bool,
    cooldown: u8,
    jump_cooldown: u16,
    jump_hit: u8,
    jumping: bool,
    jump_in_water: bool,
    block_break_cooldown: u8,
    // Only true on hosts without a usable actor clock or if the cosmetic queue is full.
    pinch_sound_fallback: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            target: -1,
            uuid: [0; 16],
            last_hit: -1,
            elapsed: 0,
            limit: 0,
            radius: 5.0,
            clockwise: false,
            cooldown: 0,
            jump_cooldown: 0,
            jump_hit: 0,
            jumping: false,
            jump_in_water: false,
            block_break_cooldown: 0,
            pinch_sound_fallback: false,
        }
    }
}

impl State {
    fn tick_jump_cooldown(&mut self) {
        self.jump_cooldown = self.jump_cooldown.saturating_sub(1);
    }
    fn read(mobs: mobs::Mobs, mob: Entity<'_>) -> Self {
        let Some(b) = mobs
            .state(mob)
            .filter(|b| matches!(b.len(), 34 | 38 | 39 | 40 | 41))
        else {
            return Self::default();
        };
        let state = Self {
            target: i32::from_le_bytes(b[0..4].try_into().unwrap()),
            uuid: b[4..20].try_into().unwrap(),
            last_hit: i32::from_le_bytes(b[20..24].try_into().unwrap()),
            elapsed: u16::from_le_bytes(b[24..26].try_into().unwrap()),
            limit: u16::from_le_bytes(b[26..28].try_into().unwrap()),
            radius: f32::from_le_bytes(b[28..32].try_into().unwrap()),
            clockwise: b[32] != 0,
            cooldown: b[33],
            jump_cooldown: u16::from_le_bytes([
                b.get(34).copied().unwrap_or(0),
                b.get(39).copied().unwrap_or(0),
            ]),
            jump_hit: b.get(35).copied().unwrap_or(0),
            jumping: b.get(36).copied() == Some(1),
            jump_in_water: b.get(37).copied() == Some(1),
            block_break_cooldown: b.get(38).copied().unwrap_or(0),
            pinch_sound_fallback: b.get(40).copied() == Some(1),
        };
        if !(5.0..=10.0).contains(&state.radius) || state.limit > 439 {
            return Self::default();
        }
        state
    }

    fn save(self, mobs: mobs::Mobs, mob: Entity<'_>) {
        let mut b = [0; 41];
        b[0..4].copy_from_slice(&self.target.to_le_bytes());
        b[4..20].copy_from_slice(&self.uuid);
        b[20..24].copy_from_slice(&self.last_hit.to_le_bytes());
        b[24..26].copy_from_slice(&self.elapsed.to_le_bytes());
        b[26..28].copy_from_slice(&self.limit.to_le_bytes());
        b[28..32].copy_from_slice(&self.radius.to_le_bytes());
        b[32] = u8::from(self.clockwise);
        b[33] = self.cooldown;
        let [lo, hi] = self.jump_cooldown.to_le_bytes();
        b[34] = lo;
        b[35] = self.jump_hit;
        b[36] = u8::from(self.jumping);
        b[37] = u8::from(self.jump_in_water);
        b[38] = self.block_break_cooldown;
        b[39] = hi;
        if self.pinch_sound_fallback {
            b[40] = 1;
            mobs.set_state(mob, &b);
        } else {
            // The normal state remains byte-for-byte compatible with the old 40-byte format.
            mobs.set_state(mob, &b[..40]);
        }
    }

    fn begin_circle(&mut self) {
        self.elapsed = 0;
        self.limit = 360 + random(80) as u16;
        self.radius = 5.0 + random(1 << 24) as f32 / (1 << 24) as f32 * 5.0;
        self.clockwise = random(2) == 0;
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}

pub(super) fn shark_tick(mob: Entity<'_>) {
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native_goal_kind::LOOK_AROUND, 4, 1., "");
    }
}

// EntityHammerheadShark.java:65–75: accelerate, move, then drag and idle sinking.
fn shark_avoid(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(view)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let guardian = super::pack2_items::nearest(world, mob, 8., |e| {
        e.registry_id() == "minecraft:guardian" && e.flags() & entities::ENTITY_ALIVE != 0
    });
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => guardian.is_some(),
        goal_phase::START | goal_phase::TICK => {
            if let Some((_, at)) = guardian {
                let d = distance(view.position, at);
                if d > 0. {
                    ai.walk_to(
                        mob,
                        std::array::from_fn(|i| {
                            view.position[i] + (view.position[i] - at[i]) * 8. / d
                        }),
                        1.,
                    );
                }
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

fn candidate(
    mobs: mobs::Mobs,
    hunter: Entity<'_>,
    target: Entity<'_>,
) -> Option<([u8; 16], [f64; 3])> {
    if target.id() == hunter.id()
        || target.is_attackable() != Some(true)
        || matches!(mobs.game_mode(target), Some(1 | 3))
        || mobs.allied(hunter, target)
    {
        return None;
    }
    Some((mobs.uuid(target)?, target.view()?.position))
}

fn active_target(world: World<'_>, hunter: Entity<'_>, state: State) -> Option<[f64; 3]> {
    let (mobs, entities) = (mobs::require().ok()?, entities::require().ok()?);
    entities
        .with_entity(world, state.target, |target| {
            let (uuid, pos) = candidate(mobs, hunter, target)?;
            (uuid == state.uuid).then_some(pos)
        })
        .flatten()
}

fn orca_prey_priority(
    whale_roll: bool,
    tag_roll: bool,
    kind: Option<&str>,
    age: Option<i32>,
    tagged: bool,
) -> Option<u8> {
    if whale_roll && kind == Some(super::cachalot_whale::KIND) && age.is_some_and(|a| a < 0) {
        Some(0)
    } else if tag_roll && tagged {
        Some(1)
    } else {
        None
    }
}

fn select_target(world: World<'_>, hunter: Entity<'_>, state: &mut State) {
    let (Ok(mobs), Ok(entities), Ok(ai), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        hunter.view(),
    ) else {
        return;
    };
    let range = hunter
        .attribute_value("minecraft:follow_range")
        .unwrap_or(32.0);
    let mut selected = None;
    // HurtByTargetGoal takes precedence and consumes a hit only when its
    // attacker is valid; a stale history entry cannot repeatedly restart it.
    if let Some((id, hit)) = ai.last_hurt_by(hunter)
        && hit != state.last_hit
        && hunter
            .age()
            .is_some_and(|age| age.saturating_sub(hit) <= 100)
        && let Some(Some((uuid, _))) =
            entities.with_entity(world, id, |e| candidate(mobs, hunter, e))
    {
        selected = Some((id, uuid));
        state.last_hit = hit;
    }
    if selected.is_none()
        && active_target(world, hunter, *state)
            .is_some_and(|pos| distance(view.position, pos) <= range)
    {
        return;
    }
    if selected.is_none() && mobs.kind(hunter) == Some(ORCA) {
        let whale_roll = random(25) == 0;
        let tag_roll = random(200) == 0;
        if whale_roll || tag_roll {
            let [x, y, z] = view.position;
            let mut best = (u8::MAX, f64::INFINITY);
            let tags = tags::require().ok();
            for id in entities.entities_matching(
                world,
                [x - range, y - range, z - range],
                [x + range, y + range, z + range],
                hunter.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                let Some(Some((uuid, pos, priority))) = entities.with_entity(world, id, |target| {
                    let kind = mobs.kind(target);
                    let tagged = tag_roll
                        && tags.is_some_and(|tags| {
                            tags.contains(
                                "entity_type",
                                "alexsmobs:orca_targets",
                                kind.unwrap_or_else(|| target.registry_id()),
                            )
                        });
                    let age = if whale_roll && kind == Some(super::cachalot_whale::KIND) {
                        mobs.age(target)
                    } else {
                        None
                    };
                    let priority = orca_prey_priority(whale_roll, tag_roll, kind, age, tagged)?;
                    let (uuid, pos) = candidate(mobs, hunter, target)?;
                    Some((uuid, pos, priority))
                }) else {
                    continue;
                };
                let dist = distance(view.position, pos);
                if dist < range && (priority, dist) < best {
                    best = (priority, dist);
                    selected = Some((id, uuid));
                }
            }
        }
    }
    if selected.is_none() && mobs.kind(hunter) == Some(SHARK) {
        // The four independent NearestAttackableTargetGoal rolls preserve
        // source priority and registration order for simultaneous candidates.
        let rolls = [
            random(50) == 0,
            random(50) == 0,
            random(80) == 0,
            random(70) == 0,
        ];
        if rolls.into_iter().any(|roll| roll) {
            let [x, y, z] = view.position;
            let mut best = (usize::MAX, f64::INFINITY);
            for id in entities.entities_matching(
                world,
                [x - range, y - range, z - range],
                [x + range, y + range, z + range],
                hunter.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                let Some(Some((uuid, pos, priority))) = entities.with_entity(world, id, |target| {
                    let (uuid, pos) = candidate(mobs, hunter, target)?;
                    let kind = mobs.kind(target);
                    let carrier = target.registry_id();
                    let priority = if rolls[0]
                        && mobs.health(target).is_some_and(|(hp, max)| hp <= max / 2.0)
                    {
                        0
                    } else if rolls[1]
                        && kind.is_none()
                        && matches!(carrier, "minecraft:squid" | "minecraft:glow_squid")
                    {
                        1
                    } else if rolls[2] && kind == Some("alexsmobs:mimic_octopus") {
                        2
                    } else if rolls[3]
                        && kind.is_none()
                        && matches!(
                            carrier,
                            "minecraft:cod" | "minecraft:salmon" | "minecraft:tropical_fish"
                        )
                    {
                        3
                    } else {
                        return None;
                    };
                    Some((uuid, pos, priority))
                }) else {
                    continue;
                };
                let dist = distance(view.position, pos);
                if dist <= range
                    && (priority, dist) < best
                    && ai.navigation_reaches(hunter, pos, 1.5) == Some(true)
                {
                    best = (priority, dist);
                    selected = Some((id, uuid));
                }
            }
        }
    }
    if let Some((id, uuid)) = selected {
        if ai.set_target(world, hunter, Some(id)) {
            state.target = id;
            state.uuid = uuid;
            if mobs.kind(hunter) == Some(ORCA) {
                state.elapsed = 0;
                state.limit = 0;
                state.cooldown = 0;
            } else {
                state.begin_circle();
            }
        }
    } else if state.target != -1 {
        if ai.target(hunter) == Some(state.target) {
            ai.set_target(world, hunter, None);
        }
        state.target = -1;
    }
}

fn tooth_drop(world: World<'_>, pos: [f64; 3]) {
    let stack = std::collections::HashMap::from([
        ("id", fastnbt::Value::String("alexsmobs:shark_tooth".into())),
        ("count", fastnbt::Value::Int(1)),
    ]);
    if let (Ok(stacks), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&stack)) {
        stacks.spawn(world, pos, [0.0; 3], &bytes);
    }
}

fn circle(world: World<'_>, shark: Entity<'_>, state: &mut State, target: [f64; 3]) {
    let (Ok(ai), Some(view)) = (mob_ai::require(), shark.view()) else {
        return;
    };
    let dist = distance(view.position, target);
    if state.elapsed >= state.limit {
        ai.look_at(shark, target);
        ai.walk_to(shark, target, 1.5);
        if dist < 2.0 {
            ai.attack(
                world,
                shark,
                state.target,
                shark
                    .attribute_value("minecraft:attack_damage")
                    .unwrap_or(5.0) as f32,
            );
            if random(10) < 3 {
                tooth_drop(world, view.position);
            }
            state.begin_circle();
        }
    } else if dist <= 25.0 {
        state.elapsed += 1;
        let angle =
            0.017_453_292_f32 * f32::from(state.elapsed) * if state.clockwise { -1.0 } else { 1.0 };
        let pos = Pos {
            x: (target[0] + 0.5 + f64::from(state.radius * angle.sin())).floor() as i32,
            y: view.position[1].floor() as i32,
            z: (target[2] + 0.5 + f64::from(state.radius * angle.cos())).floor() as i32,
        };
        if world
            .fluid_id(pos)
            .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
        {
            ai.walk_to(
                shark,
                [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ],
                0.6,
            );
        }
    } else {
        ai.look_at(shark, target);
        ai.walk_to(shark, target, 0.8);
    }
}

fn advance_pinch(cooldown: &mut u8) -> bool {
    *cooldown = cooldown.saturating_sub(1);
    // The attack starts at the end of the Java tick. On the fourth
    // subsequent tick, attackProgress is 3 and ATTACK_TICK is 2.
    *cooldown == 16
}

// EntityLobster raises attackProgress for five ticks and lowers it for five.
// ModelLobster uses those samples as offsets from the authored arms and claws.
fn pinch_progress(cooldown: u8) -> Option<u8> {
    match cooldown {
        15..=20 => Some(20 - cooldown),
        10..=14 => Some(cooldown - 10),
        _ => None,
    }
}

fn pinch_parts(progress: u8) -> [mobs::MobPart<'static>; 4] {
    const JOINTS: [(&str, f32); 4] = [
        ("arm_left", 45.),
        ("arm_right", -45.),
        ("hand_left", -30.),
        ("hand_right", 30.),
    ];
    JOINTS.map(|(name, degrees)| {
        let mut part = mobs::MobPart::new(name);
        part.rotation[1] = degrees.to_radians() * f32::from(progress) / 5.;
        part
    })
}

// A render pulse follows the tracked actor's own tick age, not the goal scheduler.
// Target loss, NoAI, or a late observer must not freeze a pair of pincers mid-gesture.
// Runtime only: no pulse is written to an entity, bucket, or saved world.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ClawPulse {
    uuid: [u8; 16],
    start_age: i32,
    snap_played: bool,
}
impl ClawPulse {
    // An observer can miss a sampling tick; never replay a finished pulse or
    // take ownership of a newer attack by a reused entity ID.
    fn claim_snap(&mut self, expected: Self, elapsed: i32) -> bool {
        if self.uuid != expected.uuid
            || self.start_age != expected.start_age
            || self.snap_played
            || !(4..=10).contains(&elapsed)
        {
            return false;
        }
        self.snap_played = true;
        true
    }
}

type ClawPulseMap = std::collections::BTreeMap<(usize, i32), ClawPulse>;
static CLAW_PULSES: std::sync::Mutex<ClawPulseMap> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn start_pinch_pulse(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Some(age)) = (mobs::require(), mob.age()) else {
        return false;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    let key = (world.id(), mob.id());
    let mut pulses = CLAW_PULSES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Only in-flight ten-tick gestures are tracked. Overflow omits the new
    // cosmetic gesture, not an active gesture's reset or any gameplay effect.
    if pulses.len() >= 4096 && !pulses.contains_key(&key) {
        return false;
    }
    pulses.insert(
        key,
        ClawPulse {
            uuid,
            start_age: age,
            snap_played: false,
        },
    );
    drop(pulses);
    if let Ok(visual) = mobs::require_presentation() {
        visual.set_parts(world, mob, &pinch_parts(0));
    }
    true
}

fn play_pinch_sound(world: World<'_>, mob: Entity<'_>) {
    if let (Ok(effects), Some(view)) = (effects::require(), mob.view()) {
        effects.play_sound(
            world,
            view.position,
            "alexsmobs:lobster_attack",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
}

pub(super) fn tick_pinch_pulses(world: World<'_>) {
    let wid = world.id();
    let pulses: Vec<_> = {
        let state = CLAW_PULSES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.is_empty() {
            return;
        }
        state
            .range((wid, i32::MIN)..=(wid, i32::MAX))
            .map(|(&(w, id), &pulse)| ((w, id), pulse))
            .collect()
    };
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    let visual = mobs::require_presentation().ok();
    for (key, pulse) in pulses {
        let active = entities
            .with_entity(world, key.1, |mob| {
                if mobs.uuid(mob) != Some(pulse.uuid) || mobs.kind(mob) != Some(LOBSTER) {
                    return false;
                }
                let elapsed = mob.age().and_then(|now| now.checked_sub(pulse.start_age));
                if let Some(t @ 0..=10) = elapsed {
                    let progress = pinch_progress(20 - t as u8).unwrap_or(0);
                    if let Some(visual) = visual {
                        visual.set_parts(world, mob, &pinch_parts(progress));
                    }
                    // EntityLobster.tick plays the snap on its fourth actor tick, even
                    // if the AI goal stopped. Mark it consumed before notifying the world.
                    if t >= 4 && !pulse.snap_played {
                        let claimed = {
                            let mut state = CLAW_PULSES
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            state
                                .get_mut(&key)
                                .is_some_and(|current| current.claim_snap(pulse, t))
                        };
                        if claimed {
                            play_pinch_sound(world, mob);
                        }
                    }
                    true
                } else {
                    // Lobster is the sole publisher of per-entity part transforms for this species.
                    if let Some(visual) = visual {
                        visual.set_parts(world, mob, &[]);
                    }
                    false
                }
            })
            .unwrap_or(false);
        if !active {
            let mut state = CLAW_PULSES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.get(&key) == Some(&pulse) {
                state.remove(&key);
            }
        }
    }
}

fn pinch(world: World<'_>, lobster: Entity<'_>, state: &mut State) {
    let strike = advance_pinch(&mut state.cooldown);
    if strike && state.pinch_sound_fallback {
        play_pinch_sound(world, lobster);
        state.pinch_sound_fallback = false;
    }
    let (Ok(ai), Some(view), Some(target)) = (
        mob_ai::require(),
        lobster.view(),
        active_target(world, lobster, *state),
    ) else {
        return;
    };
    let dist = distance(view.position, target);
    if strike && dist < 1.3 {
        ai.attack(world, lobster, state.target, 2.0);
    }
    if state.cooldown == 0 && dist <= 1.0 {
        ai.look_at(lobster, target);
        ai.attack(
            world,
            lobster,
            state.target,
            lobster
                .attribute_value("minecraft:attack_damage")
                .unwrap_or(2.0) as f32,
        );
        state.cooldown = 20;
        state.pinch_sound_fallback = !start_pinch_pulse(world, lobster);
    }
}

// EntityOrca's bite and tail swing inflict damage on animation ticks 4 and 6.
fn block_at(pos: [f64; 3]) -> Pos {
    Pos {
        x: pos[0].floor() as i32,
        y: pos[1].floor() as i32,
        z: pos[2].floor() as i32,
    }
}

fn fluid_empty(world: World<'_>, pos: Pos) -> bool {
    world
        .fluid_id(pos)
        .is_some_and(|id| id == "minecraft:empty")
}

fn jump_direction(yaw: f32) -> (i32, i32) {
    match ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) {
        0 => (0, 1),
        1 => (-1, 0),
        2 => (0, -1),
        _ => (1, 0),
    }
}

fn idle_jump_clear(world: World<'_>, view: entities::EntityView) -> bool {
    let Ok(content) = content::require() else {
        return false;
    };
    let origin = block_at(view.position);
    let (dx, dz) = jump_direction(view.yaw);
    [0, 1, 4, 5, 6, 7, 10].into_iter().all(|step| {
        let pos = Pos {
            x: origin.x + dx * step,
            z: origin.z + dz * step,
            ..origin
        };
        let mut blocks = [0; 2];
        world
            .fluid_id(pos)
            .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
            && world
                .collision_shape(pos)
                .is_some_and(|shape| shape.is_empty())
            && world.read(
                &[
                    Pos {
                        y: pos.y + 1,
                        ..pos
                    },
                    Pos {
                        y: pos.y + 2,
                        ..pos
                    },
                ],
                &mut blocks,
            )
            && blocks.into_iter().all(|state| {
                content.describe_state(state).is_some_and(|id| {
                    matches!(
                        id.as_str(),
                        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                    )
                })
            })
    })
}

fn jump_continues(cooldown: u16, view: entities::EntityView, in_water: bool) -> bool {
    cooldown > 0
        && !view.on_ground
        && !(view.motion[1] * view.motion[1] < f64::from(0.03_f32)
            && view.pitch != 0.0
            && view.pitch.abs() < 10.0
            && in_water)
}

fn jump_motion_tick(
    world: World<'_>,
    orca: Entity<'_>,
    state: &mut State,
    view: entities::EntityView,
    in_water: bool,
) {
    if in_water && !state.jump_in_water {
        if let Ok(effects) = effects::require() {
            effects.play_sound(
                world,
                view.position,
                "minecraft:entity.dolphin.jump",
                effects::SOUND_NEUTRAL,
                1.0,
                1.0,
            );
        }
        state.jump_in_water = true;
    }
    let [x, y, z] = view.motion;
    let pitch = if y * y < f64::from(0.1_f32) && view.pitch != 0.0 {
        view.pitch * 0.8
    } else {
        (-y).atan2(x.hypot(z)).to_degrees() as f32
    };
    orca.set_pitch(pitch);
}

fn orca_idle_jump(phase: u32, world: World<'_>, orca: Entity<'_>, state: &mut State) -> bool {
    let (Ok(ai), Some(view)) = (mob_ai::require(), orca.view()) else {
        return false;
    };
    let in_water = orca.water_contact().is_some_and(|(water, _, _)| water);
    match phase {
        goal_phase::CAN_START => {
            state.jump_cooldown == 0
                && ai.target(orca).is_none()
                && random(10) == 0
                && idle_jump_clear(world, view)
        }
        goal_phase::CONTINUE => jump_continues(state.jump_cooldown, view, in_water),
        goal_phase::START => {
            let (dx, dz) = jump_direction(view.yaw);
            let up = 0.7 + random(1 << 24) as f64 / (1 << 24) as f64 * 0.8;
            orca.change(&entities::EntityChange {
                mask: entities::SET_MOTION,
                motion: [
                    view.motion[0] + f64::from(dx) * 0.6,
                    view.motion[1] + up,
                    view.motion[2] + f64::from(dz) * 0.6,
                ],
                ..Default::default()
            });
            ai.stop(orca);
            state.jump_cooldown = 256 + random(256) as u16;
            state.jump_in_water = false;
            false
        }
        goal_phase::TICK => {
            jump_motion_tick(world, orca, state, view, in_water);
            false
        }
        goal_phase::STOP => {
            orca.set_pitch(0.0);
            state.jump_in_water = false;
            false
        }
        _ => false,
    }
}

// EntityOrca.tick decrements the cooldown even without an attack target.
pub(super) fn orca_tick(world: World<'_>, orca: Entity<'_>) {
    let Ok(mobs) = mobs::require() else { return };
    let mut state = State::read(mobs, orca);
    super::marine_rigs::orca(world, orca, state.limit);
    if state.jump_cooldown > 0 {
        state.tick_jump_cooldown();
        if let Some(view) = orca.view() {
            orca.set_pitch(-(view.motion[1] as f32).to_degrees());
        }
    }
    if state.block_break_cooldown > 0 {
        state.block_break_cooldown -= 1;
    } else if orca_break_blocks(world, orca) {
        state.block_break_cooldown = 20;
    }
    state.save(mobs, orca);
    if let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require())
        && let Some(id) = ai.target(orca)
    {
        entities.with_entity(world, id, |target| {
            if target
                .view()
                .is_some_and(|v| v.kind & entities::ENTITY_PLAYER != 0)
            {
                target.remove_effect("alexsmobs:orcas_might");
            }
        });
    }
}

fn orca_break_blocks(world: World<'_>, orca: Entity<'_>) -> bool {
    let (Ok(content), Ok(tags), Some(body), Some(view)) = (
        content::require(),
        tags::require(),
        orca.body(),
        orca.view(),
    ) else {
        return false;
    };
    let mut motion = view.motion;
    let mut broke = false;
    for x in body.min[0].round() as i32..=body.max[0].round() as i32 {
        for y in (body.min[1].round() as i32 - 1)..=(body.max[1].round() as i32 + 1).min(127) {
            for z in body.min[2].round() as i32..=body.max[2].round() as i32 {
                let pos = Pos { x, y, z };
                let mut block = [0];
                if !world.read(&[pos], &mut block) {
                    continue;
                }
                let Some(selector) = content.describe_state(block[0]) else {
                    continue;
                };
                let id = selector.split('[').next().unwrap_or(&selector);
                if !tags.contains("block", "alexsmobs:orca_breakables", id)
                    || !fluid_empty(world, pos)
                    || !world
                        .collision_shape(pos)
                        .is_some_and(|shape| !shape.is_empty())
                {
                    continue;
                }
                let ice = tags.contains("block", "minecraft:ice", id);
                if world.destroy(pos, !ice) {
                    if ice && let Some(water) = content.state("minecraft:water") {
                        let mut current = [0];
                        if world.read(&[pos], &mut current) {
                            super::replace_block(world, pos, current[0], water);
                        }
                    }
                    motion[0] *= 0.6;
                    motion[2] *= 0.6;
                    broke = true;
                }
            }
        }
    }
    if broke {
        orca.change(&entities::EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    broke
}

// OrcaAIMeleeJump: breach only for a near-surface or dry target, with a
// 64–95 tick cooldown and a separate 20-tick contact damage cooldown.
fn orca_jump(
    world: World<'_>,
    orca: Entity<'_>,
    target: Entity<'_>,
    state: &mut State,
    view: entities::EntityView,
    pos: [f64; 3],
) -> bool {
    let Ok(ai) = mob_ai::require() else {
        return false;
    };
    let in_water = orca.water_contact().is_some_and(|(water, _, _)| water);
    let target_water = target.water_contact().is_some_and(|(water, _, _)| water);
    let block = block_at(pos);
    let near_surface = !target_water
        || (fluid_empty(
            world,
            Pos {
                y: block.y + 2,
                ..block
            },
        ) && fluid_empty(
            world,
            Pos {
                y: block.y + 3,
                ..block
            },
        ));
    if state.jumping {
        if !jump_continues(state.jump_cooldown, view, in_water) {
            state.jumping = false;
            state.jump_hit = 0;
            state.jump_in_water = false;
            orca.set_pitch(0.0);
            return false;
        }
        state.jump_hit = state.jump_hit.saturating_sub(1);
        let dist = distance(view.position, pos);
        if dist < 3.0 && state.jump_hit == 0 {
            let damage = orca
                .attribute_value("minecraft:attack_damage")
                .unwrap_or(10.0)
                .trunc() as f32;
            if ai.attack(world, orca, state.target, damage)
                && let Ok(effects) = effects::require()
            {
                effects.play_sound(
                    world,
                    view.position,
                    "minecraft:entity.dolphin.attack",
                    effects::SOUND_NEUTRAL,
                    1.0,
                    1.0,
                );
            }
            state.jump_hit = 20;
        } else if dist < 5.0 && state.limit == 0 {
            state.limit = 8;
            state.elapsed = 0;
        }
        jump_motion_tick(world, orca, state, view, in_water);
        return true;
    }
    if near_surface && state.jump_cooldown == 0 && in_water && !view.on_ground {
        let dx = pos[0] - view.position[0];
        let dz = pos[2] - view.position[2];
        if dx * dx + dz * dz < 150.0 {
            ai.look_at(orca, pos);
            ai.stop(orca);
            let up = 1.0 + random(1 << 24) as f64 / (1 << 24) as f64 * 0.8;
            let motion = [
                view.motion[0] + dx * 0.09 * dx.abs().min(1.0),
                view.motion[1] + up,
                view.motion[2] + dz * 0.09 * dz.abs().min(1.0),
            ];
            orca.change(&entities::EntityChange {
                mask: entities::SET_MOTION,
                motion,
                ..Default::default()
            });
            state.jump_cooldown = 64 + random(32) as u16;
            state.jumping = true;
            state.jump_in_water = false;
        } else {
            ai.walk_to(orca, pos, 1.0);
        }
        return true;
    }
    false
}

fn orca_melee(world: World<'_>, orca: Entity<'_>, state: &mut State) {
    let (Ok(ai), Ok(entities), Some(view), Some(body), Some(pos)) = (
        mob_ai::require(),
        entities::require(),
        orca.view(),
        orca.body(),
        active_target(world, orca, *state),
    ) else {
        return;
    };
    state.cooldown = state.cooldown.saturating_sub(1);
    entities.with_entity(world, state.target, |target| {
        let Some(target_body) = target.body() else {
            return;
        };
        let range = body.max[0] - body.min[0] + target_body.max[0] - target_body.min[0] + 2.0;
        let near = distance(view.position, pos) < range;
        let jumping = orca_jump(world, orca, target, state, view, pos);
        if !jumping {
            ai.look_at(orca, pos);
            ai.walk_to(orca, pos, 1.2);
        }
        if !jumping && state.limit == 0 && state.cooldown == 0 && near {
            let water = world
                .fluid_id(Pos {
                    x: view.position[0].floor() as i32,
                    y: view.position[1].floor() as i32,
                    z: view.position[2].floor() as i32,
                })
                .is_some_and(|id| {
                    matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water")
                });
            state.limit = if water && random(2) == 0 { 20 } else { 8 };
            state.elapsed = 0;
            state.cooldown = 20;
        }
        if state.limit == 0 {
            return;
        }
        let tail = state.limit == 20;
        if near && state.elapsed == if tail { 6 } else { 4 } {
            let mut damage = orca
                .attribute_value("minecraft:attack_damage")
                .unwrap_or(10.0)
                .trunc() as f32;
            if matches!(
                target.registry_id(),
                "minecraft:drowned" | "minecraft:guardian"
            ) {
                damage *= 2.0;
            }
            if ai.attack(world, orca, state.target, damage)
                && let Ok(effects) = effects::require()
            {
                effects.play_sound(
                    world,
                    view.position,
                    "minecraft:entity.dolphin.attack",
                    effects::SOUND_NEUTRAL,
                    1.0,
                    1.0,
                );
            }
            if tail && let Some(target_view) = target.view() {
                let yaw = f64::from(view.yaw).to_radians();
                let resistance = target
                    .attribute_value("minecraft:knockback_resistance")
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let lift = (1.0
                    - orca
                        .attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(0.0))
                .clamp(0.0, 1.0)
                    * 0.4;
                let strength = 1.0 - resistance;
                let motion = [
                    target_view.motion[0] * 0.5 - yaw.sin() * strength,
                    target_view.motion[1] + lift,
                    target_view.motion[2] * 0.5 + yaw.cos() * strength,
                ];
                target.change(&entities::EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        }
        state.elapsed += 1;
        if state.elapsed >= state.limit {
            state.elapsed = 0;
            state.limit = 0;
        }
    });
}

// EntityOrca.java:439–469. Native swimming is approximated by sprinting
// while in water; the host does not expose the player's swimming flag.
fn swimmer(player: Entity<'_>) -> bool {
    player.player_activity().is_some_and(|a| a.sprinting)
        && player.water_contact().is_some_and(|(water, _, _)| water)
}

fn swim_admitted(dist: f64, swimming: bool, attacked: bool, continuing: bool) -> bool {
    swimming
        && !attacked
        && if continuing {
            dist < 16.0
        } else {
            dist <= 24.0
        }
}

fn orca_swim(phase: u32, world: World<'_>, orca: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(entities), Ok(ai), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        orca.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        orca.set_opaque_data(ORCA_SWIM_PLAYER, &[]);
        ai.stop(orca);
        return false;
    }
    if phase == goal_phase::CAN_START {
        let mut nearest = None;
        let mut best = 24.0;
        for id in entities.players(world) {
            let Some(Some((uuid, dist, swimming))) = entities.with_entity(world, id, |player| {
                if mobs.game_mode(player) == Some(3)
                    || !mobs.health(player).is_some_and(|(hp, _)| hp > 0.0)
                {
                    return None;
                }
                Some((
                    mobs.uuid(player)?,
                    distance(view.position, player.view()?.position),
                    swimmer(player),
                ))
            }) else {
                continue;
            };
            if dist <= best {
                best = dist;
                nearest = Some((id, uuid, swimming));
            }
        }
        let Some((id, uuid, swimming)) = nearest else {
            return false;
        };
        if !swim_admitted(best, swimming, ai.target(orca) == Some(id), false) {
            return false;
        }
        let mut bytes = [0; 20];
        bytes[..4].copy_from_slice(&id.to_le_bytes());
        bytes[4..].copy_from_slice(&uuid);
        return orca.set_opaque_data(ORCA_SWIM_PLAYER, &bytes);
    }
    let Some(bytes) = orca.opaque_data(ORCA_SWIM_PLAYER).filter(|b| b.len() == 20) else {
        return false;
    };
    let id = i32::from_le_bytes(bytes[..4].try_into().unwrap());
    let uuid: [u8; 16] = bytes[4..].try_into().unwrap();
    entities
        .with_entity(world, id, |player| {
            if mobs.uuid(player) != Some(uuid)
                || mobs.game_mode(player) == Some(3)
                || !mobs.health(player).is_some_and(|(hp, _)| hp > 0.0)
            {
                return false;
            }
            let Some(target) = player.view() else {
                return false;
            };
            let dist = distance(view.position, target.position);
            if !swim_admitted(
                dist,
                swimmer(player),
                ai.target(orca) == Some(id),
                phase == goal_phase::CONTINUE,
            ) {
                return false;
            }
            if phase == goal_phase::TICK {
                ai.look_at(orca, target.position);
                if dist * dist < 10.0 {
                    ai.stop(orca);
                } else {
                    ai.walk_to(orca, target.position, 4.0);
                }
                if random(6) == 0 {
                    player.add_effect("alexsmobs:orcas_might", 1000, 0, false, true);
                }
            }
            phase == goal_phase::CONTINUE
        })
        .unwrap_or(false)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if key == SHARK_AVOID {
        return shark_avoid(phase, world, mob);
    }
    if key == ORCA_SWIM {
        return orca_swim(phase, world, mob);
    }
    let Ok(mobs) = mobs::require() else {
        return false;
    };
    let mut state = State::read(mobs, mob);
    if key == ORCA_IDLE_JUMP {
        let result = orca_idle_jump(phase, world, mob, &mut state);
        if matches!(
            phase,
            goal_phase::START | goal_phase::TICK | goal_phase::STOP
        ) {
            state.save(mobs, mob);
        }
        return result;
    }
    match (key, phase) {
        (TARGET | PINCH, goal_phase::CAN_START | goal_phase::CONTINUE) => return true,
        (CIRCLE | ORCA_MELEE, goal_phase::CAN_START | goal_phase::CONTINUE) => {
            return active_target(world, mob, state).is_some();
        }
        (TARGET, goal_phase::TICK) => select_target(world, mob, &mut state),
        (CIRCLE, goal_phase::START) => state.begin_circle(),
        (CIRCLE, goal_phase::STOP) => {
            if let Ok(ai) = mob_ai::require() {
                ai.stop(mob);
            }
            state.begin_circle();
        }
        (CIRCLE, goal_phase::TICK) => {
            if let Some(target) = active_target(world, mob, state) {
                circle(world, mob, &mut state, target);
            }
        }
        (PINCH, goal_phase::TICK) => pinch(world, mob, &mut state),
        (ORCA_MELEE, goal_phase::TICK) => orca_melee(world, mob, &mut state),
        (ORCA_MELEE, goal_phase::STOP) => {
            if let Ok(ai) = mob_ai::require() {
                ai.stop(mob);
            }
            if state.jumping {
                state.jumping = false;
                state.jump_hit = 0;
                state.jump_in_water = false;
                mob.set_pitch(0.0);
            }
        }
        _ => return false,
    }
    state.save(mobs, mob);
    false
}

#[cfg(test)]
mod lobster_pinch_pose_tests {
    use super::*;

    #[test]
    fn snap_is_claimed_once_per_live_pulse_even_if_a_tick_was_not_sampled() {
        let first = ClawPulse {
            uuid: [7; 16],
            start_age: 20,
            snap_played: false,
        };
        let mut current = first;
        assert!(!current.claim_snap(first, 3));
        assert!(current.claim_snap(first, 4));
        assert!(!current.claim_snap(first, 4));
        assert!(!current.claim_snap(first, 7));
        let replacement = ClawPulse {
            start_age: 40,
            ..first
        };
        let mut resumed = replacement;
        assert!(!resumed.claim_snap(first, 5));
        assert!(!resumed.claim_snap(
            ClawPulse {
                uuid: [8; 16],
                ..replacement
            },
            5
        ));
        assert!(resumed.claim_snap(replacement, 5));
        let mut expired = first;
        assert!(!expired.claim_snap(first, 11));
    }

    #[test]
    fn original_five_tick_close_and_open_moves_only_four_joint_yaws() {
        assert_eq!(
            (10..=20)
                .rev()
                .filter_map(pinch_progress)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 5, 4, 3, 2, 1, 0]
        );
        assert_eq!(pinch_progress(9), None);
        assert_eq!(pinch_progress(0), None);
        let f = pinch_parts(5);
        for (p, (name, degrees)) in f.iter().zip([
            ("arm_left", 45_f32),
            ("arm_right", -45.),
            ("hand_left", -30.),
            ("hand_right", 30.),
        ]) {
            assert_eq!(p.name, name);
            assert_eq!(p.rotation, [0., degrees.to_radians(), 0.]);
            assert_eq!(p.translation, [0.; 3]);
            assert_eq!(p.scale, [1.; 3]);
            assert!(p.visible);
        }
        assert!(pinch_parts(0).iter().all(|p| p.rotation == [0.; 3]));
    }
}
