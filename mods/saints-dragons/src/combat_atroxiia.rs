//! Atroxiia's 0.9.88 ground and water combat.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{BlockUpdate, UPDATE_ALL, World},
    effects::{ParticleOption, SOUND_NEUTRAL},
    entities::{
        Entity, EntityBody, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION,
        SET_YAW,
    },
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::{PLAYER_INPUT_JUMP, PLAYER_INPUT_SPRINT},
    player_actions::{ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED},
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS, abilities::enemy, taming};

pub const TARGETING: u64 = 100;
pub const COMBAT: u64 = 101;
const DATA: &str = "saintsdragons:atroxiia_combat";
const KIND: &str = "saintsdragons:atroxiia";
const FOLLOW: f64 = 32.0;
const FREEZE_THRESHOLD: i32 = 140;
const COMBO_WINDOW: i64 = 100;
const RIDER_DATA: &str = "saintsdragons:atroxiia_rider";
const SIT_DATA: &str = "saintsdragons:atroxiia_sit";
const BITE_RANGE: f64 = 5.0;
const BITE_CLOSE_RANGE: f64 = 2.5;
const BITE_STARTUP: i64 = 9;
const BITE_ACTIVE: i64 = 2;
const BITE_DURATION: i64 = BITE_STARTUP + BITE_ACTIVE + 8;
const BITE_COOLDOWN: i64 = 12;

fn bite_hit_due(elapsed: i64, applied: &mut bool) -> bool {
    if !*applied && (BITE_STARTUP..BITE_STARTUP + BITE_ACTIVE).contains(&elapsed) {
        *applied = true;
        true
    } else {
        false
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[repr(usize)]
enum Attack {
    Sweep,
    Quake,
    Gungnir,
    Precise,
    Slam,
    Swipe,
    Bite,
}

impl Attack {
    // DragonAbility starts its cooldown when the ability ends, unlike AI pacing.
    fn rider_cooldown(self) -> i64 {
        match self {
            Self::Sweep => 18,
            Self::Quake => 50,
            Self::Gungnir | Self::Precise => 30,
            Self::Slam => 12,
            Self::Bite => BITE_COOLDOWN,
            Self::Swipe => 8,
        }
    }
    fn pacing(self) -> (i64, i64, i64, i64) {
        // duration, cadence, per-ability cooldown, major cooldown
        match self {
            Self::Sweep => (26, 32, 240, 120),
            Self::Quake => (39, 50, 600, 240),
            Self::Gungnir => (37, 45, 400, 200),
            Self::Precise => (109, 110, 360, 180),
            Self::Slam => (25, 28, 37, 0),
            Self::Swipe => (20, 22, 28, 0),
            Self::Bite => (BITE_DURATION, 24, BITE_DURATION + BITE_COOLDOWN, 0),
        }
    }
    fn clip(self, right: bool, elapsed: i64) -> &'static str {
        match self {
            Self::Sweep => "devastating_sweep",
            Self::Quake if elapsed >= 22 => "helheim_quake2",
            Self::Quake => "helheim_quake1",
            Self::Gungnir => "gungnir_stab",
            Self::Precise => "precise_strike",
            Self::Slam if right => "slam_right",
            Self::Slam => "slam_left",
            Self::Swipe if right => "swipe_right",
            Self::Swipe => "swipe_left",
            Self::Bite => "underwater_bite",
        }
    }
    fn cue(self, elapsed: i64) -> &'static str {
        match self {
            Self::Slam => "slam",
            Self::Swipe => "swipe",
            _ => self.clip(false, elapsed),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct State {
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<Attack>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<Attack>,
    started: i64,
    cadence: i64,
    major: i64,
    cooldown: [i64; 7],
    decision: i64,
    kite: i32,
    right: bool,
    yaw: f32,
    last_hurt: i32,
    player_poll: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    combo_target: Option<[i8; 16]>,
    combo_until: i64,
    nudge: StrikeNudge,
    bite_hit: bool,
}

fn now() -> i64 {
    tick_count() as i64
}
pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let s = State::load(mob);
    let r = RiderState::load(mob);
    let now = now();
    let names = [
        "sweep", "quake", "gungnir", "precise", "slam", "swipe", "bite",
    ];
    let cooldowns: std::collections::BTreeMap<_, _> = names
        .into_iter()
        .zip(s.cooldown.map(|t| (t - now).max(0)))
        .collect();
    serde_json::json!({
        "ability":s.active.map(|a| format!("{a:?}")),"age":(now-s.started).max(0),
        "riderAbility":r.active.map(|a| format!("{a:?}")),
        "cooldowns":cooldowns,"cadence":(s.cadence-now).max(0),
        "major":(s.major-now).max(0),"decision":(s.decision-now).max(0)
    })
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        let mut s: Self = mob
            .data(DATA)
            .and_then(|v| fastnbt::from_bytes(&v).ok())
            .unwrap_or_default();
        // The host's tick counter starts again at boot; transient abilities must not resume.
        if s.started > now() || s.decision > now() + 6 {
            s = Self {
                last: s.last,
                ..Self::default()
            };
        }
        s
    }
    fn save(&self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(self) {
            mob.set_data(DATA, &bytes);
        }
    }
    fn ready(&self, attack: Attack, time: i64) -> bool {
        time >= self.cadence
            && time >= self.cooldown[attack as usize]
            && (attack.pacing().3 == 0 || time >= self.major)
    }
    fn begin(&mut self, attack: Attack, time: i64, yaw: f32) {
        let (_, cadence, cooldown, major) = attack.pacing();
        self.active = Some(attack);
        self.last = Some(attack);
        self.started = time;
        self.cadence = time + cadence;
        self.cooldown[attack as usize] = time + cooldown;
        if major != 0 {
            self.major = time + major;
        }
        if matches!(attack, Attack::Slam | Attack::Swipe) {
            self.right = !self.right;
        }
        self.yaw = yaw;
        self.nudge = StrikeNudge::default();
        self.bite_hit = false;
    }
    fn clear_combo(&mut self) {
        self.combo_target = None;
        self.combo_until = 0;
    }
    fn reserve_combo(&mut self, target: Option<[i8; 16]>) {
        self.combo_target = target;
        self.combo_until = 0;
    }
    /// AtroxiiaGroundCombatBehaviour.armGungnirComboAfterQuake.
    fn arm_combo(&mut self, target: Option<[i8; 16]>, frozen: bool, time: i64) {
        if self.combo_target.is_some() && self.combo_until == 0 {
            if self.combo_target == target && frozen {
                self.combo_until = time + COMBO_WINDOW - 1;
            } else {
                self.clear_combo();
            }
        }
    }
    /// AtroxiiaGroundCombatBehaviour.handleGungnirCombo. A reserved follow-up
    /// ignores the global major cooldown, but obeys cadence and its own cooldown.
    fn combo_action(
        &mut self,
        target: Option<[i8; 16]>,
        time: i64,
        sight: bool,
        can_start: bool,
        snapshot: &Snapshot,
    ) -> Option<Option<Attack>> {
        self.combo_target?;
        if self.combo_target != target || !snapshot.frozen || time >= self.combo_until {
            self.clear_combo();
            return None;
        }
        if !sight || !snapshot.grounded {
            return Some(None);
        }
        if snapshot.gap <= 4.0 {
            self.clear_combo();
            return None;
        }
        if snapshot.gap > 8.0 || snapshot.facing < 0.82 {
            return Some(None);
        }
        if !snapshot.clear_lane {
            self.clear_combo();
            return None;
        }
        if !can_start || time < self.cadence || time < self.cooldown[Attack::Gungnir as usize] {
            return Some(None);
        }
        self.clear_combo();
        Some(Some(Attack::Gungnir))
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = MOB_AI.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (key, priority, controls) in [
        (TARGETING, 1, 0),
        (COMBAT, 1, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

fn eligible(mob: Entity<'_>) -> bool {
    crate::senses::free(mob)
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn length(v: [f64; 3]) -> f64 {
    v[0].hypot(v[1]).hypot(v[2])
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn forward(yaw: f32) -> [f64; 3] {
    let (s, c) = f64::from(yaw).to_radians().sin_cos();
    [-s, 0.0, c]
}
fn horizontal(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let n = v[0].hypot(v[2]);
    if n < 1e-6 {
        fallback
    } else {
        [v[0] / n, 0.0, v[2] / n]
    }
}
fn width(b: EntityBody) -> f64 {
    b.max[0] - b.min[0]
}
fn sweep_delta(dragon: EntityBody, target: EntityBody) -> [f64; 3] {
    std::array::from_fn(|i| (target.min[i] + target.max[i] - dragon.min[i] - dragon.max[i]) * 0.5)
}
fn sweep_direction(delta: [f64; 3], yaw: f32) -> [f64; 3] {
    if delta[0] * delta[0] + delta[2] * delta[2] < 1e-6 {
        forward(yaw)
    } else {
        horizontal(delta, forward(yaw))
    }
}
fn gap(a: EntityView, b: EntityView, aw: f64, bw: f64) -> f64 {
    (length(sub(a.position, b.position)) - (aw + bw) * 0.5).max(0.0)
}
pub(crate) fn wet(world: World<'_>, entity: Entity<'_>) -> bool {
    entity
        .water_contact()
        .map(|(water, _, _)| water)
        .unwrap_or_else(|| {
            entity
                .view()
                .is_some_and(|v| crate::eggs::water_at(world, crate::flight::cell(v.position)))
        })
}
fn sight(world: World<'_>, mob: Entity<'_>, target: i32) -> bool {
    let eye = |entity: Entity<'_>| {
        let v = entity.view()?;
        Some(inflate(v.position, [0.0, entity.eye_height()?, 0.0]))
    };
    let Some(from) = eye(mob) else { return false };
    let to = ENTITIES
        .get()
        .and_then(|entities| entities.with_entity(world, target, eye).flatten());
    to.is_some_and(|to| {
        world
            .raycast(from, to, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
    })
}
fn clear_lane(mob: Entity<'_>, mut body: EntityBody, direction: [f64; 3], gap: f64) -> bool {
    body.min = inflate(body.min, [0.05, 0.02, 0.05]);
    body.max = inflate(body.max, [-0.05, -0.02, -0.05]);
    let distance = (gap - 0.35).clamp(0.0, 8.0);
    (1..distance.ceil() as i32).all(|step| {
        let shift = direction.map(|v| v * f64::from(step));
        let min = inflate(body.min, shift);
        let max = inflate(body.max, shift);
        let at = std::array::from_fn(|i| (min[i] + max[i]) * 0.5);
        mob.collision_box_clear(at, min, max) == Some(true)
    })
}
fn locate(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
) -> Option<(EntityView, EntityBody, (f32, f32))> {
    ENTITIES.get()?.with_entity(world, id, |e| {
        if !hostile(world, mob, e) {
            return None;
        }
        Some((e.view()?, e.body()?, MOBS.get()?.health(e)?))
    })?
}

/// DragonEntity.isAlly: village defenders and companions of the same owner.
fn hostile(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    enemy(world, mob, target)
        && !matches!(
            target.type_id().trim_start_matches("minecraft:"),
            "villager" | "wandering_trader" | "iron_golem"
        )
        && !taming::owner(mob).is_some_and(|owner| taming::owner(target) == Some(owner))
}

/// AtroxiiaTargetingBehaviour: peaceful by default, then owner defense and retaliation.
pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return false;
    };
    if !eligible(mob) || crate::stun::goal(goal_phase::CAN_START, world, mob) {
        if ai.target(mob).is_some() {
            crate::senses::set_combat_target(ai, world, mob, None);
        }
        return false;
    }
    let usable = |id| locate(world, mob, id).is_some();
    let range = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(FOLLOW)
        .max(32.0);
    if ai.target(mob).is_some_and(|id| {
        !locate(world, mob, id)
            .is_some_and(|(v, _, _)| length(sub(v.position, view.position)) <= range)
    }) {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    let mut state = State::load(mob);
    let busy = state.active.is_some();
    if let Some(id) = crate::senses::owner_target(world, mob, true, usable) {
        crate::senses::choose_ground_target(world, mob, id, 0, true, busy);
    } else if let Some(id) = crate::senses::owner_attack(world, mob, usable) {
        crate::senses::choose_ground_target(world, mob, id, 1, true, busy);
    } else if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && stamp != state.last_hurt
        && usable(id)
    {
        state.last_hurt = stamp;
        state.save(mob);
        crate::senses::choose_ground_target(world, mob, id, 2, true, busy);
    } else if now() >= state.player_poll {
        state.player_poll = now() + 10;
        state.save(mob);
        if !taming::is_tamed(mob)
            && crate::dragon_config::aggressive_wild(KIND)
            && let Some(id) = crate::senses::recognized_player(world, mob, usable)
        {
            crate::senses::choose_ground_target(world, mob, id, 3, false, busy);
        }
    }
    false
}

struct Snapshot {
    gap: f64,
    facing: f64,
    enemies: usize,
    health: f32,
    ratio: f32,
    kite: i32,
    retreat: f64,
    lateral: f64,
    grounded: bool,
    clear_lane: bool,
    frozen: bool,
}

/// AtroxiiaGroundCombatBehaviour.selectAction.
fn choose(s: &State, t: i64, x: &Snapshot) -> Option<Attack> {
    let mut best = None;
    let mut score = 0.0;
    let mut offer = |a, condition, value| {
        if condition && s.ready(a, t) && value > score {
            best = Some(a);
            score = value;
        }
    };
    let g = x.gap;
    let k = f64::from(x.kite);
    let n = x.enemies as f64;
    let quake_available =
        (x.enemies >= 3 || x.kite >= 50) && g <= 18.0 && s.ready(Attack::Quake, t);
    offer(Attack::Sweep, g <= 2.5, 150.0 + n * 12.0 + (2.5 - g) * 10.0);
    offer(
        Attack::Quake,
        quake_available,
        125.0 + n * 10.0 + (k * 0.4).min(30.0),
    );
    offer(
        Attack::Gungnir,
        !quake_available
            && x.enemies == 1
            && x.clear_lane
            && x.health >= 12.0
            && x.grounded
            && !x.frozen
            && g > 4.0
            && g <= 8.0
            && (x.retreat >= 0.04 || x.kite >= 12)
            && x.lateral <= 0.16
            && x.facing >= 0.82,
        112.0 + (k * 0.45).min(18.0) + x.retreat.max(0.0) * 40.0,
    );
    offer(
        Attack::Precise,
        x.enemies == 1
            && x.health >= 18.0
            && x.ratio >= 0.35
            && x.facing >= 0.42
            && (3.0..=6.5).contains(&g),
        96.0 + f64::from(x.ratio) * 20.0,
    );
    offer(
        Attack::Slam,
        x.facing >= 0.42 && g <= 2.75,
        82.0 + (2.75 - g) * 8.0,
    );
    offer(
        Attack::Swipe,
        x.facing >= 0.42 && g <= 6.0,
        58.0 + (6.0 - g) * 2.0,
    );
    best
}

fn sound(world: World<'_>, mob: Entity<'_>, attack: Attack, elapsed: i64) {
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        let cue = if cfg!(feature = "original-assets") {
            format!("saintsdragons:atroxiia_{}", attack.cue(elapsed))
        } else {
            "minecraft:entity.ravager.attack".into()
        };
        if let Some((volume, duration)) = attack_audio(attack, elapsed) {
            if !effects.start_entity_audio(
                world,
                mob.id(),
                &cue,
                SOUND_NEUTRAL,
                volume,
                1.0,
                duration,
                false,
            ) {
                crate::audio::moving(world, mob, &cue, volume, 1.0);
            }
            return;
        }
        effects.play_sound(
            world,
            view.position,
            &cue,
            SOUND_NEUTRAL,
            if attack == Attack::Quake { 1.5 } else { 1.0 },
            1.0,
        );
    }
}

fn attack_audio(attack: Attack, elapsed: i64) -> Option<(f32, u32)> {
    match attack {
        Attack::Sweep => Some((1.4, 40)),
        Attack::Gungnir => Some((1.0, 60)),
        Attack::Precise => Some((1.0, 120)),
        Attack::Quake => Some((1.5, if elapsed >= 22 { 70 } else { 90 })),
        Attack::Slam | Attack::Swipe => Some((1.0, 30)),
        Attack::Bite => Some((1.0, 20)),
    }
}

pub fn clip(mob: Entity<'_>) -> Option<&'static str> {
    let s = State::load(mob);
    s.active.map(|a| a.clip(s.right, now() - s.started))
}

pub(crate) fn pauses_vocal(mob: Entity<'_>) -> bool {
    crate::stun::atroxiia_stunned(mob)
        || State::load(mob).active.is_some()
        || RiderState::load(mob).active.is_some()
}

/// AtroxiiaTamingHandler force-ends active abilities when grounding a stunned dragon.
pub(crate) fn interrupt_for_stun(world: World<'_>, mob: Entity<'_>) {
    goal(goal_phase::STOP, world, mob);
    let mut rider = RiderState::load(mob);
    rider.end(now());
    rider.tertiary = None;
    rider.jump_charge_started = None;
    rider.jump_started = None;
    rider.landed_until = 0;
    rider.save(mob);
}

fn stun_motion(on_ground: bool) -> [f64; 3] {
    if on_ground {
        [0.0; 3]
    } else {
        [0.0, -0.42, 0.0]
    }
}

pub(crate) fn ground_for_stun(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let delta = stun_motion(view.on_ground);
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: delta,
        ..Default::default()
    });
    if !view.on_ground {
        interrupt_for_stun(world, mob);
        mob.move_by(delta);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: stun_motion(mob.view().is_some_and(|v| v.on_ground)),
            ..Default::default()
        });
    }
}

#[test]
fn taming_stun_grounds_atroxiia() {
    assert_eq!(stun_motion(true), [0.0; 3]);
    assert_eq!(stun_motion(false), [0.0, -0.42, 0.0]);
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(into = "i32", try_from = "i32")]
enum RiderAbility {
    Combat(Attack),
    Slither,
    Flex,
}

impl From<RiderAbility> for i32 {
    fn from(value: RiderAbility) -> Self {
        value.slot() as i32
    }
}

impl TryFrom<i32> for RiderAbility {
    type Error = &'static str;
    fn try_from(value: i32) -> Result<Self, Self::Error> {
        Ok(match value {
            0 => Self::Combat(Attack::Sweep),
            1 => Self::Combat(Attack::Quake),
            2 => Self::Combat(Attack::Gungnir),
            3 => Self::Combat(Attack::Precise),
            4 => Self::Combat(Attack::Slam),
            5 => Self::Combat(Attack::Swipe),
            6 => Self::Combat(Attack::Bite),
            7 => Self::Slither,
            8 => Self::Flex,
            _ => return Err("invalid Atroxiia rider ability"),
        })
    }
}

impl RiderAbility {
    fn slot(self) -> usize {
        match self {
            Self::Combat(a) => a as usize,
            Self::Slither => 7,
            Self::Flex => 8,
        }
    }
    fn cooldown(self) -> i64 {
        match self {
            Self::Combat(a) => a.rider_cooldown(),
            Self::Slither => 30,
            Self::Flex => 120,
        }
    }
    fn duration(self) -> i64 {
        match self {
            Self::Combat(Attack::Quake) => 34,
            Self::Combat(a) => a.pacing().0,
            Self::Slither => 75,
            Self::Flex => 67,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Contact {
    id: i32,
    until: i64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct RiderState {
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<RiderAbility>,
    started: i64,
    stamp: i64,
    cooldown: [i64; 9],
    swipe: bool,
    right: bool,
    released: bool,
    chain_requested: bool,
    chain_at: i64,
    quake_lock_until: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    tertiary: Option<i64>,
    contact: Vec<Contact>,
    ascend: bool,
    descend: bool,
    accelerate: bool,
    key_pitch: bool,
    jump_held: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    jump_charge_started: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    jump_started: Option<i64>,
    airborne_ticks: u8,
    landed_until: i64,
    last_forward: f64,
    last_strafe: f64,
    swim_pitch_rad: f32,
    running: bool,
    nudge: StrikeNudge,
    bite_hit: bool,
}

impl RiderState {
    fn load(mob: Entity<'_>) -> Self {
        let state: Self = mob
            .data(RIDER_DATA)
            .and_then(|v| fastnbt::from_bytes(&v).ok())
            .unwrap_or_default();
        if state.stamp > now() {
            Self::default()
        } else {
            state
        }
    }
    fn save(&mut self, mob: Entity<'_>) {
        self.stamp = now();
        if let Ok(bytes) = fastnbt::to_bytes(self) {
            mob.set_data(RIDER_DATA, &bytes);
        }
    }
    fn begin(&mut self, ability: RiderAbility, time: i64) -> bool {
        if self.active.is_some() || time < self.cooldown[ability.slot()] {
            return false;
        }
        self.active = Some(ability);
        if ability == RiderAbility::Combat(Attack::Quake) {
            self.refresh_quake_lock(time);
        }
        self.started = time;
        self.released = false;
        self.chain_requested = false;
        self.chain_at = 0;
        self.contact.clear();
        self.nudge = StrikeNudge::default();
        self.bite_hit = false;
        if matches!(ability, RiderAbility::Combat(Attack::Slam | Attack::Swipe)) {
            self.right = !self.right;
        }
        true
    }
    fn end(&mut self, time: i64) {
        if let Some(ability) = self.active.take() {
            self.cooldown[ability.slot()] = if ability == RiderAbility::Flex {
                self.started + ability.cooldown()
            } else {
                time + ability.cooldown()
            };
        }
        self.contact.clear();
        self.nudge = StrikeNudge::default();
    }
    fn quake_chain(&self, elapsed: i64) -> bool {
        self.chain_at == 0 && elapsed >= 22 && (!self.released || self.chain_requested)
    }
    fn refresh_quake_lock(&mut self, time: i64) {
        self.quake_lock_until = time + 3;
    }
    fn quake_locked(&self, time: i64) -> bool {
        self.active == Some(RiderAbility::Combat(Attack::Quake)) || time < self.quake_lock_until
    }
    fn input_locked(&self, time: i64) -> bool {
        self.quake_locked(time)
            || matches!(
                self.active,
                Some(RiderAbility::Flex | RiderAbility::Slither)
            )
    }
    fn vertical_input(&mut self, in_water: bool, locked: bool) {
        if !in_water || locked {
            self.ascend = false;
            self.descend = false;
        }
    }
    fn dismount(&mut self, time: i64) -> bool {
        let stop_slither = self.active == Some(RiderAbility::Slither);
        self.end(time);
        self.tertiary = None;
        self.ascend = false;
        self.descend = false;
        self.accelerate = false;
        self.key_pitch = false;
        self.jump_held = false;
        self.jump_charge_started = None;
        self.jump_started = None;
        self.airborne_ticks = 0;
        self.landed_until = 0;
        self.last_forward = 0.0;
        self.last_strafe = 0.0;
        stop_slither
    }
}

fn controlling(mob: Entity<'_>, player: Entity<'_>) -> bool {
    taming::is_owner(mob, player)
        && !crate::eggs::is_juvenile(mob)
        && MOBS
            .get()
            .is_some_and(|m| m.passengers(mob).first() == Some(&player.id()))
}

/// The sweep's Java ground-action check probes only the space beneath the feet.
fn sweep_grounded(world: World<'_>, mob: Entity<'_>, v: EntityView) -> bool {
    if wet(world, mob)
        || mob.water_contact().is_some_and(|(_, _, lava)| lava)
        || crate::eggs::is_juvenile(mob)
        || crate::stun::goal(goal_phase::CAN_START, world, mob)
    {
        return false;
    }
    v.on_ground
        || mob.body().is_some_and(|b| {
            let inset = (width(b) * 0.08).clamp(0.05, 0.5);
            let min = [b.min[0] + inset, b.min[1] - 0.35, b.min[2] + inset];
            let max = [b.max[0] - inset, b.min[1] + 0.05, b.max[2] - inset];
            mob.collision_box_clear(v.position, min, max) == Some(false)
        })
}

fn flex_allowed(grounded: bool, alive: bool, seated: bool, resting: bool, active: bool) -> bool {
    grounded && alive && !seated && !resting && !active
}

fn begin_rider(world: World<'_>, mob: Entity<'_>, s: &mut RiderState, a: RiderAbility) {
    let Some(v) = mob.view() else { return };
    let allowed = if a == RiderAbility::Combat(Attack::Bite) {
        wet(world, mob)
    } else if matches!(
        a,
        RiderAbility::Combat(
            Attack::Sweep
                | Attack::Gungnir
                | Attack::Precise
                | Attack::Quake
                | Attack::Slam
                | Attack::Swipe
        ) | RiderAbility::Slither
    ) {
        sweep_grounded(world, mob, v)
    } else {
        flex_allowed(
            sweep_grounded(world, mob, v),
            mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0,
            taming::order_name(mob) == "stay" || SitTransition::load(mob).remaining > 0,
            crate::roost::sleep_clip(mob.id()).is_some(),
            State::load(mob).active.is_some() || s.active.is_some(),
        )
    };
    let melee = matches!(a, RiderAbility::Combat(Attack::Slam | Attack::Swipe));
    let mut combat = melee.then(|| State::load(mob));
    if let Some(state) = &combat {
        s.right = state.right;
    }
    if !allowed || !s.begin(a, now()) {
        return;
    }
    if let Some(state) = &mut combat {
        state.right = s.right;
        state.save(mob);
    }
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    match a {
        RiderAbility::Combat(attack) => sound(world, mob, attack, 0),
        RiderAbility::Flex => crate::audio::atroxiia_flex(world, mob),
        RiderAbility::Slither => {
            if let Some(effects) = EFFECTS.get() {
                let sound = if cfg!(feature = "original-assets") {
                    "saintsdragons:atroxiia_slither"
                } else {
                    "minecraft:entity.ravager.roar"
                };
                if !effects.start_entity_audio(
                    world,
                    mob.id(),
                    sound,
                    SOUND_NEUTRAL,
                    1.4,
                    1.0,
                    80,
                    false,
                ) {
                    crate::audio::moving(world, mob, sound, 1.4, 1.0);
                }
            }
        }
    }
}

/// Atroxiia's released rider bindings. Built-in attack and double-tap-W
/// callbacks are connected by the shared mouse-input task.
pub fn rider_action(
    world: World<'_>,
    player: Entity<'_>,
    mob: Entity<'_>,
    action: &str,
    phase: u8,
) {
    if !controlling(mob, player) {
        return;
    }
    let mut s = RiderState::load(mob);
    let t = now();
    let a = match (action, phase) {
        ("saintsdragons:ascend", ACTION_PRESSED | ACTION_RELEASED) => {
            s.ascend = phase == ACTION_PRESSED;
            None
        }
        ("saintsdragons:descend", ACTION_PRESSED | ACTION_RELEASED) => {
            s.descend = phase == ACTION_PRESSED;
            None
        }
        ("saintsdragons:accelerate", ACTION_PRESSED | ACTION_RELEASED) => {
            s.accelerate = phase == ACTION_PRESSED;
            None
        }
        ("moddedmc:mounted_use", ACTION_PRESSED | ACTION_RELEASED) => {
            s.key_pitch = phase == ACTION_PRESSED;
            None
        }
        ("saintsdragons:toggle_melee", ACTION_PRESSED)
            if !wet(world, mob) && s.active.is_none() =>
        {
            s.swipe = !s.swipe;
            None
        }
        ("saintsdragons:ability_primary", ACTION_PRESSED) => {
            Some(RiderAbility::Combat(Attack::Sweep))
        }
        ("saintsdragons:ability_secondary", ACTION_PRESSED) => {
            if s.active == Some(RiderAbility::Combat(Attack::Quake)) && s.chain_at == 0 {
                s.chain_requested = true;
            }
            Some(RiderAbility::Combat(Attack::Quake))
        }
        ("saintsdragons:ability_secondary", ACTION_RELEASED) => {
            if s.active == Some(RiderAbility::Combat(Attack::Quake)) {
                s.released = true;
            }
            None
        }
        ("saintsdragons:ability_tertiary", ACTION_PRESSED) => {
            s.tertiary = Some(t);
            None
        }
        ("saintsdragons:ability_tertiary", ACTION_HELD)
            if s.tertiary.is_some_and(|start| t - start >= 4) =>
        {
            s.tertiary = None;
            Some(RiderAbility::Combat(Attack::Precise))
        }
        ("saintsdragons:ability_tertiary", ACTION_RELEASED) => s.tertiary.take().map(|start| {
            RiderAbility::Combat(if t - start >= 4 {
                Attack::Precise
            } else {
                Attack::Gungnir
            })
        }),
        ("saintsdragons:flex", ACTION_PRESSED) => Some(RiderAbility::Flex),
        ("moddedmc:mounted_attack", ACTION_PRESSED) => {
            Some(RiderAbility::Combat(if wet(world, mob) {
                Attack::Bite
            } else if s.swipe {
                Attack::Swipe
            } else {
                Attack::Slam
            }))
        }
        ("moddedmc:double_tap/forward", ACTION_PRESSED) => Some(RiderAbility::Slither),
        _ => return,
    };
    if let Some(a) = a {
        begin_rider(world, mob, &mut s, a);
    }
    s.vertical_input(wet(world, mob), s.input_locked(now()));
    s.save(mob);
}

fn slither_contact(world: World<'_>, mob: Entity<'_>, s: &mut RiderState, t: i64, v: EntityView) {
    let (Some(entities), Some(ai), Some(body)) = (ENTITIES.get(), MOB_AI.get(), mob.body()) else {
        return;
    };
    s.contact.retain(|c| c.until > t);
    for id in entities.entities_in(
        world,
        inflate(body.min, [-0.75, -0.35, -0.75]),
        inflate(body.max, [0.75, 0.35, 0.75]),
        mob.id(),
    ) {
        if s.contact.iter().any(|c| c.id == id) {
            continue;
        }
        entities.with_entity(world, id, |target| {
            if hostile(world, mob, target)
                && target.is_attackable() == Some(true)
                && !MOBS.get().is_some_and(|m| m.allied(mob, target))
                && ai.attack(
                    world,
                    mob,
                    id,
                    crate::dragon_config::damage("atroxiia", "slither", 5.0),
                )
            {
                if let Some(at) = target.view() {
                    let motion = slither_knockback(
                        at.motion,
                        sub(at.position, v.position),
                        v.yaw,
                        at.on_ground,
                        target
                            .attribute_value("minecraft:knockback_resistance")
                            .unwrap_or(0.0),
                    );
                    target.change(&EntityChange {
                        mask: SET_MOTION,
                        motion,
                        ..Default::default()
                    });
                }
                s.contact.push(Contact { id, until: t + 10 });
            }
        });
    }
    slither_particles(world, v, body);
}

fn slither_knockback(
    mut motion: [f64; 3],
    delta: [f64; 3],
    yaw: f32,
    grounded: bool,
    resistance: f64,
) -> [f64; 3] {
    let strength = 0.35 * (1.0 - resistance);
    if strength > 0.0 {
        let dir = horizontal(delta, forward(yaw).map(|x| -x));
        motion[0] = motion[0] * 0.5 + dir[0] * strength;
        motion[2] = motion[2] * 0.5 + dir[2] * strength;
        if grounded {
            motion[1] = (motion[1] * 0.5 + strength).min(0.4);
        }
    }
    motion
}

fn slither_speed(elapsed: i64) -> f64 {
    match elapsed {
        7..=21 => 24.0 / 15.0,
        22..=66 => 0.43 * 4.0,
        _ => 0.0,
    }
}

fn slither_trail(v: EntityView, body: EntityBody, r: [f64; 5]) -> ([f64; 3], [f64; 3]) {
    let f = forward(v.yaw);
    let right = [-f[2], 0.0, f[0]];
    let lateral = (r[0] - 0.5) * (width(body) * 0.8).max(1.0);
    let trailing = r[1] * (width(body) * 0.55).max(1.0);
    let outward = (0.05 + r[2] * 0.10).copysign(lateral);
    let back = 0.08 + r[3] * 0.08;
    (
        [
            v.position[0] + right[0] * lateral - f[0] * trailing,
            body.min[1] + 0.08,
            v.position[2] + right[2] * lateral - f[2] * trailing,
        ],
        [
            right[0] * outward - f[0] * back,
            0.06 + r[4] * 0.10,
            right[2] * outward - f[2] * back,
        ],
    )
}

fn slither_particles(world: World<'_>, v: EntityView, body: EntityBody) {
    if let Some(effects) = EFFECTS.get() {
        let dirt = CONTENT.get().and_then(|c| c.state("minecraft:dirt"));
        for i in 0..6 {
            let (position, velocity) = slither_trail(
                v,
                body,
                std::array::from_fn(|_| crate::ai::random(1_000_000) as f64 / 1_000_000.0),
            );
            if i < 2 {
                // shortcut: the companion does not register custom dragon dust particles.
                effects.particles(world, "minecraft:cloud", position, velocity, 1.0, 0);
            } else if let Some(dirt) = dirt {
                effects.particles_with_options(
                    world,
                    "minecraft:block",
                    position,
                    velocity,
                    1.0,
                    0,
                    ParticleOption::Block(dirt),
                    None,
                );
            }
        }
    }
}

/// AtroxiiaRiderController: the ground dragon must not use Cindervane's flight
/// controls. Apply the ability movement after the ordinary rider movement.
fn tracked_rider_input(input: f64, locked: bool) -> f64 {
    let input = input.clamp(-1.0, 1.0);
    if locked || input.abs() <= 0.02 {
        0.0
    } else {
        input
    }
}

// RideableGroundDragon.queueRiderJump / executeRiderJump and AtroxiiaStatProfile.
fn charged_jump_motion(
    mut motion: [f64; 3],
    yaw: f64,
    forward: f64,
    power: i32,
    block_jump_factor: f64,
    jump_boost: f64,
) -> [f64; 3] {
    let charge = if power >= 90 {
        1.0
    } else {
        f64::from(0.4_f32 + 0.4_f32 * power.max(0) as f32 / 90.0)
    };
    motion[1] = 1.15 * charge * block_jump_factor + jump_boost;
    if forward > 0.0 {
        let (sin, cos) = yaw.to_radians().sin_cos();
        motion[0] -= 0.7 * sin * charge;
        motion[2] += 0.7 * cos * charge;
    }
    motion
}

pub fn ride(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    let (Some(v), Some(look), Some(body), Some(mobs)) =
        (mob.view(), rider.view(), rider.body(), MOBS.get())
    else {
        return;
    };
    if !controlling(mob, rider) {
        return;
    }
    let mut s = RiderState::load(mob);
    let keys = mobs.player_input(rider).unwrap_or(0);
    let sprint = s.accelerate || keys & PLAYER_INPUT_SPRINT != 0;
    let yaw = v.yaw + ((look.yaw - v.yaw + 180.0).rem_euclid(360.0) - 180.0) * 0.28;
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let forward = body.input[2] * if body.input[2] < 0.0 { 0.5 } else { 1.0 };
    let strafe = body.input[0];
    let in_water = wet(world, mob);
    let time = now();
    let input_locked = s.input_locked(time);
    s.vertical_input(in_water, input_locked);
    s.last_forward = tracked_rider_input(forward * if in_water { 1.0 } else { 0.9 }, input_locked);
    s.last_strafe = tracked_rider_input(strafe * if in_water { 0.6 } else { 0.5 }, input_locked);
    s.running = sprint;
    let mut motion = if in_water {
        let up = !input_locked && (s.ascend || keys & PLAYER_INPUT_JUMP != 0);
        let down = s.descend;
        let pitch = swim_pitch(s.key_pitch, up, down, look.pitch);
        swim_motion(
            v.motion,
            yaw,
            pitch,
            if input_locked {
                [0.0; 2]
            } else {
                [strafe * 0.6, forward]
            },
            [up, down, sprint],
        )
    } else {
        let speed = if sprint { 0.43 } else { 0.12 };
        let speed = speed * crate::hunger::speed_multiplier(taming::happiness(mob).unwrap_or(100));
        [
            (-sin * forward * 0.9 + cos * strafe * 0.5) * speed,
            v.motion[1],
            (cos * forward * 0.9 + sin * strafe * 0.5) * speed,
        ]
    };
    let locked = s.quake_locked(time) || s.active == Some(RiderAbility::Flex);
    let jumping = keys & PLAYER_INPUT_JUMP != 0;
    let released_power = mobs.take_riding_jump(mob, rider);
    if in_water {
        s.jump_started = None;
        s.airborne_ticks = 0;
        s.landed_until = 0;
    } else {
        s.track_landing(v.on_ground, time);
    }
    let can_jump =
        !in_water && !locked && v.on_ground && s.active.is_none() && s.jump_started.is_none();
    if let Some(power) = s.released_jump(jumping, can_jump, released_power, time) {
        motion = charged_jump_motion(motion, f64::from(yaw), forward, power, 1.0, 0.0);
        s.jump_started = Some(time);
        s.airborne_ticks = 0;
        s.landed_until = 0;
    }
    s.save(mob);
    let yaw = if locked { v.yaw } else { yaw };
    mob.change(&EntityChange {
        mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW | SET_MOTION,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        motion: if locked || s.active == Some(RiderAbility::Slither) {
            [0.0, motion[1], 0.0]
        } else {
            motion
        },
        ..Default::default()
    });
    rider.reset_fall_distance();
    mob.reset_fall_distance();
    mob.set_pitch(0.0);
    if let Some(ai) = MOB_AI.get() {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    rider_tick(world, mob);
}

fn swim_pitch(key_mode: bool, up: bool, down: bool, mouse: f32) -> f32 {
    if !key_mode {
        mouse
    } else if up {
        -25.0
    } else if down {
        25.0
    } else {
        0.0
    }
}

fn swim_visual_target(
    wet: bool,
    rider: Option<(bool, bool, bool, f32, bool)>,
    motion: [f64; 3],
) -> f32 {
    if !wet {
        return 0.0;
    }
    let pitch = if let Some((key_mode, up, down, mouse, moving)) = rider {
        if key_mode || moving {
            -swim_pitch(key_mode, up, down, mouse).to_radians()
        } else {
            0.0
        }
    } else {
        let horizontal = motion[0].hypot(motion[2]);
        if horizontal > 0.05 {
            motion[1].atan2(horizontal) as f32
        } else {
            0.0
        }
    };
    pitch.clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2)
}

fn blend_swim_pitch(current: f32, target: f32) -> f32 {
    let next = current + (target - current) * 0.35;
    if next.abs() < 0.001 { 0.0 } else { next }
}

pub(crate) fn visual_angles(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
) -> (f64, f64, f64) {
    let mut s = RiderState::load(mob);
    let passenger = MOBS.get().and_then(|m| m.passengers(mob).first().copied());
    let rider = passenger.and_then(|id| {
        ENTITIES
            .get()?
            .with_entity(world, id, |player| {
                let look = player.view()?;
                controlling(mob, player).then_some((
                    s.key_pitch,
                    s.ascend
                        || MOBS
                            .get()
                            .and_then(|m| m.player_input(player))
                            .is_some_and(|keys| keys & PLAYER_INPUT_JUMP != 0),
                    s.descend,
                    look.pitch,
                    s.last_forward.abs() > 0.01 || s.last_strafe.abs() > 0.01,
                ))
            })
            .flatten()
    });
    let target = if passenger.is_some() && rider.is_none() {
        0.0
    } else {
        swim_visual_target(wet(world, mob), rider, view.motion)
    };
    let pitch = blend_swim_pitch(s.swim_pitch_rad, target);
    if pitch != s.swim_pitch_rad {
        s.swim_pitch_rad = pitch;
        s.save(mob);
    }
    (-f64::from(pitch), 0.0, 0.0)
}

fn swim_motion(
    current: [f64; 3],
    yaw: f32,
    pitch: f32,
    input: [f64; 2],
    controls: [bool; 3],
) -> [f64; 3] {
    let [strafe, forward] = input;
    let [up, down, sprint] = controls;
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let (psin, pcos) = f64::from(pitch).to_radians().sin_cos();
    let dir = [
        -sin * pcos * forward + cos * strafe * 0.6,
        if up || down {
            0.0
        } else {
            -psin * forward * 0.65
        },
        cos * pcos * forward + sin * strafe * 0.6,
    ];
    let norm = length(dir);
    let speed = if sprint { 0.42 } else { 0.30 };
    let desired = if (forward.abs() > 0.01 || strafe.abs() > 0.01) && norm > 0.001 {
        dir.map(|d| d / norm * speed)
    } else {
        [0.0, current[1] * 0.9, 0.0]
    };
    // Server simulation uses the remote-instance drag.
    let mut motion = std::array::from_fn(|i| {
        (current[i] + (desired[i] - current[i]) * 0.28) * if i == 1 { 0.96 } else { 0.94 }
    });
    if up {
        motion[1] = (motion[1] + 0.10).min(0.36);
    } else if down {
        motion[1] = (motion[1] - 0.12).max(-0.36);
    }
    motion
}

impl RiderState {
    fn released_jump(
        &mut self,
        held: bool,
        eligible: bool,
        packet: Option<i32>,
        time: i64,
    ) -> Option<i32> {
        let pressed = held && !self.jump_held;
        self.jump_held = held;
        if !eligible {
            self.jump_charge_started = None;
            return None;
        }
        if let Some(power) = packet {
            self.jump_charge_started = None;
            return Some(power);
        }
        // A ravager carrier does not advertise horse jumping to vanilla clients.
        // Estimate the client charge curve from the observed jump-key duration.
        if pressed {
            self.jump_charge_started = Some(time);
        }
        if held {
            return None;
        }
        let started = self.jump_charge_started.take()?;
        let ticks = time.saturating_sub(started).saturating_sub(1).max(0);
        Some(if ticks < 10 {
            (ticks * 10) as i32
        } else {
            (80 + 20 / (ticks - 9)) as i32
        })
    }

    fn track_landing(&mut self, grounded: bool, time: i64) {
        if let Some(started) = self.jump_started {
            if !grounded {
                self.airborne_ticks = self.airborne_ticks.saturating_add(1);
            } else if self.airborne_ticks > 0 || time - started > 8 {
                if self.airborne_ticks >= 2 {
                    self.landed_until = time + 14;
                }
                self.jump_started = None;
                self.airborne_ticks = 0;
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct SitTransition {
    progress: f32,
    remaining: u8,
    down: bool,
}

impl SitTransition {
    fn load(mob: Entity<'_>) -> Self {
        mob.data(SIT_DATA)
            .and_then(|data| fastnbt::from_bytes(&data).ok())
            .unwrap_or_default()
    }

    fn tick(&mut self, ordered: bool, wet: bool, mounted: bool, sleep: Option<&str>) {
        if wet || mounted {
            *self = Self::default();
            return;
        }
        if let Some(clip) = sleep {
            self.progress = match clip {
                "sit_down" => (self.progress + 1.0).min(48.0),
                "sit_up" => (self.progress - 48.0 / 25.0).max(0.0),
                _ => 48.0,
            };
            self.remaining = 0;
            return;
        }
        self.remaining = self.remaining.saturating_sub(1);
        if ordered {
            if (self.progress == 0.0 || (self.remaining > 0 && !self.down))
                && !(self.remaining > 0 && self.down)
            {
                self.down = true;
                self.remaining = 48;
            }
            self.progress = (self.progress + 1.0).min(48.0);
        } else if self.progress > 0.0 {
            if (self.progress >= 48.0 || (self.remaining > 0 && self.down))
                && !(self.remaining > 0 && !self.down)
            {
                self.down = false;
                self.remaining = 25;
            }
            self.progress = (self.progress - 48.0 / 25.0).max(0.0);
        }
    }

    fn clip(self) -> Option<&'static str> {
        (self.remaining > 0).then_some(if self.down { "sit_down" } else { "sit_up" })
    }
}

pub(crate) fn sit_tick(mob: Entity<'_>, wet: bool) -> Option<&'static str> {
    let mut sit = SitTransition::load(mob);
    let before = sit;
    sit.tick(
        taming::order_name(mob) == "stay",
        wet,
        MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty()),
        crate::roost::sleep_clip(mob.id()),
    );
    if sit != before
        && let Ok(bytes) = fastnbt::to_bytes(&sit)
    {
        mob.set_data(SIT_DATA, &bytes);
    }
    sit.clip()
}

pub(crate) fn movement_clip(mob: Entity<'_>, view: EntityView, wet: bool) -> &'static str {
    let mounted = MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    let (input, running) = if mounted {
        let s = RiderState::load(mob);
        ([s.last_forward, s.last_strafe], s.running)
    } else {
        (
            [0.0; 2],
            MOB_AI.get().is_some_and(|ai| ai.target(mob).is_some()),
        )
    };
    if wet {
        swim_clip(view.motion, input)
    } else if !mounted && taming::order_name(mob) == "stay" {
        "sit"
    } else if (mounted && input[0].abs() + input[1].abs() > 0.05)
        || (!mounted && view.motion[0].hypot(view.motion[2]) > 0.035)
    {
        if running { "run" } else { "walk" }
    } else {
        "idle"
    }
}

fn swim_clip(motion: [f64; 3], input: [f64; 2]) -> &'static str {
    if motion.iter().map(|v| v * v).sum::<f64>() > 0.0025 || input.iter().any(|v| v.abs() > 0.02) {
        "swim"
    } else {
        "swim_idle"
    }
}

/// Ambient animation and cleanup when the controlling passenger dismounts.
pub fn rider_clip(mob: Entity<'_>) -> Option<&'static str> {
    let mut s = RiderState::load(mob);
    if MOBS.get().is_none_or(|m| m.passengers(mob).is_empty()) {
        if s.active.is_some()
            || s.tertiary.is_some()
            || s.ascend
            || s.descend
            || s.accelerate
            || s.key_pitch
            || s.jump_held
            || s.jump_charge_started.is_some()
            || s.jump_started.is_some()
            || s.landed_until != 0
        {
            if s.dismount(now())
                && let Some(v) = mob.view()
            {
                nudge(mob, v.yaw, 0.0);
            }
            s.save(mob);
        }
        return None;
    }
    if now() < s.landed_until {
        return Some("jump_landed");
    }
    if s.jump_started.is_some() {
        return Some("jump");
    }
    match s.active? {
        RiderAbility::Combat(Attack::Quake) => Some(if s.chain_at == 0 {
            "helheim_quake1"
        } else {
            "helheim_quake2"
        }),
        RiderAbility::Combat(a) => Some(a.clip(s.right, now() - s.started)),
        RiderAbility::Slither => Some("slither"),
        RiderAbility::Flex => Some("flex"),
    }
}

/// Tick mounted abilities within the controlling rider's movement goal.
fn rider_tick(world: World<'_>, mob: Entity<'_>) -> Option<&'static str> {
    let mut s = RiderState::load(mob);
    let a = s.active?;
    let t = now();
    let elapsed = t - s.started;
    let v = mob.view()?;
    let mounted = MOBS
        .get()
        .and_then(|m| m.passengers(mob).first().copied())
        .is_some_and(|id| {
            ENTITIES
                .get()
                .and_then(|e| e.with_entity(world, id, |player| controlling(mob, player)))
                == Some(true)
        });
    let duration = if a == RiderAbility::Combat(Attack::Quake) && s.chain_at != 0 {
        s.chain_at + 17
    } else {
        a.duration()
    };
    let interrupted = !mounted || (a != RiderAbility::Combat(Attack::Bite) && wet(world, mob));
    if !interrupted && a == RiderAbility::Combat(Attack::Quake) {
        // HelheimQuake refreshes the three-tick lock even on its final tick.
        s.refresh_quake_lock(t);
    }
    if interrupted
        || elapsed >= duration
        || (a == RiderAbility::Slither
            && (s.quake_locked(t)
                || crate::stun::goal(goal_phase::CAN_START, world, mob)
                || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0))
    {
        s.end(t);
        s.tertiary = None;
        s.save(mob);
        if a == RiderAbility::Slither {
            nudge(mob, v.yaw, 0.0);
        }
        return None;
    }
    let clip = match a {
        RiderAbility::Combat(attack) => {
            if attack == Attack::Quake {
                nudge(mob, v.yaw, 0.0);
                if elapsed == 18 {
                    execute(world, mob, attack, 18, v.yaw, &mut s.nudge);
                }
                if s.quake_chain(elapsed) {
                    s.chain_at = elapsed;
                    execute(world, mob, attack, 22, v.yaw, &mut s.nudge);
                }
                if s.chain_at != 0 && elapsed == s.chain_at + 7 {
                    execute(world, mob, attack, 29, v.yaw, &mut s.nudge);
                }
                if s.chain_at != 0 && elapsed == s.chain_at + 14 {
                    execute(world, mob, attack, 36, v.yaw, &mut s.nudge);
                }
                if s.chain_at != 0 {
                    "helheim_quake2"
                } else {
                    "helheim_quake1"
                }
            } else {
                if attack == Attack::Bite {
                    if bite_hit_due(elapsed, &mut s.bite_hit) {
                        hit(world, mob, attack, bite_spec(), false);
                    }
                } else {
                    execute(world, mob, attack, elapsed, v.yaw, &mut s.nudge);
                }
                attack.clip(s.right, elapsed)
            }
        }
        RiderAbility::Slither => {
            nudge(mob, v.yaw, slither_speed(elapsed));
            if (22..67).contains(&elapsed) {
                slither_contact(world, mob, &mut s, t, v);
            }
            "slither"
        }
        RiderAbility::Flex => {
            nudge(mob, v.yaw, 0.0);
            "flex"
        }
    };
    s.save(mob);
    Some(clip)
}

fn turn(mob: Entity<'_>, view: EntityView, delta: [f64; 3], degrees: f32) -> f32 {
    if delta[0].hypot(delta[2]) < 1e-6 {
        return view.yaw;
    }
    let wanted = delta[2].atan2(delta[0]).to_degrees() as f32 - 90.0;
    let yaw = approach_yaw(view.yaw, wanted, degrees);
    mob.change(&EntityChange {
        mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..Default::default()
    });
    yaw
}

fn approach_yaw(current: f32, wanted: f32, degrees: f32) -> f32 {
    current + ((wanted - current + 180.0).rem_euclid(360.0) - 180.0).clamp(-degrees, degrees)
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(view), Some(body)) = (MOB_AI.get(), mob.view(), mob.body()) else {
        return false;
    };
    let target = ai
        .target(mob)
        .and_then(|id| locate(world, mob, id).map(|t| (id, t)));
    let mut s = State::load(mob);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            eligible(mob) && (target.is_some() || s.active.is_some())
        }
        goal_phase::STOP => {
            if s.active == Some(Attack::Bite) {
                s.cooldown[Attack::Bite as usize] = now() + BITE_COOLDOWN;
            }
            s.active = None;
            s.kite = 0;
            s.clear_combo();
            s.save(mob);
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let t = now();
            let swimming = wet(world, mob);
            if let Some(a) = s.active {
                let elapsed = t - s.started;
                if elapsed >= a.pacing().0 || (a != Attack::Bite && swimming) {
                    if a == Attack::Bite {
                        s.cooldown[Attack::Bite as usize] = t + BITE_COOLDOWN;
                    }
                    s.active = None;
                    s.save(mob);
                } else {
                    if a != Attack::Bite {
                        ai.stop(mob);
                    }
                    if a == Attack::Precise
                        && elapsed > 0
                        && elapsed <= 100
                        && let Some((_, (v, _, _))) = target
                    {
                        let delta = sub(v.position, view.position);
                        let yaw = turn(mob, view, delta, 10.0);
                        let wanted = delta[2].atan2(delta[0]).to_degrees() as f32 - 90.0;
                        if delta[0].hypot(delta[2]) >= 0.001 {
                            mob.change(&EntityChange {
                                mask: SET_HEAD_YAW,
                                head_yaw: approach_yaw(view.head_yaw, wanted, 15.0),
                                ..Default::default()
                            });
                            ai.look_at(mob, v.position);
                            s.nudge.yaw = yaw;
                        }
                    }
                    if a == Attack::Bite {
                        if bite_hit_due(elapsed, &mut s.bite_hit) {
                            direct_bite(world, mob, target.map(|(id, _)| id));
                        }
                    } else {
                        execute(world, mob, a, elapsed, s.yaw, &mut s.nudge);
                    }
                    s.save(mob);
                    return false;
                }
            }
            let Some((id, (at, target_body, (health, max)))) = target else {
                s.clear_combo();
                s.save(mob);
                return false;
            };
            let delta = sub(at.position, view.position);
            let g = gap(view, at, width(body), width(target_body));
            let visible = sight(world, mob, id);
            let (uuid, frozen, target_on_ground) = ENTITIES
                .get()
                .and_then(|entities| {
                    entities.with_entity(world, id, |target| {
                        (
                            MOBS.get()
                                .and_then(|mobs| mobs.uuid(target))
                                .map(|uuid| uuid.map(|byte| byte as i8)),
                            target.can_freeze() == Some(true)
                                && target
                                    .ticks_frozen()
                                    .is_some_and(|ticks| ticks >= FREEZE_THRESHOLD),
                            target.vehicle().is_none()
                                && !wet(world, target)
                                && target.flags() & moddedmc_api::entities::ENTITY_FLYING == 0,
                        )
                    })
                })
                .unwrap_or_default();
            if swimming {
                s.clear_combo();
            } else {
                s.arm_combo(uuid, frozen, t);
            }
            ai.look_at(mob, at.position);
            let yaw = turn(mob, view, delta, if swimming { 8.0 } else { 12.0 });
            let (anchor, anchor_width) =
                crate::swim_route::ground_anchor(world, id, at.position, width(target_body));
            let movement_gap = (crate::flight::length_squared(sub(anchor, view.position)).sqrt()
                - (width(body) + anchor_width) * 0.5)
                .max(0.0);
            if crate::swim_route::chase(world, mob, view, anchor, 0.30) {
            } else if movement_gap > 6.0 || !visible {
                if t % 5 == 0 || !ai.navigating(mob) {
                    ai.walk_to(mob, anchor, 1.45);
                }
            } else {
                ai.stop(mob);
            }
            s.kite = if visible && g > 7.5 {
                (s.kite + 1).min(100)
            } else {
                (s.kite - 2).max(0)
            };
            let dir = horizontal(delta, forward(yaw));
            let retreat = dot(dir, at.motion);
            let lateral = (at.motion[0] - dir[0] * retreat).hypot(at.motion[2] - dir[2] * retreat);
            let facing = dot(dir, forward(yaw));
            let mut snapshot = Snapshot {
                gap: g,
                facing,
                enemies: 1,
                health,
                ratio: health / max.max(1.0),
                kite: s.kite,
                retreat,
                lateral,
                grounded: target_on_ground
                    && at.motion[1] <= 0.08
                    && (at.on_ground
                        || !crate::flight::clear_body(world, target_body, [0.0, -0.12, 0.0])),
                clear_lane: false,
                frozen,
            };
            if !swimming && visible && (4.0..=8.0).contains(&g) {
                snapshot.clear_lane = clear_lane(mob, body, dir, g);
            }
            let combo = s.combo_action(
                uuid,
                t,
                visible,
                sweep_grounded(world, mob, view),
                &snapshot,
            );
            let attack = if let Some(action) = combo {
                action
            } else if !visible
                || t < s.decision
                || (!swimming && !view.on_ground && !sweep_grounded(world, mob, view))
            {
                None
            } else {
                s.decision = t + 6;
                if swimming {
                    (g <= BITE_RANGE && s.ready(Attack::Bite, t)).then_some(Attack::Bite)
                } else {
                    snapshot.enemies = engaged(world, mob, id, body);
                    choose(&s, t, &snapshot)
                }
            };
            if let Some(a) = attack.filter(|a| {
                if matches!(
                    *a,
                    Attack::Sweep
                        | Attack::Gungnir
                        | Attack::Precise
                        | Attack::Quake
                        | Attack::Slam
                        | Attack::Swipe
                ) {
                    sweep_grounded(world, mob, view)
                } else {
                    swimming || view.on_ground
                }
            }) {
                s.begin(a, t, yaw);
                if a == Attack::Quake {
                    s.reserve_combo(uuid);
                }
                sound(world, mob, a, 0);
                if a != Attack::Bite {
                    ai.stop(mob);
                }
            }
            s.save(mob);
            false
        }
        _ => false,
    }
}

fn engaged(world: World<'_>, mob: Entity<'_>, primary: i32, body: EntityBody) -> usize {
    let (Some(entities), Some(ai)) = (ENTITIES.get(), MOB_AI.get()) else {
        return 1;
    };
    entities
        .entities_in(
            world,
            inflate(body.min, [-18.0, -6.0, -18.0]),
            inflate(body.max, [18.0, 6.0, 18.0]),
            mob.id(),
        )
        .into_iter()
        .filter(|&id| {
            entities
                .with_entity(world, id, |e| {
                    hostile(world, mob, e)
                        && (id == primary
                            || ai.target(e) == Some(mob.id())
                            || ai
                                .last_hurt_by(e)
                                .is_some_and(|(attacker, _)| attacker == mob.id()))
                })
                .unwrap_or(false)
        })
        .count()
        .max(1)
}
fn inflate(v: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| v[i] + by[i])
}

fn push(target: Entity<'_>, direction: [f64; 3], strength: f64, lift: f64) {
    if let Some(v) = target.view() {
        target.change(&EntityChange {
            mask: SET_MOTION,
            motion: inflate(
                v.motion,
                [direction[0] * strength, lift, direction[2] * strength],
            ),
            ..Default::default()
        });
    }
}

fn frost_ticks(current: i32, duration: i32) -> i32 {
    current.max(FREEZE_THRESHOLD.saturating_add(duration.max(1).saturating_mul(2)))
}

fn snow_particle(at: [f64; 3], body: EntityBody, random: [f64; 4]) -> ([f64; 3], [f64; 3], f32) {
    let angle = random[0] * std::f64::consts::TAU;
    let vertical = random[1] * std::f64::consts::FRAC_PI_4;
    let direction = [angle.cos(), vertical, angle.sin()];
    let direction = direction.map(|v| v / length(direction));
    let radius = (width(body) * 0.3).max(0.25);
    let position = [
        at[0] + direction[0] * radius,
        at[1] + (body.max[1] - body.min[1]) * (0.25 + random[3] * 0.5),
        at[2] + direction[2] * radius,
    ];
    (position, direction, (0.12 + random[2] * 0.28) as f32)
}

/// AtroxiiaFrostImpact.apply.
fn frost(world: World<'_>, target: Entity<'_>, ticks: i32, particles: bool) {
    if !crate::dragon_config::enabled("atroxiia", "frost_impact") {
        return;
    }
    let ticks = ticks.max(1);
    target.add_effect("minecraft:slowness", ticks, 6, false, true);
    target.add_effect("minecraft:weakness", ticks, 1, false, true);
    if target.can_freeze() == Some(true)
        && let Some(current) = target.ticks_frozen()
    {
        target.set_ticks_frozen(frost_ticks(current, ticks));
    }
    if particles
        && let (Some(e), Some(v), Some(body)) = (EFFECTS.get(), target.view(), target.body())
    {
        for _ in 0..28 {
            let (position, direction, speed) = snow_particle(
                v.position,
                body,
                std::array::from_fn(|_| crate::ai::random(1_000_000) as f64 / 1_000_000.0),
            );
            e.particles(world, "minecraft:snowflake", position, direction, speed, 0);
        }
    }
    if MOBS.get().and_then(|m| m.kind(target)) == Some(crate::CINDERVANE) {
        crate::combat::suppress_fire(target);
    }
}

fn forward_hit(
    origin: [f64; 3],
    dir: [f64; 3],
    body: EntityBody,
    range: f64,
    inflate: f64,
    close: f64,
    angle: f64,
) -> bool {
    let delta = nearest_delta(origin, body);
    let dist = length(delta);
    if dist > range + inflate {
        return false;
    }
    if dist <= close {
        return true;
    }
    let cosine = dot(delta, dir) / dist;
    cosine > 0.0 && (cosine >= angle.to_radians().cos() || dist < range * 0.35)
}

fn nearest_delta(origin: [f64; 3], body: EntityBody) -> [f64; 3] {
    std::array::from_fn(|i| origin[i].clamp(body.min[i], body.max[i]) - origin[i])
}

fn look_direction(view: EntityView) -> [f64; 3] {
    let (s, c) = f64::from(view.pitch).to_radians().sin_cos();
    let f = forward(view.yaw);
    [f[0] * c, -s, f[2] * c]
}

fn forward_attack_origin(
    position: [f64; 3],
    body: EntityBody,
    direction: [f64; 3],
    yaw: f32,
    extra_offset: f64,
) -> [f64; 3] {
    // DragonMeleeGeometry falls back to dragon yaw when horizontal length squared is tiny.
    let horizontal = sweep_direction(direction, yaw);
    let offset = width(body) * 0.35 + extra_offset;
    inflate(
        position,
        [
            horizontal[0] * offset,
            (body.max[1] - body.min[1]) * 0.52,
            horizontal[2] * offset,
        ],
    )
}

#[derive(Clone, Copy)]
struct Hit {
    range: f64,
    horizontal: f64,
    vertical: f64,
    angle: f64,
    damage: f32,
    push: f64,
    lift: f64,
    stun: i32,
}
fn bite_spec() -> Hit {
    Hit {
        range: BITE_RANGE,
        horizontal: 3.0,
        vertical: 2.75,
        angle: 95.0,
        damage: 10.0,
        push: 0.2,
        lift: 0.05,
        stun: 0,
    }
}

fn direct_bite(world: World<'_>, mob: Entity<'_>, target: Option<i32>) {
    let (Some(id), Some(ai), Some(v), Some(b), Some(entities)) =
        (target, MOB_AI.get(), mob.view(), mob.body(), ENTITIES.get())
    else {
        return;
    };
    entities.with_entity(world, id, |e| {
        if !hostile(world, mob, e)
            || e.is_attackable() != Some(true)
            || MOBS.get().is_some_and(|m| m.allied(mob, e))
        {
            return;
        }
        let (Some(at), Some(body)) = (e.view(), e.body()) else {
            return;
        };
        let spec = bite_spec();
        if gap(v, at, width(b), width(body)) <= spec.range {
            ai.attack(
                world,
                mob,
                id,
                crate::dragon_config::damage("atroxiia", "underwater_bite", spec.damage)
                    * crate::hunger::melee_multiplier(mob),
            );
            push(e, look_direction(v), spec.push, spec.lift);
        }
    });
}
fn hit(world: World<'_>, mob: Entity<'_>, attack: Attack, mut spec: Hit, pull: bool) {
    let key = match attack {
        Attack::Sweep => "devastating_sweep",
        Attack::Quake => "helheim_quake",
        Attack::Gungnir => "gungnir_stab",
        Attack::Precise => "precise_strike",
        Attack::Slam => "slam",
        Attack::Swipe => "swipe",
        Attack::Bite => "underwater_bite",
    };
    spec.damage = crate::dragon_config::damage("atroxiia", key, spec.damage);
    let (Some(entities), Some(ai), Some(v), Some(body)) =
        (ENTITIES.get(), MOB_AI.get(), mob.view(), mob.body())
    else {
        return;
    };
    let radial = matches!(attack, Attack::Sweep | Attack::Quake);
    let dir = if matches!(
        attack,
        Attack::Bite | Attack::Precise | Attack::Slam | Attack::Swipe
    ) {
        let aim = MOBS
            .get()
            .and_then(|m| m.passengers(mob).first().copied())
            .and_then(|id| {
                entities
                    .with_entity(world, id, |rider| rider.view())
                    .flatten()
            })
            .unwrap_or(v);
        look_direction(aim)
    } else if attack == Attack::Gungnir {
        forward(v.body_yaw)
    } else {
        forward(v.yaw)
    };
    let horizontal_dir = horizontal(dir, forward(v.yaw));
    let origin = forward_attack_origin(
        v.position,
        body,
        dir,
        v.yaw,
        if attack == Attack::Gungnir { 1.0 } else { 0.0 },
    );
    let end = inflate(origin, dir.map(|d| d * spec.range));
    let (min, max) = if radial {
        (
            inflate(body.min, [-spec.range, -spec.vertical, -spec.range]),
            inflate(body.max, [spec.range, spec.vertical, spec.range]),
        )
    } else {
        (
            std::array::from_fn(|i| {
                origin[i].min(end[i])
                    - if i == 1 {
                        spec.vertical
                    } else {
                        spec.horizontal
                    }
            }),
            std::array::from_fn(|i| {
                origin[i].max(end[i])
                    + if i == 1 {
                        spec.vertical
                    } else {
                        spec.horizontal
                    }
            }),
        )
    };
    let mut candidates = entities.entities_in(world, min, max, mob.id());
    if matches!(
        attack,
        Attack::Gungnir | Attack::Precise | Attack::Slam | Attack::Swipe | Attack::Bite
    ) {
        let mut distances = std::collections::HashMap::new();
        for &id in &candidates {
            let distance = entities
                .with_entity(world, id, |e| {
                    e.body().map(|b| length(nearest_delta(origin, b)))
                })
                .flatten()
                .unwrap_or(f64::INFINITY);
            distances.insert(id, distance);
        }
        candidates.sort_by(|a, b| distances[a].total_cmp(&distances[b]));
    }
    for id in candidates {
        entities.with_entity(world, id, |target| {
            let (Some(at), Some(b)) = (target.view(), target.body()) else {
                return;
            };
            if !hostile(world, mob, target)
                || (matches!(
                    attack,
                    Attack::Sweep
                        | Attack::Quake
                        | Attack::Gungnir
                        | Attack::Precise
                        | Attack::Slam
                        | Attack::Swipe
                        | Attack::Bite
                ) && (target.is_attackable() != Some(true)
                    || MOBS.get().is_some_and(|m| m.allied(mob, target))))
            {
                return;
            }
            let delta = if attack == Attack::Sweep {
                sweep_delta(body, b)
            } else {
                sub(at.position, v.position)
            };
            let valid = match attack {
                Attack::Sweep => delta[0].hypot(delta[2]) <= spec.range,
                Attack::Quake => length(delta) <= spec.range,
                Attack::Gungnir => true,
                _ => forward_hit(
                    origin,
                    dir,
                    b,
                    spec.range,
                    spec.horizontal,
                    if attack == Attack::Bite {
                        BITE_CLOSE_RANGE
                    } else {
                        spec.range * 0.45
                    },
                    spec.angle,
                ),
            };
            if !valid {
                return;
            }
            if pull {
                let toward = sub(v.position, at.position);
                if toward[0].hypot(toward[2]) >= 0.001 {
                    push(target, horizontal(toward, horizontal_dir), 1.0, 0.12);
                }
                return;
            }
            let damaged = if attack == Attack::Gungnir {
                target.hurt("minecraft:magic", spec.damage)
            } else {
                ai.attack(
                    world,
                    mob,
                    id,
                    spec.damage * crate::hunger::melee_multiplier(mob),
                )
            };
            if attack == Attack::Quake && !damaged {
                return;
            }
            if matches!(attack, Attack::Quake | Attack::Gungnir | Attack::Precise) {
                frost(world, target, spec.stun, attack != Attack::Quake);
            }
            if spec.push != 0.0 || spec.lift != 0.0 {
                push(
                    target,
                    if attack == Attack::Sweep {
                        sweep_direction(delta, v.yaw)
                    } else if attack == Attack::Quake {
                        if delta[0].hypot(delta[2]) < 0.01 {
                            horizontal(look_direction(v), forward(v.yaw))
                        } else {
                            horizontal(delta, forward(v.yaw))
                        }
                    } else if attack == Attack::Precise {
                        horizontal_dir
                    } else {
                        dir
                    },
                    spec.push,
                    spec.lift,
                );
            }
        });
    }
}

const FROST_COLUMN: usize = 12; // feet - 10 through feet + 1
const FROST_BATCH: usize = FROST_COLUMN * 256; // below the host's 4096-block limit

fn frost_radius(level: i32) -> i32 {
    2_i32.saturating_add(level.max(0)).min(84)
}

fn frost_positions(c: Pos, radius: i32) -> Vec<Pos> {
    let mut positions = Vec::new();
    for x in -radius..=radius {
        for z in -radius..=radius {
            if x * x + z * z > radius * radius {
                continue;
            }
            for y in -10..=1 {
                positions.push(Pos {
                    x: c.x + x,
                    y: c.y + y,
                    z: c.z + z,
                });
            }
        }
    }
    positions
}

fn frost_surface(states: &[u32; FROST_COLUMN], water: u32, air: &[u32]) -> Option<usize> {
    (0..FROST_COLUMN - 1)
        .rev()
        .find(|&i| states[i] == water && air.contains(&states[i + 1]))
}

/// AtroxiiaFrostWalker: freeze the uppermost exposed source per column.
fn freeze_water(world: World<'_>, mob: Entity<'_>, level: i32) {
    let Some(content) = CONTENT.get() else { return };
    let (Some(water), Some(ice), Some(v), Some(body)) = (
        content.state("minecraft:water[level=0]"),
        content.state("minecraft:ice"),
        mob.view(),
        mob.body(),
    ) else {
        return;
    };
    let air: Vec<_> = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .into_iter()
        .filter_map(|name| content.state(name))
        .collect();
    let c = crate::flight::cell([v.position[0], body.min[1], v.position[2]]);
    let positions = frost_positions(c, frost_radius(level));
    for batch in positions.chunks(FROST_BATCH) {
        let mut states = vec![0; batch.len()];
        if !world.read(batch, &mut states) {
            continue;
        }
        let mut updates = Vec::new();
        for (ps, ss) in batch
            .as_chunks::<FROST_COLUMN>()
            .0
            .iter()
            .zip(states.as_chunks::<FROST_COLUMN>().0)
        {
            if let Some(i) = frost_surface(ss, water, &air) {
                updates.push(BlockUpdate {
                    position: ps[i],
                    state: ice,
                    flags: UPDATE_ALL,
                });
            }
        }
        world.write(&updates);
    }
}

fn nudge(mob: Entity<'_>, yaw: f32, speed: f64) {
    if let Some(v) = mob.view() {
        let d = forward(yaw);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [d[0] * speed, v.motion[1], d[2] * speed],
            ..Default::default()
        });
    }
}

/// The Java nudge stores the initial integrated-distance speed and a fixed direction.
#[derive(Default, Deserialize, Serialize)]
struct StrikeNudge {
    ticks: i32,
    speed: f64,
    yaw: f32,
}

fn strike_nudge_at(attack: Attack, age: i64) -> Option<(i32, f64)> {
    match (attack, age) {
        (Attack::Gungnir, 12) => Some((4, 2.0)),
        (Attack::Gungnir, 17) => Some((7, 8.0)),
        (Attack::Precise, 11 | 39 | 53) => Some((5, 5.0)),
        _ => None,
    }
}

impl StrikeNudge {
    fn begin(&mut self, ticks: i32, distance: f64, yaw: f32) {
        self.ticks = ticks;
        self.speed = distance * (1.0 - 0.78) / (1.0 - 0.78_f64.powi(ticks));
        self.yaw = yaw;
    }

    fn step(&mut self) -> Option<[f64; 3]> {
        if self.ticks <= 0 {
            return None;
        }
        self.ticks -= 1;
        Some(forward(self.yaw).map(|d| d * self.speed))
    }
}

/// Ability tracks from the seven Atroxiia ability classes. Slither is rider-only.
fn execute(
    world: World<'_>,
    mob: Entity<'_>,
    a: Attack,
    t: i64,
    yaw: f32,
    strike: &mut StrikeNudge,
) {
    let mounted = MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    if a == Attack::Gungnir && !mounted {
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            ..Default::default()
        });
    }
    if let Some((ticks, distance)) = strike_nudge_at(a, t)
        && let Some(v) = mob.view()
        && (a == Attack::Gungnir || sweep_grounded(world, mob, v))
    {
        strike.begin(ticks, distance, v.yaw);
        if mounted {
            push(mob, forward(strike.yaw), strike.speed, 0.0);
        }
    }
    execute_impact(world, mob, a, t);
    if let Some(delta) = strike.step() {
        mob.move_by(delta);
        if let Some(v) = mob.view() {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: if mounted {
                    inflate(v.motion, delta)
                } else {
                    [0.0, v.motion[1], 0.0]
                },
                ..Default::default()
            });
        }
    }
}

fn execute_impact(world: World<'_>, mob: Entity<'_>, a: Attack, t: i64) {
    if let Some((intensity, hold)) = match (a, t) {
        (Attack::Quake, 18) => Some((0.55, 6)),
        (Attack::Quake, 36) => Some((1.1, 10)),
        (Attack::Precise, 64) => Some((0.75, 8)),
        _ => None,
    } && let Some(effects) = crate::EFFECTS.get()
    {
        crate::config::screen_shake(effects, world, mob.id(), 20.0, intensity, hold, 0.18);
    }
    if a == Attack::Quake {
        crate::particles::quake(world, mob, t);
        if t == 29 {
            // shortcut: the original client handles event 85 as an animated tail-tip
            // flash; the companion still needs a renderer for this custom event.
            mob.broadcast_event(85);
        }
    }
    let spec = match (a, t) {
        (Attack::Slam, 10) => Hit {
            range: 5.5,
            horizontal: 4.0,
            vertical: 4.0,
            angle: 100.0,
            damage: 16.0,
            push: 0.45,
            lift: 0.18,
            stun: 0,
        },
        (Attack::Swipe, 13) => Hit {
            range: 6.0,
            horizontal: 4.5,
            vertical: 3.5,
            angle: 115.0,
            damage: 12.0,
            push: 0.3,
            lift: 0.1,
            stun: 0,
        },
        (Attack::Sweep, 10) => Hit {
            range: 12.0,
            horizontal: 12.0,
            vertical: 6.0,
            angle: 180.0,
            damage: 13.0,
            push: crate::dragon_config::ability_number(
                "atroxiia",
                "devastating_sweep",
                "knockback",
                1.65,
            ),
            lift: 0.32,
            stun: 0,
        },
        (Attack::Precise, 11 | 25 | 45 | 64) => Hit {
            range: 8.5,
            horizontal: 10.5,
            vertical: 10.5,
            angle: 100.0,
            damage: 10.0,
            push: crate::dragon_config::ability_number(
                "atroxiia",
                "precise_strike",
                "knockback",
                0.75,
            ),
            lift: 0.16,
            stun: ((108 - t) as i32).saturating_add(crate::dragon_config::ability_number(
                "atroxiia",
                "precise_strike",
                "stun_duration_ticks",
                40.0,
            ) as i32),
        },
        (Attack::Gungnir, 17) => Hit {
            range: 20.0,
            horizontal: 3.0,
            vertical: 4.0,
            angle: 180.0,
            damage: 40.0,
            push: 0.0,
            lift: 0.0,
            stun: 60,
        },
        (Attack::Quake, 18 | 36) => Hit {
            range: 20.0,
            horizontal: 20.0,
            vertical: 6.0,
            angle: 180.0,
            damage: 25.0,
            push: if t == 18 {
                crate::dragon_config::ability_number("atroxiia", "helheim_quake", "knockback", 0.75)
            } else {
                crate::dragon_config::ability_number(
                    "atroxiia",
                    "helheim_quake",
                    "secondary_knockback",
                    1.8,
                )
            },
            lift: if t == 18 { 0.2 } else { 0.5 },
            stun: crate::dragon_config::ability_number(
                "atroxiia",
                "helheim_quake",
                "stun_duration_ticks",
                100.0,
            ) as i32,
        },
        (Attack::Quake, 22) => {
            sound(world, mob, a, 22);
            return;
        }
        _ => return,
    };
    if a == Attack::Quake && t == 18 {
        freeze_water(world, mob, 10);
    }
    hit(world, mob, a, spec, a == Attack::Precise && t == 25);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charged_jump_uses_java_power_curve_and_forward_boost() {
        let close = |actual: f64, expected: f64| {
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
        };
        for (power, charge) in [
            (-1, 0.4),
            (0, 0.4),
            (45, 0.6),
            (89, 0.4 + 0.4 * 89.0 / 90.0),
            (90, 1.0),
            (100, 1.0),
        ] {
            let motion = charged_jump_motion([0.2, -0.5, 0.3], 90.0, 1.0, power, 0.5, 0.2);
            close(motion[0], 0.2 - 0.7 * charge);
            close(motion[1], 1.15 * charge * 0.5 + 0.2);
            close(motion[2], 0.3);
        }
        for forward in [0.0, -1.0] {
            assert_eq!(
                charged_jump_motion([0.2, 0.0, 0.3], 0.0, forward, 100, 1.0, 0.0),
                [0.2, 1.15, 0.3]
            );
        }
    }

    #[test]
    fn vertical_keys_clear_on_land_and_during_control_lock() {
        let mut s = RiderState {
            ascend: true,
            descend: true,
            ..Default::default()
        };
        s.vertical_input(true, false);
        assert!(s.ascend && s.descend);
        s.vertical_input(false, false);
        assert!(!s.ascend && !s.descend);
        s.ascend = true;
        s.descend = true;
        s.vertical_input(true, true);
        assert!(!s.ascend && !s.descend);
    }

    #[test]
    fn rider_animation_input_respects_deadzone_and_control_lock() {
        assert!(tracked_rider_input(0.02, false).abs() < 1e-9);
        assert!(tracked_rider_input(-0.02, false).abs() < 1e-9);
        assert!((tracked_rider_input(-0.5, false) + 0.5).abs() < 1e-9);
        assert!((tracked_rider_input(1.5, false) - 1.0).abs() < 1e-9);
        assert!(tracked_rider_input(1.0, true).abs() < 1e-9);
    }

    #[test]
    fn swim_visual_pitch_tracks_rider_or_velocity_and_eases_to_zero() {
        let target = swim_visual_target(true, None, [0.1, 0.1, 0.0]);
        assert!((target - std::f32::consts::FRAC_PI_4).abs() < 1e-6);
        assert!(swim_visual_target(true, None, [0.05, 1.0, 0.0]).abs() < 1e-6);
        let target = swim_visual_target(true, Some((true, true, false, 60.0, false)), [0.0; 3]);
        assert!((target - 25_f32.to_radians()).abs() < 1e-6);
        assert!(
            swim_visual_target(true, Some((false, false, false, 60.0, false)), [0.0; 3]).abs()
                < 1e-6
        );
        assert!((blend_swim_pitch(0.0, target) - target * 0.35).abs() < 1e-6);
        assert!((blend_swim_pitch(target, 0.0) - target * 0.65).abs() < 1e-6);
        assert!(blend_swim_pitch(0.001, 0.0).abs() < 1e-6);
    }

    #[test]
    fn swimming_uses_source_deadzone_drag_and_pitch_modes() {
        assert_eq!(swim_pitch(false, true, false, 60.0), 60.0);
        assert_eq!(swim_pitch(true, true, true, 60.0), -25.0);
        assert_eq!(swim_pitch(true, false, false, 60.0), 0.0);
        let idle = swim_motion([0.0, 0.2, 0.0], 0.0, 0.0, [0.005, 0.005], [false; 3]);
        assert!((idle[1] - 0.186624).abs() < 1e-9);
        assert_eq!(idle[0], 0.0);
        assert_eq!(idle[2], 0.0);
        let sprint = swim_motion([0.0; 3], 0.0, 0.0, [0.0, 1.0], [false, false, true]);
        assert!((sprint[2] - 0.42 * 0.28 * 0.94).abs() < 1e-9);
        assert_eq!(swim_clip([0.0; 3], [0.0; 2]), "swim_idle");
        assert_eq!(swim_clip([0.0, 0.051, 0.0], [0.0; 2]), "swim");
        assert_eq!(swim_clip([0.0; 3], [0.0, 0.021]), "swim");
    }

    #[test]
    fn released_jump_prefers_packet_and_handles_key_only_carriers() {
        let mut s = RiderState::default();
        assert_eq!(s.released_jump(true, true, None, 10), None);
        assert_eq!(s.released_jump(false, true, None, 15), Some(40));
        assert_eq!(s.released_jump(false, true, None, 16), None);
        assert_eq!(s.released_jump(true, true, None, 20), None);
        assert_eq!(s.released_jump(false, true, None, 31), Some(100));
        assert_eq!(s.released_jump(true, true, None, 40), None);
        assert_eq!(s.released_jump(false, true, Some(0), 45), Some(0));
        assert_eq!(s.released_jump(false, true, None, 46), None);
        assert_eq!(s.released_jump(true, true, None, 50), None);
        assert_eq!(s.released_jump(true, false, None, 51), None);
        assert_eq!(s.released_jump(false, true, None, 52), None);
        assert_eq!(s.released_jump(false, false, Some(90), 53), None);
    }

    #[test]
    fn jump_landing_requires_two_airborne_ticks_and_expires() {
        let mut s = RiderState {
            jump_started: Some(10),
            ..Default::default()
        };
        s.track_landing(false, 11);
        s.track_landing(false, 12);
        s.track_landing(true, 13);
        assert_eq!(s.landed_until, 27);
        assert_eq!(s.jump_started, None);
        s.jump_started = Some(30);
        s.track_landing(true, 39);
        assert_eq!(s.jump_started, None);
        s.jump_started = Some(40);
        s.track_landing(false, 41);
        s.track_landing(true, 42);
        assert_eq!(s.landed_until, 27);
    }
    #[test]
    fn underwater_bite_hits_once_in_either_active_tick_and_recovers() {
        let mut ai = State::default();
        ai.begin(Attack::Bite, 100, 0.0);
        assert!(!bite_hit_due(8, &mut ai.bite_hit));
        assert!(bite_hit_due(9, &mut ai.bite_hit));
        assert!(!bite_hit_due(9, &mut ai.bite_hit));
        assert!(!bite_hit_due(10, &mut ai.bite_hit));
        assert!(!ai.ready(Attack::Bite, 130));
        assert!(ai.ready(Attack::Bite, 131));
        ai.begin(Attack::Bite, 131, 0.0);
        assert!(bite_hit_due(10, &mut ai.bite_hit));

        let mut rider = RiderState::default();
        let bite = RiderAbility::Combat(Attack::Bite);
        assert_eq!(bite.duration(), 19);
        assert!(rider.begin(bite, 100));
        assert!(bite_hit_due(10, &mut rider.bite_hit));
        assert!(!bite_hit_due(10, &mut rider.bite_hit));
        rider.end(119);
        assert!(!rider.begin(bite, 130));
        assert!(rider.begin(bite, 131));
        assert!(!bite_hit_due(11, &mut rider.bite_hit));
        assert!(!rider.bite_hit);
        assert_eq!(attack_audio(Attack::Bite, 0), Some((1.0, 20)));
        assert_eq!(Attack::Bite.clip(false, 0), "underwater_bite");
    }

    #[test]
    fn underwater_bite_forward_geometry_matches_source() {
        let spec = bite_spec();
        let point = |z| EntityBody {
            min: [0.0, 0.0, z],
            max: [0.0, 0.0, z],
            ..Default::default()
        };
        let hit = |z| {
            forward_hit(
                [0.0; 3],
                [0.0, 0.0, 1.0],
                point(z),
                spec.range,
                spec.horizontal,
                BITE_CLOSE_RANGE,
                spec.angle,
            )
        };
        assert!(hit(-2.5));
        assert!(!hit(-2.51));
        assert!(hit(8.0));
        assert!(!hit(8.01));
    }
    #[test]
    fn strike_nudge_tracks_release_speed_and_duration() {
        for (attack, age, ticks, distance) in [
            (Attack::Gungnir, 12, 4, 2.0),
            (Attack::Gungnir, 17, 7, 8.0),
            (Attack::Precise, 11, 5, 5.0),
            (Attack::Precise, 39, 5, 5.0),
            (Attack::Precise, 53, 5, 5.0),
        ] {
            assert_eq!(strike_nudge_at(attack, age), Some((ticks, distance)));
            let mut nudge = StrikeNudge::default();
            nudge.begin(ticks, distance, 90.0);
            let mut integrated = 0.0;
            for tick in 0..ticks {
                let motion = nudge.step().unwrap();
                assert!(motion[0] < 0.0 && motion[2].abs() < 1e-6);
                integrated += length(motion) * 0.78_f64.powi(tick);
            }
            assert!((integrated - distance).abs() < 1e-9);
            assert_eq!(nudge.step(), None);
        }
        assert_eq!(strike_nudge_at(Attack::Precise, 25), None);
    }

    #[test]
    fn attack_sounds_follow_the_entity_for_the_release_lifetime() {
        assert_eq!(attack_audio(Attack::Slam, 0), Some((1.0, 30)));
        assert_eq!(attack_audio(Attack::Swipe, 0), Some((1.0, 30)));
        assert_eq!(attack_audio(Attack::Gungnir, 0), Some((1.0, 60)));
        assert_eq!(attack_audio(Attack::Precise, 0), Some((1.0, 120)));
        assert_eq!(attack_audio(Attack::Quake, 0), Some((1.5, 90)));
        assert_eq!(attack_audio(Attack::Quake, 22), Some((1.5, 70)));
        assert_eq!(approach_yaw(175.0, -165.0, 10.0), 185.0);
    }
    #[test]
    fn melee_side_and_cooldown_follow_ability_track() {
        let mut s = State::default();
        s.begin(Attack::Sweep, 0, 0.0);
        s.begin(Attack::Slam, 32, 0.0);
        assert_eq!(Attack::Slam.clip(s.right, 0), "slam_right");
        assert!(!s.ready(Attack::Slam, 68));
        assert!(s.ready(Attack::Slam, 69));
        s.begin(Attack::Swipe, 69, 0.0);
        assert_eq!(Attack::Swipe.clip(s.right, 0), "swipe_left");
        assert!(!s.ready(Attack::Swipe, 96));
        assert!(s.ready(Attack::Swipe, 97));
        let mut r = RiderState::default();
        assert!(r.begin(RiderAbility::Slither, 0));
        r.end(75);
        assert!(!r.begin(RiderAbility::Slither, 104));
        assert!(r.begin(RiderAbility::Slither, 105));
    }

    #[test]
    fn sit_transitions_use_48_down_25_up_and_reset_in_water() {
        let mut sit = SitTransition::default();
        for _ in 0..48 {
            sit.tick(true, false, false, None);
            assert_eq!(sit.clip(), Some("sit_down"));
        }
        sit.tick(true, false, false, None);
        assert_eq!(sit.clip(), None);
        for _ in 0..25 {
            sit.tick(false, false, false, None);
            assert_eq!(sit.clip(), Some("sit_up"));
        }
        sit.tick(false, false, false, None);
        assert_eq!(sit.clip(), None);
        assert!(sit.progress.abs() < 1e-4);
        sit.tick(true, false, false, None);
        sit.tick(true, true, false, None);
        assert!(sit.progress.abs() < 1e-6);
        assert_eq!(sit.clip(), None);
    }

    #[test]
    fn dismount_ends_slither_and_requests_horizontal_stop() {
        let mut s = RiderState::default();
        assert!(s.begin(RiderAbility::Slither, 10));
        s.last_forward = 1.0;
        assert!(s.dismount(30));
        assert!(s.active.is_none());
        assert!(s.last_forward.abs() < 1e-9);
        assert!(!s.begin(RiderAbility::Slither, 59));
        assert!(s.begin(RiderAbility::Slither, 60));
        assert!(s.dismount(61));
        assert!(!s.dismount(62));
    }

    #[test]
    fn slither_phases_and_contact_knockback() {
        for (tick, speed) in [
            (0, 0.0),
            (6, 0.0),
            (7, 1.6),
            (21, 1.6),
            (22, 1.72),
            (66, 1.72),
            (67, 0.0),
            (74, 0.0),
        ] {
            assert!((slither_speed(tick) - speed).abs() < 1e-9);
        }
        let motion = slither_knockback([0.2, 0.2, 0.4], [3.0, 0.0, 0.0], 0.0, true, 0.0);
        assert!((motion[0] - 0.45).abs() < 1e-9);
        assert_eq!(motion[1], 0.4);
        assert_eq!(motion[2], 0.2);
        assert_eq!(
            slither_knockback([0.0; 3], [0.0; 3], 0.0, false, 0.0),
            [0.0, 0.0, -0.35]
        );
        assert_eq!(
            slither_knockback([0.2; 3], [1.0, 0.0, 0.0], 0.0, true, 1.0),
            [0.2; 3]
        );
    }
    #[test]
    fn rider_quake_release_chain_and_cooldown() {
        let mut s = RiderState::default();
        let quake = RiderAbility::Combat(Attack::Quake);
        assert!(s.begin(quake, 20));
        assert!(!s.quake_chain(21));
        assert!(s.quake_chain(22));
        s.released = true;
        assert!(!s.quake_chain(22));
        s.chain_requested = true;
        assert!(s.quake_chain(23));
        s.chain_at = 23;
        assert!(!s.quake_chain(24));
        s.refresh_quake_lock(60);
        s.end(60);
        assert!(s.input_locked(61));
        assert!(s.input_locked(62));
        assert!(!s.input_locked(63));
        assert!(!s.begin(quake, 109));
        assert!(s.begin(quake, 110));
        let encoded = fastnbt::to_bytes(&s).unwrap();
        let decoded: RiderState = fastnbt::from_bytes(&encoded).unwrap();
        assert_eq!(decoded.active, Some(quake));
    }
    #[test]
    fn flex_requires_grounded_awake_idle_dragon() {
        assert!(flex_allowed(true, true, false, false, false));
        assert!(!flex_allowed(false, true, false, false, false));
        assert!(!flex_allowed(true, false, false, false, false));
        assert!(!flex_allowed(true, true, true, false, false));
        assert!(!flex_allowed(true, true, false, true, false));
        assert!(!flex_allowed(true, true, false, false, true));
    }

    #[test]
    fn rider_flex_cooldown_begins_on_activation() {
        let mut s = RiderState::default();
        assert!(s.begin(RiderAbility::Flex, 100));
        s.end(167);
        assert!(!s.begin(RiderAbility::Flex, 219));
        assert!(s.begin(RiderAbility::Flex, 220));
    }
    fn snap(gap: f64) -> Snapshot {
        Snapshot {
            gap,
            facing: 1.0,
            enemies: 1,
            health: 20.0,
            ratio: 1.0,
            kite: 0,
            retreat: 0.0,
            lateral: 0.0,
            grounded: true,
            clear_lane: true,
            frozen: false,
        }
    }
    #[test]
    fn scores_and_cooldowns() {
        let mut s = State::default();
        assert_eq!(choose(&s, 0, &snap(2.0)), Some(Attack::Sweep));
        assert_eq!(choose(&s, 0, &snap(4.0)), Some(Attack::Precise));
        let mut pressure = snap(10.0);
        pressure.kite = 50;
        assert_eq!(choose(&s, 0, &pressure), Some(Attack::Quake));
        let mut retreat = snap(7.0);
        retreat.retreat = 0.1;
        assert_eq!(choose(&s, 0, &retreat), Some(Attack::Gungnir));
        retreat.clear_lane = false;
        assert_eq!(choose(&s, 0, &retreat), None);
        retreat.clear_lane = true;
        retreat.frozen = true;
        assert_eq!(choose(&s, 0, &retreat), None);
        s.begin(Attack::Sweep, 0, 0.0);
        assert_eq!(choose(&s, 31, &snap(2.0)), None);
        assert_eq!(choose(&s, 32, &snap(2.0)), Some(Attack::Slam));
        assert_eq!(choose(&s, 240, &snap(2.0)), Some(Attack::Sweep));
    }
    #[test]
    fn frost_impact_preserves_existing_freeze_and_requests_full_duration() {
        assert_eq!(frost_ticks(0, 100), 340);
        assert_eq!(frost_ticks(400, 100), 400);
        assert_eq!(frost_ticks(0, 60), 260);
        assert_eq!(frost_ticks(0, 0), 142);
    }
    #[test]
    fn sweep_uses_box_centers_and_yaw_for_nearly_overlapping_targets() {
        let dragon = EntityBody {
            min: [-3.0, 0.0, -2.0],
            max: [3.0, 8.0, 2.0],
            ..Default::default()
        };
        let target = EntityBody {
            min: [11.0, 5.0, -1.0],
            max: [13.0, 7.0, 1.0],
            ..Default::default()
        };
        let delta = sweep_delta(dragon, target);
        assert_eq!(delta, [12.0, 2.0, 0.0]);
        assert_eq!(sweep_direction(delta, 0.0), [1.0, 0.0, 0.0]);
        assert_eq!(sweep_direction([0.0005, 9.0, 0.0], 0.0), [0.0, 0.0, 1.0]);
        assert_eq!(sweep_direction([0.002, 9.0, 0.0], 0.0), [1.0, 0.0, 0.0]);
    }
    #[test]
    fn frost_walker_covers_entire_circle_in_host_sized_batches() {
        assert_eq!(frost_radius(-1), 2);
        assert_eq!(frost_radius(10), 12);
        assert_eq!(frost_radius(100), 84);
        let center = Pos { x: -3, y: 20, z: 8 };
        let positions = frost_positions(center, frost_radius(10));
        assert_eq!(positions.len(), 441 * FROST_COLUMN);
        assert!(
            positions
                .chunks(FROST_BATCH)
                .all(|b| b.len() <= 4096 && b.len() % FROST_COLUMN == 0)
        );
        assert!(positions.iter().any(|p| p.x == 9 && p.y == 10 && p.z == 8));
        assert!(!positions.iter().any(|p| p.x == 9 && p.z == 9));
        assert!(!positions.iter().any(|p| p.y < 10 || p.y > 21));
    }
    #[test]
    fn frost_walker_freezes_only_highest_exposed_source() {
        let mut states = [9; FROST_COLUMN];
        states[0] = 1;
        states[1] = 2;
        states[7] = 1;
        states[8] = 3;
        states[10] = 1;
        assert_eq!(frost_surface(&states, 1, &[2, 3]), Some(7));
        states[8] = 9;
        assert_eq!(frost_surface(&states, 1, &[2, 3]), Some(0));
        states[1] = u32::MAX;
        assert_eq!(frost_surface(&states, 1, &[2, 3]), None);
        states[11] = 2;
        assert_eq!(frost_surface(&states, 1, &[2, 3]), Some(10));
    }
    #[test]
    fn frost_snowflakes_start_on_target_surface_and_move_outward() {
        let body = EntityBody {
            min: [-2.0, 10.0, -2.0],
            max: [2.0, 18.0, 2.0],
            ..Default::default()
        };
        let (pos, dir, speed) = snow_particle([0.0, 10.0, 0.0], body, [0.0, 0.0, 0.0, 0.0]);
        assert!((pos[0] - 1.2).abs() < 1e-9);
        assert_eq!(pos[1], 12.0);
        assert_eq!(dir, [1.0, 0.0, 0.0]);
        assert_eq!(speed, 0.12);
        let (pos, dir, speed) = snow_particle([0.0, 10.0, 0.0], body, [0.25, 0.5, 0.5, 0.5]);
        assert_eq!(pos[1], 14.0);
        assert!(dir[1] > 0.0 && dir[2] > 0.0);
        assert!((length(dir) - 1.0).abs() < 1e-9);
        assert!((speed - 0.26).abs() < 1e-6);
    }
    #[test]
    fn quake_combo_waits_for_cadence_and_bypasses_only_major_cooldown() {
        let mut s = State::default();
        let target = Some([42; 16]);
        s.begin(Attack::Quake, 0, 0.0);
        s.reserve_combo(target);
        s.arm_combo(target, true, 39);
        let mut x = snap(7.0);
        x.frozen = true;
        assert_eq!(s.combo_action(target, 39, true, true, &x), Some(None));
        assert_eq!(s.combo_action(target, 50, false, true, &x), Some(None));
        assert_eq!(s.combo_action(target, 51, true, false, &x), Some(None));
        x.grounded = false;
        assert_eq!(s.combo_action(target, 52, true, true, &x), Some(None));
        x.grounded = true;
        s.cooldown[Attack::Gungnir as usize] = 60;
        assert_eq!(s.combo_action(target, 59, true, true, &x), Some(None));
        assert!(!s.ready(Attack::Gungnir, 60));
        assert_eq!(
            s.combo_action(target, 60, true, true, &x),
            Some(Some(Attack::Gungnir))
        );
        assert_eq!(s.combo_target, None);
    }
    #[test]
    fn quake_combo_expires_or_cancels_on_target_change_thaw_and_blocked_lane() {
        let target = Some([1; 16]);
        let mut x = snap(7.0);
        x.frozen = true;
        let armed = || {
            let mut s = State::default();
            s.reserve_combo(target);
            s.arm_combo(target, true, 39);
            s
        };
        assert_eq!(armed().combo_action(target, 138, true, true, &x), None);
        assert_eq!(
            armed().combo_action(Some([2; 16]), 50, true, true, &x),
            None
        );
        x.frozen = false;
        assert_eq!(armed().combo_action(target, 50, true, true, &x), None);
        x.frozen = true;
        x.clear_lane = false;
        assert_eq!(armed().combo_action(target, 50, true, true, &x), None);
        x.clear_lane = true;
        x.gap = 4.0;
        assert_eq!(armed().combo_action(target, 50, true, true, &x), None);
    }
    #[test]
    fn forward_melee_origin_uses_dragon_yaw_for_nearly_vertical_rider_aim() {
        let body = EntityBody {
            min: [-2.0, 0.0, -2.0],
            max: [2.0, 3.0, 2.0],
            ..Default::default()
        };
        for pitch in [-89.97_f64, 89.97] {
            let (s, c) = pitch.to_radians().sin_cos();
            let origin = forward_attack_origin([0.0; 3], body, [c, -s, 0.0], 0.0, 0.0);
            assert!(origin[0].abs() < 1e-9);
            assert!((origin[1] - 1.56).abs() < 1e-9);
            assert!((origin[2] - 1.4).abs() < 1e-9);
        }
        let (s, c) = 89.9_f64.to_radians().sin_cos();
        let origin = forward_attack_origin([0.0; 3], body, [c, -s, 0.0], 0.0, 0.0);
        assert!((origin[0] - 1.4).abs() < 1e-9);
        assert!(origin[2].abs() < 1e-9);
    }

    #[test]
    fn forward_geometry_rejects_behind() {
        let body = |z| EntityBody {
            min: [-0.5, -0.5, z],
            max: [0.5, 0.5, z + 1.0],
            ..Default::default()
        };
        assert!(forward_hit(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            body(4.0),
            5.5,
            4.0,
            2.475,
            100.0
        ));
        assert!(!forward_hit(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            body(-6.0),
            5.5,
            4.0,
            2.475,
            100.0
        ));
    }
    #[test]
    fn nbt_roundtrip() {
        let empty: State =
            fastnbt::from_bytes(&fastnbt::to_bytes(&State::default()).unwrap()).unwrap();
        assert_eq!(empty.active, None);
        let mut s = State::default();
        s.begin(Attack::Sweep, 12, 0.0);
        s.reserve_combo(Some([-2; 16]));
        let d: State = fastnbt::from_bytes(&fastnbt::to_bytes(&s).unwrap()).unwrap();
        assert_eq!(d.active, Some(Attack::Sweep));
        assert_eq!(d.cooldown[0], 252);
        assert_eq!(d.combo_target, Some([-2; 16]));
    }
}
