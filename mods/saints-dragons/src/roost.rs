use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{content::World, entities::Entity, mob_ai::goal_phase, tick_count};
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
    age: i64,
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
                READY_PRESSURE + crate::ai::random(10_000) as f32 / 1000.0
            } else {
                crate::ai::random(20_000) as f32 / 1000.0
            },
            age: 0,
            command_snapshot: None,
            delay: if preferred {
                60 + crate::ai::random(21) as i64
            } else {
                100 + crate::ai::random(201) as i64
            },
        }
    }

    fn read(mob: Entity<'_>) -> Option<Self> {
        fastnbt::from_bytes(&mob.data(PRESSURE_DATA)?).ok()
    }

    fn save(self, mob: Entity<'_>) {
        if let Ok(nbt) = fastnbt::to_bytes(&self) {
            mob.set_data(PRESSURE_DATA, &nbt);
        }
    }

    fn clear_owner_delay(&mut self, tamed: bool, owner_bed: bool, active: bool) {
        if tamed && (owner_bed || active) {
            self.delay = 0;
        }
    }

    fn tick(&mut self, clip: Option<&str>, preferred: bool, hunger: i32, health: f32) {
        self.age = self.age.saturating_add(1);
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

    fn tick_action_delay(&mut self, handled_sound: bool) {
        if !handled_sound {
            self.delay = (self.delay - 1).max(0);
        }
    }

    fn ready(self, preferred: bool, hunger: i32, health: f32) -> bool {
        self.delay == 0 && self.wants_sleep(preferred, hunger, health)
    }

    fn wants_sleep(self, preferred: bool, hunger: i32, health: f32) -> bool {
        let threshold = READY_PRESSURE + if hunger < 35 { 15.0 } else { 0.0 }
            - if health < 0.35 { 10.0 } else { 0.0 };
        self.value >= threshold.clamp(45.0, CRITICAL_PRESSURE)
            && (preferred || self.value >= CRITICAL_PRESSURE)
    }
}

// Volitans.canSeekSleepDepthNow uses the entity's transient tickCount,
// except when sleep or a sleep transition is already active.
fn volitans_spawn_ready(age: Option<i32>, active: bool) -> bool {
    active || age.is_some_and(|ticks| ticks >= 600)
}

fn preferred_time(name: &str, night: bool) -> bool {
    if matches!(name, "raevyx" | "volitans") {
        !night
    } else {
        night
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

// DragonEntity's normal and immediate wake hooks have the same default
// duration for each supported species. Explicit alerts can extend it.
fn exit_suppression(name: &str) -> u64 {
    match name {
        "atroxiia" | "stegonaut" => 0,
        "cindervane" | "raevyx" | "volitans" => 20,
        _ => 40,
    }
}

fn extend_suppression(all: &mut HashMap<i32, u64>, id: i32, now: u64, ticks: u64) {
    if ticks > 0 {
        let until = all.entry(id).or_default();
        *until = (*until).max(now + ticks);
    }
}

fn suppress(id: i32, now: u64, ticks: u64) {
    let mut all = SUPPRESSED.lock().unwrap_or_else(PoisonError::into_inner);
    extend_suppression(all.get_or_insert_default(), id, now, ticks);
}

// These species run an explicit interruption hook even during entry or exit.
// The remaining environmental checks are ordinary brain sleep decisions.
fn species_interrupt(name: &str, target: bool, wet: bool, lava: bool) -> Option<bool> {
    match name {
        "cindervane" | "varasuchus" if target => Some(false),
        "raevyx" if target || wet || lava => Some(true),
        "cindervane" if wet || lava => Some(true),
        "varasuchus" if wet => Some(true),
        _ => None,
    }
}

fn start_exit(waking: &mut Option<u64>, now: u64) -> bool {
    if waking.is_some() {
        return false;
    }
    *waking = Some(now);
    true
}

fn species_sleep_blocked(mob: Entity<'_>, name: &str) -> bool {
    match name {
        "cindervane" => crate::combat::fire_active(mob) || crate::combat::active_attack(mob).is_some(),
        "varasuchus" => crate::combat_varasuchus::sleep_blocked(mob),
        "volitans" => crate::combat_volitans::sleep_blocked(mob),
        _ => false,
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

// DragonSleepComponent.canSleepInCurrentEnvironment excludes recent combat
// even when the attacker's target has already been cleared.
fn recent_combat(world: World<'_>, mob: Entity<'_>) -> bool {
    world.game_time().is_some_and(|now| {
        MOBS.get()
            .and_then(|mobs| mobs.last_hurt_by_mob(mob))
            .is_some_and(|(_, stamp)| (0..600).contains(&now.saturating_sub(stamp)))
    })
}

fn depth_at(world: World<'_>, at: [f64; 3], height: f64) -> bool {
    let top = at[1] + height;
    let mut pos = flight::cell([at[0], top, at[2]]);
    let last = (top + 10.0).ceil() as i32;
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
impl Depth {
    fn replace_failed_target(&mut self, replacement: Option<[f64; 3]>) -> bool {
        if let Some(at) = replacement
            && self.target != Some(at)
        {
            self.target = Some(at);
            return true;
        }
        false
    }
}
static DEPTHS: Mutex<Option<HashMap<i32, Depth>>> = Mutex::new(None);

// The released scan stops one block above the world's minimum build height
// and at the last valid block below its exclusive maximum. Unknown cells
// are not a water surface or floor.
fn depth_column_bounds(
    y: i32,
    (min, max): (i32, i32),
    mut water: impl FnMut(i32) -> Option<bool>,
    mut clear: impl FnMut(i32) -> Option<bool>,
) -> Option<(i32, i32)> {
    let max_y = (y + 8).min(max - 1);
    let min_y = (y - 24).max(min + 1);
    if y < min_y || y > max_y || !water(y)? {
        return None;
    }
    let mut surface = max_y + 1;
    for cy in y + 1..=max_y {
        if !water(cy)? {
            surface = cy;
            break;
        }
    }
    let mut bottom = min_y;
    for cy in (min_y..=y).rev() {
        if !water(cy)? || !clear(cy)? {
            bottom = cy + 1;
            break;
        }
    }
    Some((bottom, surface))
}

fn depth_column(
    world: World<'_>,
    origin: moddedmc_api::Pos,
    bounds: (i32, i32),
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
    let (bottom, surface) = depth_column_bounds(
        y,
        bounds,
        |cy| {
            world
                .fluid_id(moddedmc_api::Pos { x, y: cy, z })
                .map(|fluid| {
                    matches!(
                        fluid.as_str(),
                        "minecraft:water" | "minecraft:flowing_water"
                    )
                })
        },
        |cy| {
            world
                .collision_shape(moddedmc_api::Pos { x, y: cy, z })
                .map(|shape| shape.is_empty())
        },
    )?;
    let h = (height.ceil() as i32).max(1);
    let radius = ((width * 0.5 - 0.25).ceil() as i32).max(0);
    for cy in (bottom + 2..=(y - 1).min(surface - h - 10)).rev() {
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
        && volitans_spawn_ready(mob.age(), false)
        && Pressure::read(mob).is_some_and(|p| {
            p.wants_sleep(!night(world), crate::hunger::level(mob), health_ratio(mob))
        })
        && !deep_water(world, mob);
    if !eligible {
        return false;
    }
    let find = || {
        let bounds = moddedmc_api::worldgen_lookup::require()
            .ok()?
            .height_bounds(world)?;
        let origin = flight::cell(view.position);
        let column = |pos| {
            depth_column(
                world,
                pos,
                bounds,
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
                && state.replace_failed_target(find())
            {
                crate::swim_route::forget(mob.id());
            }
            false
        }
        _ => false,
    }
}

static ACTIVE: Mutex<Option<HashMap<i32, Return>>> = Mutex::new(None);
static SUPPRESSED: Mutex<Option<HashMap<i32, u64>>> = Mutex::new(None);
static OWNER_SLEEP: Mutex<Option<HashMap<i32, OwnerSleep>>> = Mutex::new(None);

struct OwnerSleep {
    since: u64,
    sit_down: u64,
    fall: u64,
    wake: u64,
    sit_up: u64,
    waking: Option<u64>,
    sit_up_started: Option<u64>,
    seen: u64,
    exhaustion: bool,
    command_snapshot: Option<i32>,
    loop_lead: u64,
}

impl OwnerSleep {
    fn ordinary_wake(
        &self,
        now: u64,
        tamed: bool,
        owner_bed: bool,
        can_sleep: bool,
        preferred: bool,
        pressure: Pressure,
    ) -> bool {
        // The owner's bed handler can interrupt entry. Ordinary brain
        // decisions wait for sleeping=true, even if the loop clip is visible.
        (tamed && !owner_bed)
            || (now.saturating_sub(self.since) >= self.sit_down + self.fall
                && (!can_sleep
                    || (!tamed
                        && (pressure.value <= RESTED_PRESSURE
                            || (!preferred
                                && !self.exhaustion
                                && pressure.value < CRITICAL_PRESSURE)))))
    }

    // The release checks water contact and the saved command when the wake
    // timer expires, then commits to the sit-up animation once triggered.
    fn wake_finished(&mut self, now: u64, name: &str, wet: bool) -> bool {
        let Some(waking) = self.waking else {
            return false;
        };
        if let Some(started) = self.sit_up_started {
            return now.saturating_sub(started) >= self.sit_up;
        }
        if now.saturating_sub(waking) < self.wake {
            return false;
        }
        if self.sit_up == 0 || (name == "volitans" && wet) || self.command_snapshot == Some(1) {
            return true;
        }
        self.sit_up_started = Some(now);
        false
    }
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

fn owner_clip(id: i32) -> Option<&'static str> {
    let lock = OWNER_SLEEP.lock().unwrap_or_else(PoisonError::into_inner);
    let state = lock.as_ref()?.get(&id)?;
    let now = tick_count();
    Some(if state.waking.is_some() {
        if state.sit_up_started.is_some() {
            "sit_up"
        } else {
            "wake_up"
        }
    } else if now.saturating_sub(state.since) < state.sit_down {
        "sit_down"
    } else if now.saturating_sub(state.since) < state.sit_down + state.fall - state.loop_lead {
        "fall_asleep"
    } else {
        "sleep"
    })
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
    let is_night = night(world);
    let preferred = preferred_time(name, is_night);
    let health = health_ratio(mob);
    let hunger = crate::hunger::level(mob);
    let mut pressure = Pressure::read(mob).unwrap_or_else(|| Pressure::initial(preferred));
    let clip = sleep_clip(mob.id());
    pressure.tick(clip, preferred, hunger, health);
    // tickBrainDecisions updates pressure before handling HEARD_STIMULUS.
    // A successful disturbance or sound wake skips ordinary decisions.
    let handled_sound = match crate::senses::take_sleep_sound(mob.id(), now, clip) {
        crate::senses::SleepSoundDecision::None => false,
        crate::senses::SleepSoundDecision::Disturbed => true,
        crate::senses::SleepSoundDecision::Alert => {
            if wake_impl(mob, false, 400) {
                pressure.delay = 20 + crate::ai::random(21) as i64;
                true
            } else {
                false
            }
        }
    };
    pressure.tick_action_delay(handled_sound);
    if handled_sound {
        crate::senses::mark_sleep_sound_handled(mob.id(), now);
    }
    let tamed = taming::is_tamed(mob);
    if !tamed
        && !crate::eggs::is_juvenile(mob)
        && mob.data(DATA).is_some()
        && Profile::for_mob(mob).is_some()
    {
        pressure.save(mob);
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
    let owner_bed = tamed && is_night && owner_asleep;
    let reentry_blocked = SUPPRESSED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .is_some_and(|all| sleep_suppressed(all, mob.id(), now, owner_bed && !handled_sound));
    let current = owner_clip(mob.id());
    if !handled_sound {
        pressure.clear_owner_delay(tamed, owner_bed, current.is_some());
    }
    let Some((wet, _, lava)) = mob.water_contact() else {
        pressure.save(mob);
        return;
    };
    let can_sleep = ai.target(mob).is_none()
        && !recent_combat(world, mob)
        && !crate::hunt::active(mob.id())
        && !reentry_blocked
        && !species_sleep_blocked(mob, name)
        && mobs.passengers(mob).is_empty()
        && mob.vehicle().is_none()
        && ((current.is_some() && name != "volitans") || !flight::active(mob.id()))
        && (!wet || name == "volitans")
        && (name != "volitans"
            || (volitans_spawn_ready(mob.age(), current.is_some())
                && (!wet || deep_water(world, mob))))
        && (!matches!(name, "atroxiia" | "stegonaut" | "ignivorus") || is_night)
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
    if !handled_sound && can_sleep && wants_sleep && !all.contains_key(&mob.id()) {
        let seated = wet || taming::order_name(mob) == "stay";
        let snapshot = taming::sleep_lock_command(mob, name);
        pressure.command_snapshot = snapshot;
        pressure.delay = 20 + crate::ai::random(21) as i64;
        all.insert(
            mob.id(),
            OwnerSleep {
                since: now,
                sit_down: if seated { 0 } else { sit_down },
                fall,
                wake,
                sit_up,
                waking: None,
                sit_up_started: None,
                seen: now,
                exhaustion: !preferred && pressure.value >= CRITICAL_PRESSURE,
                command_snapshot: snapshot,
                loop_lead: if name == "varasuchus" { 3 } else { 0 },
            },
        );
    }
    if let Some(state) = all.get_mut(&mob.id()) {
        state.seen = now;
        let interrupt = species_interrupt(name, ai.target(mob).is_some(), wet, lava);
        if interrupt == Some(true) {
            all.remove(&mob.id());
            pressure.command_snapshot = None;
            pressure.delay = 40 + crate::ai::random(21) as i64;
            suppress(mob.id(), now, 200);
            pressure.save(mob);
            return;
        }
        if interrupt == Some(false) {
            suppress(mob.id(), now, 200);
        }
        if (interrupt == Some(false)
            || (!handled_sound
                && state.ordinary_wake(now, tamed, owner_bed, can_sleep, preferred, pressure)))
            && start_exit(&mut state.waking, now)
        {
            suppress(mob.id(), now, exit_suppression(name));
            if interrupt != Some(false) {
                pressure.delay = 20 + crate::ai::random(21) as i64;
            }
        }
        if state.wake_finished(now, name, wet) {
            if let Some(snapshot) = state.command_snapshot {
                taming::sleep_unlock_command(mob, name, snapshot);
            }
            all.remove(&mob.id());
            pressure.command_snapshot = None;
            // updatePhase applies the idle delay before the owner-bed handler.
            pressure.delay = if owner_bed {
                0
            } else {
                40 + crate::ai::random(21) as i64
            };
        } else {
            ai.stop(mob);
            mob.change(&moddedmc_api::entities::EntityChange {
                mask: moddedmc_api::entities::SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
        }
    }
    pressure.save(mob);
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Roost {
    home: [i32; 3],
    anchor: Option<[i32; 3]>,
}

impl Roost {
    fn at_sleep_site(&self, position: [f64; 3], radius: f64) -> bool {
        let site = self.anchor.unwrap_or(self.home);
        flight::length_squared(flight::offset(
            block(position).map(f64::from),
            site.map(f64::from),
        )) <= radius.powi(2)
    }

    fn save(self, mob: Entity<'_>) {
        if let Ok(nbt) = fastnbt::to_bytes(&self) {
            mob.set_data(DATA, &nbt);
        }
    }

    fn resolve_anchor(&mut self, world: World<'_>, mob: Entity<'_>) {
        let Some(entities) = ENTITIES.get() else {
            return;
        };
        let center = self.home.map(|coordinate| f64::from(coordinate) + 0.5);
        // shortcut: both released anchors are within two blocks of their resident's spawn.
        // Custom templates can fall back to the spawn block if they move the anchor farther away.
        let nearest = entities
            .entities_in(
                world,
                center.map(|coordinate| coordinate - 2.0),
                center.map(|coordinate| coordinate + 2.0),
                mob.id(),
            )
            .into_iter()
            .filter_map(|id| {
                entities.with_entity(world, id, |entity| {
                    if entity.type_id() != "marker" || !entity.has_scoreboard_tag(ANCHOR_TAG) {
                        return None;
                    }
                    let position = entity.view()?.position;
                    let distance = flight::length_squared(flight::offset(position, center));
                    Some((distance, id, block(position)))
                })?
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if let Some((_, _, anchor)) = nearest {
            self.anchor = Some(anchor);
            self.save(mob);
        }
    }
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
    ground_target: Option<[f64; 3]>,
    ground_attempt: Option<(u64, f64)>,
    water_entry: Option<crate::combat_volitans::water::Entry>,
    route_retry_at: u64,
    returning_to_territory: bool,
}

impl Return {
    fn at_sleep_site(&self, position: [f64; 3]) -> bool {
        self.roost
            .at_sleep_site(position, self.profile.sleep_radius)
    }

    fn needs_territory_return(&mut self, position: [f64; 3]) -> bool {
        let distance = horizontal_distance(position, self.roost.home);
        self.returning_to_territory |= distance > self.profile.territory;
        self.returning_to_territory && distance > self.profile.return_radius
    }

    // DragonRoostComponent.tickSleepReadiness: an interrupted settling period
    // must start over. Ground contact is required for entry, not ongoing sleep.
    fn settled(&mut self, now: u64, eligible: bool) -> bool {
        if !eligible {
            self.settled_since = None;
            return false;
        }
        now.saturating_sub(*self.settled_since.get_or_insert(now)) >= SETTLE_TICKS
    }

    // Anchored wild sleep starts during the preferred period, so it is
    // never exhaustion sleep. The animation loop can lead actual sleep.
    fn fully_entered(&self, now: u64) -> bool {
        self.sleep_since.is_some_and(|since| {
            now.saturating_sub(since) >= self.profile.sit_down + self.profile.fall_asleep
        })
    }

    fn pressure_requires_wake(
        &self,
        now: u64,
        night: bool,
        night_only: bool,
        pressure: Option<Pressure>,
    ) -> bool {
        if !self.fully_entered(now) {
            return false;
        }
        pressure.is_some_and(|p| p.value <= RESTED_PRESSURE)
            || (!night && (night_only || pressure.is_none_or(|p| p.value < CRITICAL_PRESSURE)))
    }

    fn reset_route(&mut self) {
        self.ground_target = None;
        self.ground_attempt = None;
        self.water_entry = None;
        self.route_retry_at = 0;
    }

    fn wake(&mut self, now: u64, immediate: bool) -> bool {
        if immediate {
            self.settled_since = None;
            self.sleep_since = None;
            self.waking_since = None;
        } else if self.clip(now).is_some() {
            return start_exit(&mut self.waking_since, now);
        } else {
            self.settled_since = None;
            self.sleep_since = None;
        }
        false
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

fn night(world: World<'_>) -> bool {
    world
        .day_time()
        .is_some_and(|time| !time.fixed_time && time.ticks.rem_euclid(24000) >= 12000)
}

// DragonRoostComponent.wantsToReturnToSleepSite includes critical pressure
// outside the preferred period. Movement intent ignores the sleep action delay.
fn wants_sleep_return(night: bool, pressure: Option<Pressure>) -> bool {
    night || pressure.is_some_and(|p| p.value >= CRITICAL_PRESSURE)
}

// This goal also owns nighttime settling and sleep, unlike Java's separate
// return behavior. In daylight it must release movement after dry arrival.
fn needs_sleep_goal(night: bool, at_site: bool, wet: bool) -> bool {
    night || !at_site || wet
}

/// A wild resident returning to its territory or entering its normal sleep period.
pub(crate) fn suspends_wandering(world: World<'_>, mob: Entity<'_>) -> bool {
    if world.dimension_id() != Some("minecraft:overworld") || taming::is_tamed(mob) {
        return false;
    }
    let Some((roost, profile)) = mob
        .data(DATA)
        .and_then(|nbt| fastnbt::from_bytes::<Roost>(&nbt).ok())
        .zip(Profile::for_mob(mob))
    else {
        return false;
    };
    mob.view().is_some_and(|view| {
        horizontal_distance(view.position, roost.home) > profile.territory || night(world)
    })
}

pub(crate) fn allows_wander_target(world: World<'_>, mob: Entity<'_>, target: [f64; 3]) -> bool {
    if world.dimension_id() != Some("minecraft:overworld") || taming::is_tamed(mob) {
        return true;
    }
    let Some((roost, profile)) = mob
        .data(DATA)
        .and_then(|nbt| fastnbt::from_bytes::<Roost>(&nbt).ok())
        .zip(Profile::for_mob(mob))
    else {
        return true;
    };
    let radius = if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:ignivorus") {
        56.0
    } else {
        profile.territory
    };
    horizontal_distance(target, roost.home) <= radius
}

pub fn set_home(mob: Entity<'_>, position: [f64; 3]) {
    Roost {
        home: block(position),
        anchor: None,
    }
    .save(mob);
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
    wake_impl(mob, immediate, suppression);
}

fn wake_impl(mob: Entity<'_>, immediate: bool, suppression: u64) -> bool {
    let Some(name) = MOBS
        .get()
        .and_then(|m| m.kind(mob))
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
        .filter(|name| owner_durations(name).is_some())
    else {
        return false;
    };
    let now = tick_count();
    let mut started = false;
    {
        let mut lock = OWNER_SLEEP.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(all) = lock.as_mut() {
            if immediate {
                all.remove(&mob.id());
            } else if let Some(state) = all.get_mut(&mob.id()) {
                started = start_exit(&mut state.waking, now);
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
        started |= state.wake(now, immediate);
    }
    // A repeated alert still extends its explicit suppression, but does not
    // restart the ordinary exit or its species-specific cooldown.
    let ordinary = if immediate || started {
        exit_suppression(name)
    } else {
        0
    };
    suppress(mob.id(), now, suppression.max(ordinary));
    started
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

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let id = mob.id();
    let now = tick_count();
    let handled_sound = crate::senses::sleep_sound_handled(id, now);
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
    if phase == goal_phase::CAN_START {
        if ai.target(mob).is_some() || suppressed(id, now) || crate::breed::in_love(mob) {
            return false;
        }
        let Some((mut roost, profile)) = mob
            .data(DATA)
            .and_then(|nbt| fastnbt::from_bytes::<Roost>(&nbt).ok())
            .zip(Profile::for_mob(mob))
        else {
            return false;
        };
        let sleep_return = wants_sleep_return(is_night, Pressure::read(mob));
        let outside = horizontal_distance(view.position, roost.home) > profile.territory;
        if !sleep_return && !outside {
            return false;
        }
        if roost.anchor.is_none() {
            roost.resolve_anchor(world, mob);
        }
        let wet = mob.water_contact().is_some_and(|(wet, _, _)| wet);
        if sleep_return
            && !needs_sleep_goal(
                is_night,
                roost.at_sleep_site(view.position, profile.sleep_radius),
                wet,
            )
            && !outside
        {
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
                ground_target: None,
                ground_attempt: None,
                water_entry: None,
                route_retry_at: 0,
                returning_to_territory: !sleep_return && outside,
            },
        );
        return true;
    }

    let Some(state) = active.get_mut(&id) else {
        return false;
    };
    let kind = MOBS.get().and_then(|mobs| mobs.kind(mob));
    let night_only = kind == Some("saintsdragons:ignivorus");
    let ability =
        kind == Some("saintsdragons:varasuchus") && species_sleep_blocked(mob, "varasuchus");
    match phase {
        goal_phase::CONTINUE => {
            let target = ai.target(mob).is_some();
            let busy = recent_combat(world, mob) || crate::hunt::active(id);
            // DragonSleepComponent checks the actual body contact, including
            // lava, rather than the fluid at the center of the dragon's feet.
            let contact = mob.water_contact();
            let unsafe_fluid = contact.is_none_or(|(wet, _, lava)| wet || lava);
            if state.clip(now).is_some() {
                let interrupt = species_interrupt(
                    if night_only {
                        "ignivorus"
                    } else {
                        "varasuchus"
                    },
                    target,
                    contact.is_some_and(|(wet, _, _)| wet),
                    contact.is_some_and(|(_, _, lava)| lava),
                );
                if let Some(immediate) = interrupt {
                    state.wake(now, immediate);
                    suppress(id, now, 200);
                } else if !handled_sound
                    && state.fully_entered(now)
                    && (target
                        || busy
                        || ability
                        || unsafe_fluid
                        || suppressed(id, now)
                        || state.pressure_requires_wake(
                            now,
                            is_night,
                            night_only,
                            Pressure::read(mob),
                        )
                        || !state.at_sleep_site(view.position))
                    && state.wake(now, false)
                {
                    suppress(id, now, 40);
                    if let Some(mut pressure) = Pressure::read(mob) {
                        pressure.delay = 20 + crate::ai::random(21) as i64;
                        pressure.save(mob);
                    }
                }
            }
            if let Some(wake) = state.waking_since {
                if now.saturating_sub(wake) < state.profile.wake_up + state.profile.sit_up {
                    return true;
                }
                state.waking_since = None;
                state.settled_since = None;
                state.sleep_since = None;
                // DragonSleepComponent applies a 40–60 tick action cooldown
                // on the transition from waking to idle.
                if let Some(mut pressure) = Pressure::read(mob) {
                    pressure.delay = 40 + crate::ai::random(21) as i64;
                    if let Ok(nbt) = fastnbt::to_bytes(&pressure) {
                        mob.set_data(PRESSURE_DATA, &nbt);
                    }
                }
            }
            if state.sleep_since.is_some() {
                return true;
            }
            if target || suppressed(id, now) || crate::breed::in_love(mob) {
                return false;
            }
            let wet = mob.water_contact().is_some_and(|(wet, _, _)| wet);
            if wants_sleep_return(is_night, Pressure::read(mob)) {
                return needs_sleep_goal(is_night, state.at_sleep_site(view.position), wet);
            }
            state.needs_territory_return(view.position)
        }
        goal_phase::START => {
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            state.seen = now;
            // Running goals also tick between selector continuation checks.
            // Check the same wake conditions between selector checks rather
            // than dropping straight into return movement at dawn.
            let at_sleep_site = state.at_sleep_site(view.position);
            if !handled_sound
                && state.fully_entered(now)
                && (!at_sleep_site
                    || state.pressure_requires_wake(now, is_night, night_only, Pressure::read(mob)))
                && state.wake(now, false)
            {
                suppress(id, now, 40);
                if let Some(mut pressure) = Pressure::read(mob) {
                    pressure.delay = 20 + crate::ai::random(21) as i64;
                    pressure.save(mob);
                }
            }
            if state.clip(now).is_some() {
                ai.stop(mob);
                return false;
            }
            let (wet, _, lava) = mob.water_contact().unwrap_or((true, false, true));
            if is_night && at_sleep_site {
                if ai.navigating(mob) {
                    ai.stop(mob);
                }
                if view.on_ground && !wet && !lava {
                    let eligible = ai.target(mob).is_none() && !ability;
                    if state.settled(now, eligible)
                        && !crate::hunt::active(id)
                        && !recent_combat(world, mob)
                        && !suppressed(id, now)
                        && Pressure::read(mob).is_some_and(|p| {
                            p.ready(is_night, crate::hunger::level(mob), health_ratio(mob))
                        })
                    {
                        state.sleep_since.get_or_insert(now);
                    }
                } else {
                    state.settled_since = None;
                    state.sleep_since = None;
                }
                if !wet && !lava && view.on_ground {
                    state.reset_route();
                    return false;
                }
            }

            state.settled_since = None;
            state.sleep_since = None;
            let sleep_return = wants_sleep_return(is_night, Pressure::read(mob));
            if now >= state.next_path && sleep_return && state.roost.anchor.is_none() {
                state.roost.resolve_anchor(world, mob);
            }
            if (sleep_return
                && !needs_sleep_goal(is_night, state.at_sleep_site(view.position), wet))
                || (!sleep_return && !state.needs_territory_return(view.position))
            {
                ai.stop(mob);
                state.reset_route();
                return false;
            }
            let [x, y, z] = if sleep_return {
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
                let failed = mob.navigation_state().is_some_and(|nav| {
                    nav.stuck || (nav.path_found && !nav.can_reach)
                });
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
mod tests {
    use super::*;

    #[test]
    fn volitans_depth_scan_respects_build_bounds_and_loaded_water() {
        assert_eq!(
            depth_column_bounds(10, (0, 16), |_| Some(true), |_| Some(true)),
            Some((1, 16))
        );
        assert_eq!(
            depth_column_bounds(10, (-64, 320), |y| Some(y < 15), |y| Some(y > 2)),
            Some((3, 15))
        );
        assert_eq!(
            depth_column_bounds(
                10,
                (-64, 320),
                |y| (y != 12).then_some(true),
                |_| Some(true)
            ),
            None
        );
        assert_eq!(
            depth_column_bounds(10, (-64, 320), |_| Some(true), |y| (y != 8).then_some(true)),
            None
        );
    }

    #[test]
    fn volitans_failed_depth_route_retains_target_without_replacement() {
        let original = [0.5, 10.5, 0.5];
        let replacement = [4.5, 8.5, 0.5];
        let mut depth = Depth {
            target: Some(original),
            ..Depth::default()
        };
        assert!(!depth.replace_failed_target(None));
        assert_eq!(depth.target, Some(original));
        assert!(!depth.replace_failed_target(Some(original)));
        assert!(depth.replace_failed_target(Some(replacement)));
        assert_eq!(depth.target, Some(replacement));
    }

    #[test]
    fn varasuchus_sleep_refusal_covers_both_transitions() {
        let mut state = Return {
            roost: Roost {
                home: [0; 3],
                anchor: None,
            },
            profile: Profile {
                territory: 48.0,
                return_radius: 32.0,
                sleep_radius: 3.0,
                sit_down: 22,
                fall_asleep: 42,
                wake_up: 129,
                sit_up: 22,
                loop_lead: 3,
            },
            seen: 0,
            next_path: 0,
            settled_since: Some(10),
            sleep_since: None,
            waking_since: None,
            ground_target: None,
            ground_attempt: None,
            water_entry: None,
            route_retry_at: 0,
            returning_to_territory: false,
        };
        assert!(state.at_sleep_site([3.9, 0.0, 0.0]));
        assert!(!state.at_sleep_site([4.0, 0.0, 0.0]));
        assert!(!state.at_sleep_site([0.0, 4.0, 0.0]));
        assert!(!state.needs_territory_return([40.5, 0.0, 0.5]));
        assert!(state.needs_territory_return([49.5, 0.0, 0.5]));
        assert!(state.needs_territory_return([40.5, 0.0, 0.5]));
        assert!(!state.needs_territory_return([32.5, 0.0, 0.5]));
        assert!(!state.settled(99, false));
        assert!(!state.settled(100, true));
        assert!(!state.settled(159, true));
        assert!(state.settled(160, true));
        assert_eq!(state.clip(159), None);
        state.sleep_since = Some(160);
        assert_eq!(state.clip(160), Some("sit_down"));
        assert_eq!(state.clip(181), Some("sit_down"));
        assert_eq!(state.clip(182), Some("fall_asleep"));
        assert_eq!(state.clip(201), Some("fall_asleep"));
        assert_eq!(state.clip(220), Some("fall_asleep"));
        assert_eq!(state.clip(221), Some("sleep"));
        let mut pressure = Pressure {
            value: CRITICAL_PRESSURE,
            age: 600,
            delay: 0,
            command_snapshot: None,
        };
        // The loop leads the true sleeping phase by three ticks.
        assert!(!state.pressure_requires_wake(221, false, true, Some(pressure)));
        assert!(!state.pressure_requires_wake(224, false, false, Some(pressure)));
        assert!(state.pressure_requires_wake(224, false, true, Some(pressure)));
        pressure.value = CRITICAL_PRESSURE - 0.01;
        assert!(state.pressure_requires_wake(224, false, false, Some(pressure)));
        assert!(!state.pressure_requires_wake(224, true, false, Some(pressure)));
        pressure.value = RESTED_PRESSURE;
        assert!(state.pressure_requires_wake(224, true, false, Some(pressure)));
        state.wake(300, false);
        assert_eq!(state.clip(300), Some("wake_up"));
        state.wake(350, false);
        assert_eq!(state.waking_since, Some(300));
        assert_eq!(state.clip(428), Some("wake_up"));
        assert_eq!(state.clip(429), Some("sit_up"));
        state.wake(429, true);
        assert_eq!(state.clip(429), None);
    }

    #[test]
    fn critical_pressure_returns_to_anchor_without_daytime_settling() {
        let mut pressure = Pressure {
            value: CRITICAL_PRESSURE - 0.01,
            age: 600,
            delay: 40,
            command_snapshot: None,
        };
        assert!(!wants_sleep_return(false, Some(pressure)));
        assert!(wants_sleep_return(true, Some(pressure)));
        pressure.value = CRITICAL_PRESSURE;
        assert!(wants_sleep_return(false, Some(pressure)));
        assert!(!pressure.ready(false, 100, 1.0));
        assert!(needs_sleep_goal(false, false, false));
        assert!(needs_sleep_goal(false, true, true));
        assert!(!needs_sleep_goal(false, true, false));
        assert!(needs_sleep_goal(true, true, false));
        let roost = Roost {
            home: [0; 3],
            anchor: Some([10, 0, 0]),
        };
        assert!(!roost.at_sleep_site([0.5, 0.0, 0.5], 3.0));
        assert!(roost.at_sleep_site([10.5, 0.0, 0.5], 3.0));
    }

    #[test]
    fn pressure_matches_release_thresholds_and_rates() {
        let mut p = Pressure {
            value: 65.0,
            age: 0,
            delay: 0,
            command_snapshot: None,
        };
        assert!(p.ready(true, 100, 1.0));
        assert!(!p.ready(false, 100, 1.0));
        assert!(!p.ready(true, 34, 1.0));
        p.value = 55.0;
        assert!(p.ready(true, 100, 0.34));
        p.value = 92.0;
        assert!(p.ready(false, 100, 1.0));
        let before = p.value;
        p.tick(None, true, 100, 1.0);
        assert!((p.value - before - 100.0 / 9000.0).abs() < 0.00001);
        let before = p.value;
        p.tick(Some("sleep"), true, 100, 1.0);
        assert!((before - p.value - 100.0 / 7200.0).abs() < 0.00001);
        let bytes = fastnbt::to_bytes(&p).unwrap();
        let saved: Pressure = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(saved.value, p.value);
    }

    #[test]
    fn volitans_depth_intent_ignores_action_delay_but_entry_does_not() {
        let mut pressure = Pressure {
            value: READY_PRESSURE,
            age: 1200,
            delay: 40,
            command_snapshot: None,
        };
        assert!(pressure.wants_sleep(true, 100, 1.0));
        assert!(!pressure.ready(true, 100, 1.0));
        assert!(!pressure.wants_sleep(false, 100, 1.0));
        assert!(!pressure.wants_sleep(true, 34, 1.0));
        pressure.value = CRITICAL_PRESSURE;
        assert!(pressure.wants_sleep(false, 100, 1.0));
        pressure.delay = 0;
        assert!(pressure.ready(false, 100, 1.0));

        // Persisted pressure age cannot bypass the grace on a reloaded entity.
        assert!(!volitans_spawn_ready(Some(0), false));
        assert!(!volitans_spawn_ready(Some(599), false));
        assert!(volitans_spawn_ready(Some(600), false));
        assert!(volitans_spawn_ready(Some(0), true));
        assert!(!volitans_spawn_ready(None, false));
    }

    #[test]
    fn owner_bed_and_active_wake_clear_action_delay() {
        let mut all = HashMap::from([(1, 100), (2, 100)]);
        assert!(sleep_suppressed(&mut all, 1, 50, false));
        assert!(!sleep_suppressed(&mut all, 1, 50, true));
        assert!(!sleep_suppressed(&mut all, 1, 51, false));
        assert!(sleep_suppressed(&mut all, 2, 51, false));
        assert!(!sleep_suppressed(&mut all, 2, 100, false));
        let mut pressure = Pressure {
            value: 10.0,
            age: 600,
            delay: 100,
            command_snapshot: None,
        };
        pressure.clear_owner_delay(true, false, false);
        assert_eq!(pressure.delay, 100);
        pressure.clear_owner_delay(false, false, true);
        assert_eq!(pressure.delay, 100);
        pressure.clear_owner_delay(true, true, false);
        assert_eq!(pressure.delay, 0);
        pressure.delay = 25;
        pressure.clear_owner_delay(true, false, true);
        assert_eq!(pressure.delay, 0);
    }

    #[test]
    fn remembered_sound_skips_action_countdown_but_not_pressure_update() {
        let mut pressure = Pressure {
            value: 80.0,
            age: 600,
            delay: 30,
            command_snapshot: None,
        };
        pressure.tick(Some("sleep"), true, 100, 1.0);
        pressure.tick_action_delay(true);
        assert_eq!(pressure.age, 601);
        assert!(pressure.value < 80.0);
        assert_eq!(pressure.delay, 30);
        let rested = pressure.value;
        pressure.tick(Some("wake_up"), true, 100, 1.0);
        pressure.tick_action_delay(false);
        assert_eq!(pressure.value, rested);
        assert_eq!(pressure.delay, 29);
    }

    #[test]
    fn ordinary_exit_suppression_does_not_restart_on_repeated_alert() {
        let mut all = HashMap::new();
        let mut waking = None;
        for (name, ticks) in [
            ("atroxiia", 0),
            ("stegonaut", 0),
            ("cindervane", 20),
            ("raevyx", 20),
            ("volitans", 20),
            ("varasuchus", 40),
            ("ignivorus", 40),
        ] {
            assert_eq!(exit_suppression(name), ticks);
        }
        assert!(start_exit(&mut waking, 100));
        extend_suppression(&mut all, 1, 100, exit_suppression("varasuchus"));
        assert!(sleep_suppressed(&mut all, 1, 139, false));
        assert!(!sleep_suppressed(&mut all, 1, 140, false));
        assert!(!start_exit(&mut waking, 120));
        extend_suppression(&mut all, 1, 120, 400);
        extend_suppression(&mut all, 1, 130, 40);
        assert_eq!(waking, Some(100));
        assert_eq!(all[&1], 520);
        assert_eq!(
            species_interrupt("cindervane", true, true, false),
            Some(false)
        );
        assert_eq!(
            species_interrupt("cindervane", false, false, true),
            Some(true)
        );
        assert_eq!(species_interrupt("raevyx", true, false, false), Some(true));
        assert_eq!(
            species_interrupt("varasuchus", false, true, false),
            Some(true)
        );
        assert_eq!(species_interrupt("ignivorus", false, true, false), None);
        assert_eq!(species_interrupt("volitans", false, true, false), None);
    }

    #[test]
    fn wild_brain_wake_waits_for_full_entry_unless_explicitly_interrupted() {
        let mut state = OwnerSleep {
            since: 100,
            sit_down: 22,
            fall: 42,
            wake: 129,
            sit_up: 22,
            waking: None,
            sit_up_started: None,
            seen: 100,
            exhaustion: false,
            command_snapshot: None,
            loop_lead: 3,
        };
        let mut pressure = Pressure {
            value: RESTED_PRESSURE,
            age: 600,
            delay: 0,
            command_snapshot: None,
        };
        assert!(!state.ordinary_wake(161, false, false, true, true, pressure));
        assert!(!state.ordinary_wake(163, false, false, false, false, pressure));
        assert!(state.ordinary_wake(164, false, false, true, true, pressure));
        assert!(state.ordinary_wake(110, true, false, true, true, pressure));
        pressure.value = CRITICAL_PRESSURE;
        assert!(!state.ordinary_wake(164, false, false, true, false, pressure));
        pressure.value = CRITICAL_PRESSURE - 0.01;
        assert!(state.ordinary_wake(164, false, false, true, false, pressure));
        state.exhaustion = true;
        assert!(!state.ordinary_wake(164, false, false, true, false, pressure));
        assert!(state.ordinary_wake(164, false, false, false, false, pressure));
    }

    #[test]
    fn volitans_chooses_sit_up_at_wake_boundary() {
        let state = || OwnerSleep {
            since: 0,
            sit_down: 0,
            fall: 51,
            wake: 43,
            sit_up: 26,
            waking: Some(100),
            sit_up_started: None,
            seen: 100,
            exhaustion: false,
            command_snapshot: Some(0),
            loop_lead: 0,
        };
        // Entered sleep in water but reaches dry land before the wake ends.
        let mut dry = state();
        assert!(!dry.wake_finished(142, "volitans", true));
        assert!(!dry.wake_finished(143, "volitans", false));
        assert_eq!(dry.sit_up_started, Some(143));
        // A later water contact cannot restart or cancel the sit-up timer.
        assert!(!dry.wake_finished(168, "volitans", true));
        assert!(dry.wake_finished(169, "volitans", false));
        let mut wet = state();
        assert!(!wet.wake_finished(142, "volitans", false));
        assert!(wet.wake_finished(143, "volitans", true));
        assert_eq!(wet.sit_up_started, None);
        let mut seated = state();
        seated.command_snapshot = Some(1);
        assert!(seated.wake_finished(143, "volitans", false));
        let mut ignivorus = state();
        ignivorus.sit_up = 0;
        assert!(ignivorus.wake_finished(143, "ignivorus", false));
    }
}
