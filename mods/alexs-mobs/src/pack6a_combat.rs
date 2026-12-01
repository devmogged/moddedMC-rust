//! Hammerhead hunting and lobster retaliation from the 1.22.9 entities.
use super::{
    pack6a::{LOBSTER, SHARK},
    random,
};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::{self, Entity},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs, stacks,
};

const TARGET: u64 = 12;
const CIRCLE: u64 = 13;
const PINCH: u64 = 14;

pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | CIRCLE | PINCH)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (kind, key, priority, controls) in [
        (SHARK, TARGET, 1, goal_control::TARGET),
        (LOBSTER, TARGET, 1, goal_control::TARGET),
        (SHARK, CIRCLE, 1, goal_control::MOVE | goal_control::LOOK),
        (LOBSTER, PINCH, 0, 0),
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
        }
    }
}

impl State {
    fn read(mobs: mobs::Mobs, mob: Entity<'_>) -> Self {
        let Some(b) = mobs.state(mob).and_then(|b| <[u8; 34]>::try_from(b).ok()) else {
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
        };
        if !(5.0..=10.0).contains(&state.radius) || state.limit > 439 {
            return Self::default();
        }
        state
    }

    fn save(self, mobs: mobs::Mobs, mob: Entity<'_>) {
        let mut b = [0; 34];
        b[0..4].copy_from_slice(&self.target.to_le_bytes());
        b[4..20].copy_from_slice(&self.uuid);
        b[20..24].copy_from_slice(&self.last_hit.to_le_bytes());
        b[24..26].copy_from_slice(&self.elapsed.to_le_bytes());
        b[26..28].copy_from_slice(&self.limit.to_le_bytes());
        b[28..32].copy_from_slice(&self.radius.to_le_bytes());
        b[32] = u8::from(self.clockwise);
        b[33] = self.cooldown;
        mobs.set_state(mob, &b);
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
                0,
            ) {
                let Some(Some((uuid, pos, priority))) = entities.with_entity(world, id, |target| {
                    let (uuid, pos) = candidate(mobs, hunter, target)?;
                    let kind = mobs.kind(target);
                    let carrier = target.type_id();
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
                if dist <= range && (priority, dist) < best {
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
            state.begin_circle();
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

fn pinch(world: World<'_>, lobster: Entity<'_>, state: &mut State) {
    state.cooldown = state.cooldown.saturating_sub(1);
    let (Ok(ai), Some(view), Some(target)) = (
        mob_ai::require(),
        lobster.view(),
        active_target(world, lobster, *state),
    ) else {
        return;
    };
    let dist = distance(view.position, target);
    if state.cooldown == 17 && dist < 1.3 {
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
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let Ok(mobs) = mobs::require() else {
        return false;
    };
    let mut state = State::read(mobs, mob);
    match (key, phase) {
        (TARGET | PINCH, goal_phase::CAN_START | goal_phase::CONTINUE) => return true,
        (CIRCLE, goal_phase::CAN_START | goal_phase::CONTINUE) => {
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
        _ => return false,
    }
    state.save(mobs, mob);
    false
}
