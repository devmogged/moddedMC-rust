use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::{StructureBounds, World},
    entities::Entity,
    mob_ai::goal_phase,
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{ENTITIES, MOB_AI, MOBS, flight, taming};

pub const GOAL: u64 = 11;
pub const DEPTH: u64 = 520;
const DATA: &str = "saintsdragons:roost";
const ANCHOR_TAG: &str = "saintsdragons.sleep_anchor";
const CHECK_INTERVAL: u64 = 19;
const SETTLE_TICKS: u64 = 60;
const PRESSURE_DATA: &str = "saintsdragons:sleep";
const READY_PRESSURE: f32 = 65.0;
const CRITICAL_PRESSURE: f32 = 92.0;
const RESTED_PRESSURE: f32 = 15.0;

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Pressure {
    #[serde(rename = "SleepPressure")]
    value: f32,
    #[serde(default)]
    age: i64,
    #[serde(default)]
    delay: i64,
    #[serde(
        rename = "SleepCommandSnapshot",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    command_snapshot: Option<i32>,
}

impl Pressure {
    fn initial(preferred: bool) -> Self {
        Self {
            value: if preferred {
                READY_PRESSURE + crate::ai::random(1 << 24) as f32 / (1 << 24) as f32 * 10.0
            } else {
                crate::ai::random(1 << 24) as f32 / (1 << 24) as f32 * 20.0
            },
            age: 0,
            command_snapshot: None,
            delay: Self::initial_delay(preferred),
        }
    }

    fn initial_delay(preferred: bool) -> i64 {
        if preferred {
            60 + crate::ai::random(21) as i64
        } else {
            100 + crate::ai::random(201) as i64
        }
    }

    // Java saves pressure and command snapshot, but starts with fresh
    // transition, disturbance and action cooldown state on load.
    fn reset_after_load(&mut self, preferred: bool, still_locked: bool) -> Option<i32> {
        self.value = self.value.clamp(0.0, 100.0);
        self.age = 0;
        self.delay = Self::initial_delay(preferred);
        self.command_snapshot
            .take()
            .filter(|command| still_locked && (0..=2).contains(command))
    }

    fn read(mob: Entity<'_>) -> Option<Self> {
        let mut pressure: Self = fastnbt::from_bytes(&mob.data(PRESSURE_DATA)?).ok()?;
        pressure.value = pressure.value.clamp(0.0, 100.0);
        Some(pressure)
    }

    fn tick(&mut self, clip: Option<&str>, preferred: bool, hunger: i32, health: f32) {
        self.age = self.age.saturating_add(1);
        self.delay = (self.delay - 1).max(0);
        if matches!(clip, Some("sleep" | "fall_asleep" | "sit_down")) {
            self.value = (self.value - 100.0 / (20.0 * 60.0 * 6.0)).max(0.0);
        } else if !matches!(clip, Some("wake_up" | "sit_up")) {
            let mut rate = 100.0 / (20.0 * 60.0 * 15.0);
            if preferred {
                rate *= 2.0;
            }
            if health < 0.5 {
                rate *= 1.0 + (0.5 - health);
            }
            if hunger < 35 {
                rate *= 0.5;
            }
            self.value = (self.value + rate).min(100.0);
        }
    }

    fn ready(self, preferred: bool, hunger: i32, health: f32) -> bool {
        let threshold = READY_PRESSURE + if hunger < 35 { 15.0 } else { 0.0 }
            - if health < 0.35 { 10.0 } else { 0.0 };
        self.delay == 0
            && self.value >= threshold.clamp(45.0, CRITICAL_PRESSURE)
            && (preferred || self.value >= CRITICAL_PRESSURE)
    }

    fn should_wake(&self, preferred: bool, exhaustion: bool) -> bool {
        self.value <= RESTED_PRESSURE
            || (!preferred && !exhaustion && self.value < CRITICAL_PRESSURE)
    }
}

fn preferred_time(name: &str, night: bool) -> bool {
    if matches!(name, "raevyx" | "volitans") {
        !night
    } else {
        night
    }
}

// DragonSleepComponent considers both the last attack and last incoming hit.
fn recently_fought(now: i64, timestamps: impl IntoIterator<Item = i64>) -> bool {
    timestamps
        .into_iter()
        .any(|stamp| stamp > 0 && (0..600).contains(&now.saturating_sub(stamp)))
}

fn restore_sleep_order(snapshot: Option<i32>, current: &str) -> Option<i32> {
    snapshot.filter(|command| current == "stay" && (0..=2).contains(command))
}

pub(crate) fn on_load(world: World<'_>, mob: Entity<'_>, name: &str) {
    if owner_durations(name).is_none() || sleep_clip(mob.id()).is_some() {
        return;
    }
    if let Some(mut pressure) = Pressure::read(mob) {
        // The Rust order field also represents the temporary sleep sit lock.
        // Recover the pre-sleep order rather than persisting that lock forever.
        let preferred = !taming::is_tamed(mob) && preferred_time(name, night(world));
        if let Some(snapshot) =
            pressure.reset_after_load(preferred, taming::order_name(mob) == "stay")
        {
            taming::sleep_unlock_command(mob, name, snapshot);
        }
        if let Ok(nbt) = fastnbt::to_bytes(&pressure) {
            mob.set_data(PRESSURE_DATA, &nbt);
        }
    }
}

// DragonSleepComponent.handleTamedDragonSleep clears reentry suppression
// while the owner is in bed. Other safety and species checks still apply.
fn sleep_suppressed(all: &mut HashMap<i32, u64>, id: i32, now: u64, owner_bed: bool) -> bool {
    if owner_bed {
        all.remove(&id);
        false
    } else {
        all.get(&id).is_some_and(|until| now < *until)
    }
}

fn species_sleep_blocked(mob: Entity<'_>, name: &str) -> bool {
    match name {
        "cindervane" => {
            crate::combat::fire_active(mob) || crate::combat::active_attack(mob).is_some()
        }
        "varasuchus" => crate::combat_varasuchus::sleep_blocked(mob),
        "volitans" => crate::combat_volitans::sleep_blocked(mob),
        "raevyx" => crate::stun::raevyx_stunned(mob),
        _ => false,
    }
}

// Cindervane.tick prioritizes a combat wake animation over an immediate fluid wake.
fn raevyx_sleep_interrupt(target: bool, unsafe_fluid: bool) -> bool {
    target || unsafe_fluid
}

fn cindervane_sleep_interrupt(target: bool, unsafe_fluid: bool) -> Option<bool> {
    if target {
        Some(false)
    } else {
        unsafe_fluid.then_some(true)
    }
}

fn health_ratio(mob: Entity<'_>) -> f32 {
    MOBS.get().and_then(|m| m.health(mob)).map_or(
        1.0,
        |(hp, max)| {
            if max <= 0.0 { 1.0 } else { hp / max }
        },
    )
}

const VOLITANS_SLEEP_SURFACE_SCAN: i32 = 16;
const VOLITANS_SLEEP_CLEARANCE: f64 = 10.0;
const VOLITANS_SLEEP_GRACE: i64 = 600;

fn depth_at(world: World<'_>, at: [f64; 3], height: f64) -> bool {
    let top = at[1] + height;
    let mut pos = flight::cell([at[0], top, at[2]]);
    let last = (top + VOLITANS_SLEEP_CLEARANCE).ceil() as i32;
    while pos.y < last {
        if !crate::eggs::water_at(world, pos) {
            return false;
        }
        pos.y += 1;
    }
    true
}

fn deep_water(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
        return false;
    };
    mob.water_contact()
        .is_some_and(|(_, underwater, _)| underwater)
        && depth_at(world, view.position, body.max[1] - view.position[1])
}

#[derive(Clone, Copy, Default)]
struct Depth {
    target: Option<[f64; 3]>,
    retry: u64,
    seen: u64,
}
static DEPTHS: Mutex<Option<HashMap<i32, Depth>>> = Mutex::new(None);

fn depth_column(
    world: World<'_>,
    origin: moddedmc_api::Pos,
    height: f64,
    width: f64,
) -> Option<[f64; 3]> {
    let water = |x, y, z| crate::eggs::water_at(world, moddedmc_api::Pos { x, y, z });
    let clear = |x, y, z| {
        world
            .collision_shape(moddedmc_api::Pos { x, y, z })
            .is_some_and(|shape| shape.is_empty())
    };
    let (x, z, y) = (origin.x, origin.z, origin.y);
    if !water(x, y, z) {
        return None;
    }
    let surface = (y..=y + VOLITANS_SLEEP_SURFACE_SCAN)
        .find(|&cy| !water(x, cy, z))
        .unwrap_or(y + VOLITANS_SLEEP_SURFACE_SCAN + 1);
    let bottom = (y - 24..=y)
        .rev()
        .find(|&cy| !water(x, cy, z) || !clear(x, cy, z))
        .map_or(y - 24, |cy| cy + 1);
    let h = (height.ceil() as i32).max(1);
    let radius = ((width * 0.5 - 0.25).ceil() as i32).max(0);
    for cy in (bottom + 2..=(y - 1).min(surface - h - VOLITANS_SLEEP_CLEARANCE as i32)).rev() {
        let at = [f64::from(x) + 0.5, f64::from(cy) + 0.5, f64::from(z) + 0.5];
        if depth_at(world, at, height)
            && (0..h).all(|dy| {
                (-radius..=radius).all(|dx| {
                    (-radius..=radius).all(|dz| {
                        dx * dx + dz * dz > radius * radius
                            || (water(x + dx, cy + dy, z + dz) && clear(x + dx, cy + dy, z + dz))
                    })
                })
            })
        {
            return Some(at);
        }
    }
    None
}

pub fn depth_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(view), Some(body)) =
        (MOB_AI.get(), MOBS.get(), mob.view(), mob.body())
    else {
        return false;
    };
    let now = tick_count();
    let mut all = DEPTHS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = all.get_or_insert_default().entry(mob.id()).or_default();
    state.seen = now;
    if phase == goal_phase::STOP {
        state.target = None;
        state.retry = now + 20;
        crate::swim_route::forget(mob.id());
        ai.stop(mob);
        return false;
    }
    let eligible = !taming::is_tamed(mob)
        && !crate::breed::in_love(mob)
        && sleep_clip(mob.id()).is_none()
        && !flight::active(mob.id())
        && !species_sleep_blocked(mob, "volitans")
        && ai.target(mob).is_none()
        && !crate::hunt::active(mob.id())
        && !suppressed(mob.id(), now)
        && mobs.passengers(mob).is_empty()
        && mob.vehicle().is_none()
        && mob.water_contact().is_some_and(|(wet, _, _)| wet)
        && Pressure::read(mob).is_some_and(|p| {
            p.age >= VOLITANS_SLEEP_GRACE
                && p.ready(!night(world), crate::hunger::level(mob), health_ratio(mob))
        })
        && !deep_water(world, mob);
    if !eligible {
        return false;
    }
    let find = || {
        let origin = flight::cell(view.position);
        let column = |pos| {
            depth_column(
                world,
                pos,
                body.max[1] - body.min[1],
                body.max[0] - body.min[0],
            )
        };
        column(origin).or_else(|| {
            (0..24).find_map(|_| {
                column(moddedmc_api::Pos {
                    x: origin.x + crate::ai::random(29) as i32 - 14,
                    z: origin.z + crate::ai::random(29) as i32 - 14,
                    ..origin
                })
            })
        })
    };
    match phase {
        goal_phase::CAN_START => {
            if now < state.retry {
                return false;
            }
            state.target = find();
            if state.target.is_none() {
                state.retry = now + 80;
            }
            state.target.is_some()
        }
        goal_phase::CONTINUE => state
            .target
            .is_some_and(|at| flight::length_squared(flight::offset(at, view.position)) > 9.0),
        goal_phase::START => {
            crate::swim_route::forget(mob.id());
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            if let Some(at) = state.target
                && !crate::swim_route::sleep_depth(world, mob, view, at)
            {
                state.target = find();
            }
            false
        }
        _ => false,
    }
}

static ACTIVE: Mutex<Option<HashMap<i32, Return>>> = Mutex::new(None);
static SUPPRESSED: Mutex<Option<HashMap<i32, u64>>> = Mutex::new(None);
// DragonRoostComponent has separate home and sleep-anchor lookup windows.
static HOME_LOOKUPS: Mutex<Option<HashMap<i32, HomeLookup>>> = Mutex::new(None);
#[derive(Default)]
struct HomeLookup {
    home: Search,
    anchor: Search,
    anchor_home: Option<[i32; 3]>,
    seen: u64,
}

#[derive(Default)]
struct Search {
    next: u64,
    attempts: u8,
}

impl Search {
    fn due(&mut self, now: u64) -> bool {
        if self.attempts >= 10 || now < self.next {
            return false;
        }
        // An attempt is followed by 20 skipped ticks.
        self.next = now.saturating_add(21);
        self.attempts += 1;
        true
    }
}

impl HomeLookup {
    fn reset_anchor(&mut self, home: [i32; 3]) {
        self.anchor = Search::default();
        self.anchor_home = Some(home);
    }

    fn due(&mut self, now: u64, home: Option<[i32; 3]>) -> bool {
        self.seen = now;
        if let Some(home) = home {
            if self.anchor_home != Some(home) {
                self.reset_anchor(home);
            }
            self.anchor.due(now)
        } else {
            self.home.due(now)
        }
    }
}
static OWNER_SLEEP: Mutex<Option<HashMap<i32, OwnerSleep>>> = Mutex::new(None);

struct OwnerSleep {
    since: u64,
    sit_down: u64,
    fall: u64,
    wake: u64,
    sit_up: u64,
    waking: Option<u64>,
    seen: u64,
    exhaustion: bool,
    command_snapshot: Option<i32>,
    loop_lead: u64,
    locked_rotation: [f32; 2],
}

fn owner_durations(name: &str) -> Option<(u64, u64, u64, u64)> {
    Some(match name {
        "cindervane" => (33, 33, 33, 17),
        "raevyx" => (29, 50, 53, 20),
        "ignivorus" => (38, 38, 38, 0),
        "varasuchus" => (22, 42, 129, 22),
        "volitans" => (51, 51, 43, 26),
        "stegonaut" => (38, 38, 38, 38),
        "atroxiia" => (48, 38, 42, 25),
        _ => return None,
    })
}

fn sleep_sit_durations(
    name: &str,
    wet: bool,
    ordered: bool,
    fully_seated: bool,
    down: u64,
    up: u64,
) -> (u64, u64) {
    if matches!(name, "varasuchus" | "cindervane" | "raevyx") {
        (
            if ordered && fully_seated { 0 } else { down },
            if ordered { 0 } else { up },
        )
    } else if wet || ordered {
        (0, 0)
    } else {
        (down, up)
    }
}

fn owner_clip(id: i32) -> Option<&'static str> {
    let lock = OWNER_SLEEP.lock().unwrap_or_else(PoisonError::into_inner);
    let state = lock.as_ref()?.get(&id)?;
    let now = tick_count();
    Some(if let Some(waking) = state.waking {
        if now.saturating_sub(waking) < state.wake {
            "wake_up"
        } else {
            "sit_up"
        }
    } else if now.saturating_sub(state.since) < state.sit_down {
        "sit_down"
    } else if now.saturating_sub(state.since) < state.sit_down + state.fall - state.loop_lead {
        "fall_asleep"
    } else {
        "sleep"
    })
}

pub(crate) fn water_sleep_clip(clip: &'static str, wet: bool) -> &'static str {
    if !wet {
        return clip;
    }
    match clip {
        "fall_asleep" => "fall_asleep_underwater",
        "sleep" => "sleep_underwater",
        "wake_up" => "wake_up_underwater",
        _ => clip,
    }
}

/// DragonSleepComponent.tickBrainDecisions. Roost residents use the same saved pressure,
/// but their movement and settling remain in the roost goal.
pub fn owner_tick(world: World<'_>, mob: Entity<'_>, name: &str) {
    let Some((sit_down, fall, wake, sit_up)) = owner_durations(name) else {
        return;
    };
    let (Some(mobs), Some(ai), Some(entities), Some(view)) =
        (MOBS.get(), MOB_AI.get(), ENTITIES.get(), mob.view())
    else {
        return;
    };
    let now = tick_count();
    discover_home(world, mob, now);
    let is_night = night(world);
    let preferred = preferred_time(name, is_night);
    let health = health_ratio(mob);
    let hunger = crate::hunger::level(mob);
    let mut pressure = Pressure::read(mob).unwrap_or_else(|| Pressure::initial(preferred));
    pressure.tick(sleep_clip(mob.id()), preferred, hunger, health);
    if let Ok(nbt) = fastnbt::to_bytes(&pressure) {
        mob.set_data(PRESSURE_DATA, &nbt);
    }
    let tamed = taming::is_tamed(mob);
    if !tamed
        && !crate::eggs::is_juvenile(mob)
        && mob.data(DATA).is_some()
        && Profile::for_mob(mob).is_some()
    {
        return;
    }
    let owner_asleep = taming::owner(mob)
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
        .and_then(|id| {
            entities.with_entity(world, id, |owner| {
                owner.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
                    && mobs.player_sleeping(owner) == Some(true)
            })
        })
        == Some(true);
    let owner_bed = tamed && owner_asleep && is_night;
    let reentry_blocked = SUPPRESSED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .is_some_and(|all| sleep_suppressed(all, mob.id(), now, owner_bed));
    let Some((wet, _, lava)) = mob.water_contact() else {
        return;
    };
    let current = owner_clip(mob.id());
    if name == "raevyx"
        && current.is_some()
        && raevyx_sleep_interrupt(ai.target(mob).is_some(), wet || lava)
    {
        self::wake(mob, true, 200);
        return;
    }
    if name == "cindervane"
        && current.is_some()
        && let Some(immediate) = cindervane_sleep_interrupt(ai.target(mob).is_some(), wet || lava)
    {
        self::wake(mob, immediate, 200);
        if immediate {
            return;
        }
    }
    let recent_combat = world.game_time().is_some_and(|now| {
        recently_fought(
            now,
            [mobs.last_hurt_by_mob(mob), mobs.last_hurt_mob(mob)]
                .into_iter()
                .flatten()
                .map(|(_, stamp)| stamp),
        )
    });
    let can_sleep = ai.target(mob).is_none()
        && !recent_combat
        && !crate::hunt::active(mob.id())
        && !reentry_blocked
        && !species_sleep_blocked(mob, name)
        && mobs.passengers(mob).is_empty()
        && mob.vehicle().is_none()
        && (current.is_some() || !flight::active(mob.id()))
        && (!wet || name == "volitans")
        && (name != "volitans"
            || ((current.is_some() || pressure.age >= VOLITANS_SLEEP_GRACE)
                && (!wet || deep_water(world, mob))))
        && (!matches!(name, "atroxiia" | "stegonaut" | "ignivorus")
            || is_night
            || (name == "ignivorus" && owner_bed))
        && (name != "ignivorus" || !crate::stun::ignivorus_stunned(mob))
        && !lava
        && (current.is_some()
            || view.on_ground
            || (name == "volitans" && wet)
            || (owner_bed && taming::order_name(mob) == "stay"));
    let wants_sleep = if tamed {
        owner_bed
    } else {
        pressure.ready(preferred, hunger, health)
    };
    let mut lock = OWNER_SLEEP.lock().unwrap_or_else(PoisonError::into_inner);
    let all = lock.get_or_insert_default();
    if can_sleep && wants_sleep && !all.contains_key(&mob.id()) {
        let ordered = taming::order_name(mob) == "stay";
        let (sit_down, sit_up) = sleep_sit_durations(
            name,
            wet,
            ordered,
            match name {
                "varasuchus" => crate::combat_varasuchus::seated(mob),
                "cindervane" | "raevyx" => crate::combat::sit_clip(mob) == Some("sit"),
                _ => false,
            },
            sit_down,
            sit_up,
        );
        let snapshot = taming::sleep_lock_command(mob, name);
        pressure.command_snapshot = snapshot;
        if let Ok(nbt) = fastnbt::to_bytes(&pressure) {
            mob.set_data(PRESSURE_DATA, &nbt);
        }
        all.insert(
            mob.id(),
            OwnerSleep {
                since: now,
                sit_down,
                fall,
                wake,
                sit_up,
                waking: None,
                seen: now,
                exhaustion: !preferred && pressure.value >= CRITICAL_PRESSURE,
                command_snapshot: snapshot,
                loop_lead: if name == "varasuchus" { 3 } else { 0 },
                locked_rotation: [view.yaw, view.pitch],
            },
        );
        if matches!(name, "volitans" | "varasuchus" | "raevyx") {
            ai.set_target(world, mob, None);
        }
        if name == "raevyx" {
            crate::combat_raevyx::clear_aerial_for_sit(mob);
        }
    }
    if let Some(state) = all.get_mut(&mob.id()) {
        state.seen = now;
        if !can_sleep
            || (tamed && !wants_sleep)
            || (!tamed && pressure.should_wake(preferred, state.exhaustion))
        {
            state.waking.get_or_insert(now);
        }
        if state
            .waking
            .is_some_and(|since| now.saturating_sub(since) >= state.wake + state.sit_up)
        {
            if name == "varasuchus" && state.sit_up > 0 {
                crate::combat_varasuchus::finish_sleep_sit_up(mob);
            }
            if let Some(snapshot) =
                restore_sleep_order(state.command_snapshot, taming::order_name(mob))
            {
                taming::sleep_unlock_command(mob, name, snapshot);
            }
            if name == "raevyx" {
                crate::combat::finish_raevyx_sleep(mob);
            }
            all.remove(&mob.id());
            pressure.command_snapshot = None;
            pressure.delay = if matches!(name, "volitans" | "cindervane") {
                20
            } else {
                40 + crate::ai::random(21) as i64
            };
            if let Ok(nbt) = fastnbt::to_bytes(&pressure) {
                mob.set_data(PRESSURE_DATA, &nbt);
            }
        } else {
            ai.stop(mob);
            if name == "volitans" {
                let [yaw, pitch] = state.locked_rotation;
                mob.change(&moddedmc_api::entities::EntityChange {
                    mask: moddedmc_api::entities::SET_YAW
                        | moddedmc_api::entities::SET_BODY_YAW
                        | moddedmc_api::entities::SET_HEAD_YAW,
                    yaw,
                    body_yaw: yaw,
                    head_yaw: yaw,
                    ..Default::default()
                });
                mob.set_pitch(pitch);
            }
            mob.change(&moddedmc_api::entities::EntityChange {
                mask: moddedmc_api::entities::SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Roost {
    home: [i32; 3],
    anchor: Option<[i32; 3]>,
}

impl Roost {
    fn save(self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|nbt| mob.set_data(DATA, &nbt))
    }

    fn resolve_anchor(&mut self, world: World<'_>, mob: Entity<'_>, name: &str) -> bool {
        let Some(entities) = ENTITIES.get() else {
            return false;
        };
        let [x, y, z] = self.home;
        let home = Pos { x, y, z };
        let Some(bounds) = containing_roost_bounds(home, |index, start, pieces| {
            world.structure_bounds_at(home, name, index, start, pieces)
        }) else {
            return false;
        };
        let Some((min, max)) = search_box(bounds) else {
            return false;
        };
        let nearest = nearest_anchor(
            home,
            min,
            max,
            entities
                .entities_matching(world, min, max, mob.id(), 0)
                .into_iter()
                .filter_map(|id| {
                    entities.with_entity(world, id, |entity| {
                        if !is_anchor_marker(entity.type_id(), || {
                            entity.has_scoreboard_tag(ANCHOR_TAG)
                        }) {
                            return None;
                        }
                        Some((id, entity.view()?.position))
                    })?
                }),
        );
        let Some(anchor) = nearest else {
            return false;
        };
        let updated = Self {
            anchor: Some(anchor),
            ..*self
        };
        if !updated.save(mob) {
            return false;
        }
        *self = updated;
        true
    }
}

fn contains(bounds: StructureBounds, at: Pos) -> bool {
    (bounds.min.x..=bounds.max.x).contains(&at.x)
        && (bounds.min.y..=bounds.max.y).contains(&at.y)
        && (bounds.min.z..=bounds.max.z).contains(&at.z)
}

// A start's overall box alone is insufficient: the home must be in one of its
// actual pieces. The marker search then spans the whole containing start.
fn containing_roost_bounds(
    home: Pos,
    mut read: impl FnMut(usize, &mut StructureBounds, &mut [StructureBounds]) -> i32,
) -> Option<StructureBounds> {
    // Native structure data is optional. Bound work on malformed/oversized
    // custom metadata and leave the existing home fallback in that case.
    const MAX_STARTS: usize = 64;
    const MAX_PIECES: i32 = 4096;
    for index in 0..MAX_STARTS {
        let mut start = StructureBounds::default();
        let count = read(index, &mut start, &mut []);
        if count < 0 {
            return None;
        }
        if count == 0 || !contains(start, home) {
            continue;
        }
        if count > MAX_PIECES {
            return None;
        }
        let mut pieces = vec![StructureBounds::default(); count as usize];
        let mut confirmed = StructureBounds::default();
        if read(index, &mut confirmed, &mut pieces) != count || confirmed != start {
            return None;
        }
        if pieces.into_iter().any(|piece| contains(piece, home)) {
            return Some(start);
        }
    }
    None
}

fn search_box(bounds: StructureBounds) -> Option<([f64; 3], [f64; 3])> {
    const MAX_AXIS: i64 = 1024;
    let (a, b) = (bounds.min, bounds.max);
    let min = [a.x, a.y, a.z];
    let max = [b.x, b.y, b.z];
    if min
        .into_iter()
        .zip(max)
        .any(|(lo, hi)| !(1..=MAX_AXIS).contains(&(i64::from(hi) - i64::from(lo) + 1)))
    {
        return None;
    }
    Some((min.map(f64::from), max.map(|v| f64::from(v) + 1.0)))
}

fn is_anchor_marker(kind: &str, tagged: impl FnOnce() -> bool) -> bool {
    matches!(kind, "marker" | "minecraft:marker") && tagged()
}

fn nearest_anchor(
    home: Pos,
    min: [f64; 3],
    max: [f64; 3],
    candidates: impl IntoIterator<Item = (i32, [f64; 3])>,
) -> Option<[i32; 3]> {
    let center = [home.x, home.y, home.z].map(|v| f64::from(v) + 0.5);
    candidates
        .into_iter()
        .filter(|(_, position)| {
            position
                .iter()
                .zip(min.into_iter().zip(max))
                .all(|(&v, (lo, hi))| v.is_finite() && lo <= v && v < hi)
        })
        .map(|(id, position)| {
            (
                flight::length_squared(flight::offset(position, center)),
                id,
                block(position),
            )
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, _, anchor)| anchor)
}

#[derive(Clone, Copy)]
struct Profile {
    territory: f64,
    return_radius: f64,
    sleep_radius: f64,
    sit_down: u64,
    fall_asleep: u64,
    wake_up: u64,
    sit_up: u64,
    loop_lead: u64,
}

impl Profile {
    fn for_mob(mob: Entity<'_>) -> Option<Self> {
        Some(match MOBS.get()?.kind(mob)? {
            "saintsdragons:ignivorus" => Self {
                territory: 64.0,
                return_radius: 48.0,
                sleep_radius: 6.0,
                sit_down: 38,
                fall_asleep: 38,
                wake_up: 38,
                sit_up: 0,
                loop_lead: 0,
            },
            "saintsdragons:varasuchus" => Self {
                territory: 48.0,
                return_radius: 32.0,
                sleep_radius: 3.0,
                sit_down: 22,
                fall_asleep: 42,
                wake_up: 129,
                sit_up: 22,
                loop_lead: 3,
            },
            _ => return None,
        })
    }
}

struct Return {
    roost: Roost,
    profile: Profile,
    seen: u64,
    next_path: u64,
    settled_since: Option<u64>,
    sleep_since: Option<u64>,
    waking_since: Option<u64>,
    exhaustion: bool,
    ground_target: Option<[f64; 3]>,
    ground_attempt: Option<(u64, f64)>,
    water_entry: Option<crate::combat_volitans::water::Entry>,
    route_retry_at: u64,
}

impl Return {
    fn reset_route(&mut self) {
        self.ground_target = None;
        self.ground_attempt = None;
        self.water_entry = None;
        self.route_retry_at = 0;
    }

    fn wake(&mut self, now: u64, immediate: bool) {
        if immediate {
            self.settled_since = None;
            self.sleep_since = None;
            self.waking_since = None;
            self.exhaustion = false;
        } else if self.clip(now).is_some() {
            self.waking_since.get_or_insert(now);
        } else {
            self.settled_since = None;
            self.sleep_since = None;
            self.exhaustion = false;
        }
    }

    fn clip(&self, now: u64) -> Option<&'static str> {
        if let Some(since) = self.waking_since {
            return Some(if now.saturating_sub(since) < self.profile.wake_up {
                "wake_up"
            } else {
                "sit_up"
            });
        }
        let elapsed = now.saturating_sub(self.sleep_since?);
        match elapsed {
            _ if elapsed < self.profile.sit_down => Some("sit_down"),
            _ if elapsed
                < self.profile.sit_down + self.profile.fall_asleep - self.profile.loop_lead =>
            {
                Some("fall_asleep")
            }
            _ => Some("sleep"),
        }
    }
}

fn block(position: [f64; 3]) -> [i32; 3] {
    let block = flight::cell(position);
    [block.x, block.y, block.z]
}

fn horizontal_distance(position: [f64; 3], home: [i32; 3]) -> f64 {
    (position[0] - (f64::from(home[0]) + 0.5)).hypot(position[2] - (f64::from(home[2]) + 0.5))
}

fn within_territory(position: [f64; 3], home: [i32; 3], radius: f64) -> bool {
    let dx = position[0] - (f64::from(home[0]) + 0.5);
    let dz = position[2] - (f64::from(home[2]) + 0.5);
    dx * dx + dz * dz <= radius * radius
}

fn structure_name(mob: Entity<'_>) -> Option<&'static str> {
    match MOBS.get()?.kind(mob)? {
        "saintsdragons:ignivorus" => Some("saintsdragons:ignivorus_roost"),
        "saintsdragons:varasuchus" => Some("saintsdragons:varasuchus_roost"),
        _ => None,
    }
}

fn lookup_due(id: i32, now: u64, home: Option<[i32; 3]>) -> bool {
    let mut lock = HOME_LOOKUPS.lock().unwrap_or_else(PoisonError::into_inner);
    lock.get_or_insert_default()
        .entry(id)
        .or_default()
        .due(now, home)
}

fn discover_home(world: World<'_>, mob: Entity<'_>, now: u64) {
    let Some(structure) = structure_name(mob) else {
        return;
    };
    if taming::is_tamed(mob) || world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let data = if let Some(data) = mob.data(DATA) {
        data
    } else {
        let Some(view) = mob.view() else { return };
        if !lookup_due(mob.id(), now, None)
            || world.has_named_structure_piece_at(flight::cell(view.position), structure)
                != Some(true)
        {
            return;
        }
        set_home(mob, view.position);
        let Some(data) = mob.data(DATA) else { return };
        data
    };
    let Ok(mut roost) = fastnbt::from_bytes::<Roost>(&data) else {
        return;
    };
    if roost.anchor.is_some()
        || !lookup_due(mob.id(), now, Some(roost.home))
        || !roost.resolve_anchor(world, mob, structure)
    {
        return;
    }
    if let Some(state) = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|all| all.get_mut(&mob.id()))
        && state.roost.home == roost.home
    {
        // A marker might become available after the return goal starts.
        state.roost = roost;
    }
}

fn resident(world: World<'_>, mob: Entity<'_>) -> Option<(Roost, Profile)> {
    if world.dimension_id() != Some("minecraft:overworld") || taming::is_tamed(mob) {
        return None;
    }
    fastnbt::from_bytes::<Roost>(&mob.data(DATA)?)
        .ok()
        .zip(Profile::for_mob(mob))
}

/// Activity selection returns to idle if a wild Varasuchus leaves its territory.
pub(crate) fn outside_territory(world: World<'_>, mob: Entity<'_>) -> bool {
    resident(world, mob).is_some_and(|(roost, profile)| {
        mob.view()
            .is_some_and(|v| !within_territory(v.position, roost.home, profile.territory))
    })
}

pub(crate) fn inside_structure(world: World<'_>, mob: Entity<'_>, position: [f64; 3]) -> bool {
    resident(world, mob).is_some_and(|(roost, profile)| {
        within_territory(position, roost.home, profile.territory)
            && structure_name(mob).is_some_and(|name| {
                world.has_named_structure_piece_at(flight::cell(position), name) == Some(true)
            })
    })
}

fn night(world: World<'_>) -> bool {
    world
        .day_time()
        .is_some_and(|time| natural_night(time.ticks))
}

// DragonSleepPreferences.isNaturalDay uses day time even in fixed-time dimensions.
fn natural_night(ticks: i64) -> bool {
    ticks % 24000 >= 12000
}

/// A wild resident returning to its territory or entering its normal sleep period.
pub(crate) fn suspends_wandering(world: World<'_>, mob: Entity<'_>) -> bool {
    let Some((roost, profile)) = resident(world, mob) else {
        return false;
    };
    mob.view().is_some_and(|view| {
        !within_territory(view.position, roost.home, profile.territory) || night(world)
    })
}

pub(crate) fn allows_wander_target(world: World<'_>, mob: Entity<'_>, target: [f64; 3]) -> bool {
    let Some((roost, profile)) = resident(world, mob) else {
        return true;
    };
    let radius = if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:ignivorus") {
        56.0
    } else {
        profile.territory
    };
    within_territory(target, roost.home, radius)
}

pub fn set_home(mob: Entity<'_>, position: [f64; 3]) {
    let roost = Roost {
        home: block(position),
        anchor: None,
    };
    if roost.save(mob) {
        let mut lookups = HOME_LOOKUPS.lock().unwrap_or_else(PoisonError::into_inner);
        let state = lookups.get_or_insert_default().entry(mob.id()).or_default();
        state.seen = tick_count();
        state.reset_anchor(roost.home);
    }
    if let Some(mobs) = MOBS.get() {
        mobs.make_persistent(mob);
    }
}

pub fn sleep_clip(id: i32) -> Option<&'static str> {
    if let Some(clip) = owner_clip(id) {
        return Some(clip);
    }
    let active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    active.as_ref()?.get(&id)?.clip(tick_count())
}

/// DragonSleepComponent.startSleepExit / wakeUpImmediately and suppressSleep.
pub fn wake(mob: Entity<'_>, immediate: bool, suppression: u64) {
    let Some(name) = MOBS
        .get()
        .and_then(|m| m.kind(mob))
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
        .filter(|name| owner_durations(name).is_some())
    else {
        return;
    };
    let suppression = if name == "raevyx" && immediate {
        suppression.max(20)
    } else {
        suppression
    };
    let now = tick_count();
    {
        let mut lock = OWNER_SLEEP.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(all) = lock.as_mut() {
            if immediate {
                if let Some(state) = all.remove(&mob.id()) {
                    // A forced wake must release the temporary command lock. A
                    // mount or explicit command may already have replaced it.
                    if let Some(snapshot) =
                        restore_sleep_order(state.command_snapshot, taming::order_name(mob))
                    {
                        taming::sleep_unlock_command(mob, name, snapshot);
                    }
                    if name == "raevyx" {
                        crate::combat::finish_raevyx_sleep(mob);
                    }
                }
            } else if let Some(state) = all.get_mut(&mob.id()) {
                state.waking.get_or_insert(now);
            }
        }
        if immediate && let Some(mut pressure) = Pressure::read(mob) {
            pressure.command_snapshot = None;
            if let Ok(nbt) = fastnbt::to_bytes(&pressure) {
                mob.set_data(PRESSURE_DATA, &nbt);
            }
        }
    }
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(state) = active.as_mut().and_then(|all| all.get_mut(&mob.id())) {
        state.wake(now, immediate);
    }
    let mut suppressed = SUPPRESSED.lock().unwrap_or_else(PoisonError::into_inner);
    let until = suppressed
        .get_or_insert_default()
        .entry(mob.id())
        .or_default();
    *until = (*until).max(now + suppression);
}

fn suppressed(id: i32, now: u64) -> bool {
    SUPPRESSED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&id))
        .is_some_and(|until| now < *until)
}

pub fn forget(id: i32) {
    if let Some(all) = HOME_LOOKUPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.remove(&id);
    }
    if let Some(all) = DEPTHS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.remove(&id);
    }
    if let Some(all) = OWNER_SLEEP
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.remove(&id);
    }
    if let Some(active) = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        active.remove(&id);
    }
    if let Some(suppressed) = SUPPRESSED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        suppressed.remove(&id);
    }
}

pub fn sweep() {
    let now = tick_count();
    if now.is_multiple_of(200)
        && let Some(all) = HOME_LOOKUPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        all.retain(|_, state| now.saturating_sub(state.seen) < 400);
    }
    if now.is_multiple_of(200)
        && let Some(all) = DEPTHS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        all.retain(|_, state| now.saturating_sub(state.seen) < 400);
    }
    if now.is_multiple_of(200)
        && let Some(all) = OWNER_SLEEP
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        all.retain(|_, state| now.saturating_sub(state.seen) < 400);
    }
    if now.is_multiple_of(200)
        && let Some(active) = ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        active.retain(|_, state| now.saturating_sub(state.seen) < 400);
    }
    if now.is_multiple_of(200)
        && let Some(all) = SUPPRESSED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        all.retain(|_, until| *until > now);
    }
}

// The roost's pre-entry settling clock must not bank time through a target.
// Once sleeping or transitioning, the existing continuation/wake path owns it.
fn ready_after_settling(
    settled_since: &mut Option<u64>,
    now: u64,
    sleeping: bool,
    has_target: impl FnOnce() -> bool,
) -> bool {
    if !sleeping && has_target() {
        *settled_since = None;
        return false;
    }
    now.saturating_sub(*settled_since.get_or_insert(now)) >= SETTLE_TICKS
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let id = mob.id();
    let now = tick_count();
    if phase == goal_phase::CAN_START && !(now + id as u64).is_multiple_of(CHECK_INTERVAL) {
        return false;
    }

    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let active = active.get_or_insert_default();
    if phase == goal_phase::STOP {
        active.remove(&id);
        crate::swim_route::forget(id);
        ai.stop(mob);
        return false;
    }

    let Some(view) = mob.view() else { return false };
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && (world.dimension_id() != Some("minecraft:overworld")
            || taming::is_tamed(mob)
            || crate::eggs::is_juvenile(mob))
    {
        return false;
    }

    let is_night = night(world);
    let kind = MOBS.get().and_then(|mobs| mobs.kind(mob));
    let varasuchus = kind == Some("saintsdragons:varasuchus");
    let pressure = Pressure::read(mob);
    let sleep_intent = is_night
        || (varasuchus
            && pressure
                .as_ref()
                .is_some_and(|p| p.value >= CRITICAL_PRESSURE));
    if phase == goal_phase::CAN_START {
        if (ai.target(mob).is_some() || suppressed(id, now))
            && !(varasuchus && outside_territory(world, mob))
        {
            return false;
        }
        let Some((roost, profile)) = mob
            .data(DATA)
            .and_then(|nbt| fastnbt::from_bytes::<Roost>(&nbt).ok())
            .zip(Profile::for_mob(mob))
        else {
            return false;
        };
        if !sleep_intent && horizontal_distance(view.position, roost.home) <= profile.territory {
            return false;
        }
        active.insert(
            id,
            Return {
                roost,
                profile,
                seen: now,
                next_path: now,
                settled_since: None,
                sleep_since: None,
                waking_since: None,
                exhaustion: false,
                ground_target: None,
                ground_attempt: None,
                water_entry: None,
                route_retry_at: 0,
            },
        );
        return true;
    }

    let Some(state) = active.get_mut(&id) else {
        return false;
    };
    let ability = varasuchus && species_sleep_blocked(mob, "varasuchus");
    let pressure_wake = !is_night && !varasuchus
        || pressure
            .as_ref()
            .is_some_and(|p| p.should_wake(is_night, state.exhaustion));
    match phase {
        goal_phase::CONTINUE => {
            let target = ai.target(mob).is_some();
            // DragonSleepComponent checks the actual body contact, including
            // lava, rather than the fluid at the center of the dragon's feet.
            let unsafe_fluid = mob.water_contact().is_none_or(|(wet, _, lava)| wet || lava);
            if state.clip(now).is_some() && (target || ability || unsafe_fluid || pressure_wake) {
                let cindervane = kind == Some(crate::CINDERVANE);
                let raevyx = kind == Some("saintsdragons:raevyx");
                let immediate = if cindervane {
                    cindervane_sleep_interrupt(target, unsafe_fluid).unwrap_or(false)
                } else if raevyx {
                    raevyx_sleep_interrupt(target, unsafe_fluid)
                } else {
                    unsafe_fluid && !target
                };
                state.wake(now, immediate);
                if target || unsafe_fluid {
                    let mut all = SUPPRESSED.lock().unwrap_or_else(PoisonError::into_inner);
                    let until = all.get_or_insert_default().entry(id).or_default();
                    *until = (*until).max(
                        now + if target && !cindervane && !raevyx {
                            600
                        } else {
                            200
                        },
                    );
                }
            }
            if let Some(wake) = state.waking_since {
                if now.saturating_sub(wake) < state.profile.wake_up + state.profile.sit_up {
                    return true;
                }
                state.waking_since = None;
                state.settled_since = None;
                state.sleep_since = None;
                state.exhaustion = false;
            }
            if (target || suppressed(id, now)) && !(varasuchus && outside_territory(world, mob)) {
                return false;
            }
            crate::swim_route::wet(world, view.position)
                || sleep_intent
                || state.sleep_since.is_some()
                || horizontal_distance(view.position, state.roost.home)
                    > state.profile.return_radius
        }
        goal_phase::START => {
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            state.seen = now;
            // Running goals also tick between selector continuation checks.
            // Resting through critical pressure is allowed for Varasuchus, but
            // Ignivorus has a separate species-level daylight restriction.
            if pressure_wake && state.sleep_since.is_some() {
                state.wake(now, false);
            }
            if state.waking_since.is_some() {
                ai.stop(mob);
                return false;
            }
            let sleep_site = state.roost.anchor.unwrap_or(state.roost.home);
            let distance = flight::length_squared(flight::offset(
                block(view.position).map(f64::from),
                sleep_site.map(f64::from),
            ));
            let (wet, _, lava) = mob.water_contact().unwrap_or((true, false, true));
            let seek_sleep = sleep_intent || state.sleep_since.is_some();
            if seek_sleep && distance <= state.profile.sleep_radius.powi(2) {
                if ai.navigating(mob) {
                    ai.stop(mob);
                }
                if view.on_ground && !wet && !lava {
                    if ready_after_settling(
                        &mut state.settled_since,
                        now,
                        state.sleep_since.is_some(),
                        || ai.target(mob).is_some(),
                    ) && !crate::hunt::active(id)
                        && !ability
                        && state.sleep_since.is_none()
                        && pressure.is_some_and(|p| {
                            p.ready(is_night, crate::hunger::level(mob), health_ratio(mob))
                        })
                    {
                        state.sleep_since = Some(now);
                        state.exhaustion = !is_night;
                    }
                } else {
                    state.settled_since = None;
                    state.sleep_since = None;
                    state.exhaustion = false;
                }
                if !wet && !lava && view.on_ground {
                    state.reset_route();
                    return false;
                }
            }

            state.settled_since = None;
            state.sleep_since = None;
            state.exhaustion = false;
            let [x, y, z] = if seek_sleep {
                state.roost.anchor.unwrap_or(state.roost.home)
            } else {
                state.roost.home
            }
            .map(f64::from);
            let destination = [x + 0.5, y, z + 0.5];
            if state.ground_target != Some(destination) {
                ai.stop(mob);
                state.reset_route();
                state.ground_target = Some(destination);
                state.next_path = now;
            }
            let swim_speed =
                if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:varasuchus") {
                    0.25
                } else {
                    0.12
                };
            if wet {
                state.water_entry = None;
                state.ground_attempt = None;
            }
            if crate::swim_route::chase(world, mob, view, destination, swim_speed) {
                return false;
            }
            if now < state.route_retry_at {
                ai.stop(mob);
                return false;
            }
            if let Some(entry) = state.water_entry.as_mut() {
                if entry.tick_roost(world, mob, view, destination, now) {
                    return false;
                }
                state.water_entry = None;
                state.ground_attempt = None;
                state.route_retry_at = now + 100;
                ai.stop(mob);
                return false;
            }
            let remaining =
                flight::length_squared(flight::offset(view.position, destination)).sqrt();
            if let Some((started, initial)) = state.ground_attempt {
                let failed = mob
                    .navigation_state()
                    .is_some_and(|nav| nav.stuck || (nav.path_found && !nav.can_reach));
                if (failed || !ai.navigating(mob)) && now.saturating_sub(started) >= 5 {
                    state.ground_attempt = None;
                    if failed || initial - remaining < 2.0 {
                        ai.stop(mob);
                        state.water_entry = Some(crate::combat_volitans::water::Entry::roost());
                        return false;
                    }
                }
            }
            if state.ground_attempt.is_none() && now >= state.next_path {
                state.next_path = now + 20;
                if ai.walk_to(mob, destination, 1.0) {
                    state.ground_attempt = Some((now, remaining));
                } else {
                    state.water_entry = Some(crate::combat_volitans::water::Entry::roost());
                }
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod lookup_tests {
    use super::*;

    fn bounds(min: [i32; 3], max: [i32; 3]) -> StructureBounds {
        let [x, y, z] = min;
        let min = Pos { x, y, z };
        let [x, y, z] = max;
        StructureBounds {
            min,
            max: Pos { x, y, z },
        }
    }

    #[test]
    fn separate_home_and_anchor_budgets_skip_twenty_ticks_and_stop_at_ten() {
        let mut state = HomeLookup::default();
        for n in 0..10 {
            assert!(state.due(n * 21, None));
            assert!(!state.due(n * 21, None));
            assert!(!state.due(n * 21 + 20, None));
        }
        assert!(!state.due(210, None));
        let home = Some([1, 64, 2]);
        for n in 0..10 {
            assert!(state.due(210 + n * 21, home));
            assert!(!state.due(210 + n * 21 + 20, home));
        }
        assert!(!state.due(420, home));
        assert!(!state.due(420, None));
        // Fresh home or reload starts only its own anchor lookup window.
        assert!(state.due(420, Some([1, 64, 3])));
        state.reset_anchor([1, 64, 3]);
        assert!(state.due(420, Some([1, 64, 3])));
        assert!(!state.due(420, None));
        assert!(HomeLookup::default().due(420, home));
    }

    #[test]
    fn actual_containing_piece_selects_its_whole_start_not_first_overall_box() {
        let home = Pos {
            x: -4,
            y: 64,
            z: 10,
        };
        let misleading = bounds([-20, 50, 0], [20, 80, 30]);
        let unrelated = bounds([0, 50, 0], [20, 80, 30]);
        let expected = bounds([-12, 60, 8], [6, 72, 25]);
        let containing = bounds([-12, 60, 8], [-4, 64, 10]);
        let other_piece = bounds([0, 60, 15], [6, 72, 25]);
        let first = [unrelated];
        let second = [containing, other_piece];
        let mut read_calls = Vec::new();
        let found = containing_roost_bounds(home, |index, start, out| {
            read_calls.push((index, out.len()));
            let (overall, pieces) = match index {
                0 => (misleading, first.as_slice()),
                1 => (expected, second.as_slice()),
                _ => return -3,
            };
            *start = overall;
            if !out.is_empty() {
                out.copy_from_slice(pieces);
            }
            pieces.len() as i32
        });
        assert_eq!(found, Some(expected));
        assert_eq!(read_calls, [(0, 0), (0, 1), (1, 0), (1, 2)]);
        assert_eq!(
            search_box(expected),
            Some(([-12., 60., 8.], [7., 73., 26.]))
        );
    }

    #[test]
    fn unavailable_oversized_or_changed_structure_receipt_keeps_home_fallback() {
        let home = Pos { x: 0, y: 64, z: 0 };
        let overall = bounds([-8, 60, -8], [8, 70, 8]);
        for code in [-1, -2, -3] {
            assert!(containing_roost_bounds(home, |_, _, _| code).is_none());
        }
        assert!(
            containing_roost_bounds(home, |_, start, out| {
                *start = overall;
                assert!(out.is_empty());
                4097
            })
            .is_none()
        );
        assert!(
            containing_roost_bounds(home, |_, start, out| {
                *start = overall;
                if out.is_empty() { 1 } else { 0 }
            })
            .is_none()
        );
        assert!(
            containing_roost_bounds(home, |_, start, out| {
                *start = if out.is_empty() {
                    overall
                } else {
                    bounds([-7, 60, -8], [8, 70, 8])
                };
                1
            })
            .is_none()
        );
        assert!(search_box(bounds([0, 70, 0], [1, 69, 1])).is_none());
        assert!(search_box(bounds([i32::MIN, 0, 0], [i32::MAX, 1, 1])).is_none());
    }

    #[test]
    fn nearest_loaded_marker_can_be_in_another_piece_and_ties_use_lower_id() {
        let home = Pos { x: 0, y: 64, z: 0 };
        let min = [-8., 60., -8.];
        let max = [9., 71., 9.];
        assert!(is_anchor_marker("marker", || true));
        assert!(is_anchor_marker("minecraft:marker", || true));
        assert!(!is_anchor_marker("marker", || false));
        assert!(!is_anchor_marker("armor_stand", || true));
        assert_eq!(
            nearest_anchor(
                home,
                min,
                max,
                [
                    (1, [0.5, 64.5, 9.0]),
                    (2, [f64::NAN, 64.5, 0.5]),
                    (11, [4.5, 64.5, 0.5]),
                    (8, [-3.5, 64.5, 0.5]),
                    (9, [8.8, 64.5, 0.5]),
                ]
            ),
            Some([-4, 64, 0])
        );
        assert_eq!(
            nearest_anchor(home, min, max, [(3, [8.9, 64.5, 0.5])]),
            Some([8, 64, 0])
        );
        assert!(nearest_anchor(home, min, max, [(1, [9.0, 64.5, 0.5])]).is_none());
    }
}

#[cfg(test)]
mod sleep_readiness_tests {
    use super::ready_after_settling;

    #[test]
    fn observed_target_resets_pre_entry_settling_before_sleep_can_start() {
        let mut since = None;
        assert!(!ready_after_settling(&mut since, 100, false, || false));
        assert_eq!(since, Some(100));
        assert!(!ready_after_settling(&mut since, 159, false, || false));
        // A target on the exact otherwise-ready boundary cannot start sleep.
        assert!(!ready_after_settling(&mut since, 160, false, || true));
        assert_eq!(since, None);
        assert!(!ready_after_settling(&mut since, 161, false, || false));
        assert!(!ready_after_settling(&mut since, 220, false, || false));
        assert!(ready_after_settling(&mut since, 221, false, || false));
        assert_eq!(since, Some(161));
    }

    #[test]
    fn existing_sleep_and_transition_keep_their_prior_settling_state() {
        let mut since = Some(100);
        assert!(ready_after_settling(&mut since, 160, true, || {
            panic!("existing sleep must not consult the new pre-entry gate")
        }));
        assert_eq!(since, Some(100));
        since = None;
        assert!(!ready_after_settling(&mut since, 161, true, || {
            panic!("existing sleep must preserve the old settling path")
        }));
        assert_eq!(since, Some(161));
    }
}
