//! 0.9.88 breeding: crouch-feeding a tame adult its food puts it in love, and two tame adults of
//! one species and opposite sexes in love court for a few seconds and lay that species' egg.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    abi::EntityBody,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_FLYING, Entity, EntityChange, SET_MOTION},
    interaction::{UseMob, UseResult},
    mob_ai::goal_phase,
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{ENTITIES, MOB_AI, MOBS, TAGS, ai::random, appearance::Appearance, taming};

pub const GOAL: u64 = 13;
/// Vanilla `Animal.setInLove`.
const LOVE_TICKS: u64 = 600;
/// `setAge(6000)` after laying.
const COOLDOWN_TICKS: u64 = 6000;
const FEED_COOLDOWN: u64 = 61;
const MAX_ATTEMPT_TICKS: u64 = 300;
const AQUATIC_AND_LIVE_BIRTH_TICKS: u8 = 60;
// DragonBreedBehaviour.java:39-40, 199-203.
const MIN_RETRY_TICKS: u64 = 40;
const MAX_RETRY_TICKS: u64 = 80;
// DragonBreedBehaviour.java:33, 152-163. All six ground profiles use BREED_SPEED = 1.0.
const GROUND_COURTSHIP_SPEED: f64 = 0.55;

/// A species' `BREED_PARTNER_RANGE` and `BREED_DISTANCE_SQR`.
struct Breeder {
    name: &'static str,
    range: f64,
    distance_sqr: f64,
}

const BREEDERS: [Breeder; 8] = [
    Breeder {
        name: "atroxiia",
        range: 20.0,
        distance_sqr: 36.0,
    },
    Breeder {
        name: "cindervane",
        range: 20.0,
        distance_sqr: 2500.0,
    },
    Breeder {
        name: "ignivorus",
        range: 20.0,
        distance_sqr: 2500.0,
    },
    Breeder {
        name: "raevyx",
        range: 8.0,
        distance_sqr: 16.0,
    },
    Breeder {
        name: "stegonaut",
        range: 20.0,
        distance_sqr: 2500.0,
    },
    Breeder {
        name: "varasuchus",
        range: 30.0,
        distance_sqr: 16.0,
    },
    Breeder {
        name: "volitans",
        range: 20.0,
        distance_sqr: 16.0,
    },
    Breeder {
        name: "nulljaw",
        range: 24.0,
        distance_sqr: 9.0,
    },
];

impl Breeder {
    fn breeds_off_ground(&self) -> bool {
        matches!(self.name, "volitans" | "nulljaw")
    }

    fn feed_ticks(&self) -> u64 {
        match self.name {
            "nulljaw" => 24,
            "atroxiia" => 40,
            "stegonaut" => 0,
            _ => FEED_COOLDOWN,
        }
    }
}

#[derive(Clone, Copy)]
enum CourtshipTimer {
    Coordinated(u64),
    WaitingForPartner,
    ActiveTicks(u8),
}

impl CourtshipTimer {
    fn tick(&mut self, now: u64) -> bool {
        match self {
            Self::Coordinated(egg_at) => now >= *egg_at,
            Self::WaitingForPartner => false,
            Self::ActiveTicks(ticks) => {
                *ticks = ticks.saturating_add(1).min(AQUATIC_AND_LIVE_BIRTH_TICKS);
                *ticks == AQUATIC_AND_LIVE_BIRTH_TICKS
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Courtship {
    partner: i32,
    timer: CourtshipTimer,
    ends: u64,
    laying: bool,
}

#[derive(Default)]
struct State {
    fed: HashMap<i32, u64>,
    courting: HashMap<i32, Courtship>,
    retry_until: HashMap<i32, u64>,
}

impl State {
    fn claim_laying(&mut self, id: i32, partner: i32) -> bool {
        if !self
            .courting
            .get(&partner)
            .is_some_and(|court| court.partner == id && !court.laying)
        {
            return false;
        }
        let Some(court) = self
            .courting
            .get_mut(&id)
            .filter(|court| court.partner == partner && !court.laying)
        else {
            return false;
        };
        court.laying = true;
        true
    }

    fn retry_ready(&mut self, id: i32, now: u64) -> bool {
        if self.retry_until.get(&id).is_some_and(|&until| now < until) {
            return false;
        }
        self.retry_until.remove(&id);
        true
    }

    // The host pair reservation is shared. Lock both participants before releasing it
    // so neither can be reserved again in the gap between their STOP callbacks.
    fn stop_courtship(&mut self, id: i32, now: u64, delays: [u64; 2]) {
        self.retry_until.entry(id).or_insert(now + delays[0]);
        if let Some(court) = self.courting.get(&id)
            && self
                .courting
                .get(&court.partner)
                .is_some_and(|other| other.partner == id)
        {
            self.retry_until
                .entry(court.partner)
                .or_insert(now + delays[1]);
        }
        release(self, id);
    }
}

fn retry_delay() -> u64 {
    MIN_RETRY_TICKS + random(MAX_RETRY_TICKS - MIN_RETRY_TICKS + 1)
}

fn ground_courtship_speed(speed_modifier: f64) -> f64 {
    speed_modifier.min(GROUND_COURTSHIP_SPEED)
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
const DATA: &str = "saintsdragons:breeding";

/// Animal's InLove, LoveCause and positive Age are remaining loaded-entity ticks.
#[derive(Default, Deserialize, Serialize)]
struct Breeding {
    love: i32,
    cooldown: i32,
    cause: Option<[i32; 4]>,
}

impl Breeding {
    fn load(mob: Entity<'_>) -> Self {
        mob.data(DATA)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) {
        if self.love == 0 && self.cooldown == 0 {
            mob.set_data(DATA, &[]);
        } else if let Ok(bytes) = fastnbt::to_bytes(self) {
            mob.set_data(DATA, &bytes);
        }
    }

    fn advance(&mut self) {
        self.love = self.love.saturating_sub(1).max(0);
        self.cooldown = self.cooldown.saturating_sub(1).max(0);
        if self.love == 0 {
            self.cause = None;
        }
    }

    fn cause(&self) -> Option<[u8; 16]> {
        let mut uuid = [0; 16];
        for (chunk, word) in uuid.as_chunks_mut::<4>().0.iter_mut().zip(self.cause?) {
            chunk.copy_from_slice(&word.to_be_bytes());
        }
        Some(uuid)
    }
}

pub(crate) fn in_love(mob: Entity<'_>) -> bool {
    Breeding::load(mob).love > 0
}

pub fn tick_age(mob: Entity<'_>) {
    let mut state = Breeding::load(mob);
    if state.love != 0 || state.cooldown != 0 {
        state.advance();
        state.save(mob);
    }
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default())
}

fn breeder(mob: Entity<'_>) -> Option<&'static Breeder> {
    let name = MOBS.get()?.kind(mob)?.strip_prefix("saintsdragons:")?;
    BREEDERS.iter().find(|breeder| breeder.name == name)
}

pub fn breeds(species: &str) -> bool {
    BREEDERS.iter().any(|breeder| breeder.name == species)
}

pub fn forget(id: i32) {
    with(|state| {
        state.fed.remove(&id);
        state.retry_until.remove(&id);
        release(state, id);
    });
}

fn release(state: &mut State, id: i32) {
    if let Some(court) = state.courting.remove(&id)
        && state
            .courting
            .get(&court.partner)
            .is_some_and(|other| other.partner == id)
    {
        state.courting.remove(&court.partner);
    }
}

fn message(player: Entity<'_>, template: &str, name: &str) {
    if let Some(mobs) = MOBS.get() {
        mobs.message(player, &template.replacen("%s", name, 1), true);
    }
}

// DragonBreedingInteractionHelper.java:29-34 checks food eligibility first.
fn breeding_access(game_mode: Option<i32>, enabled: bool) -> Result<(), UseResult> {
    if game_mode == Some(3) {
        Err(UseResult::Pass)
    } else if !enabled {
        Err(UseResult::Consume)
    } else {
        Ok(())
    }
}

/// `DragonBreedingInteractionHelper.handleBreeding`, for a crouching player with the species'
/// food. None leaves the click to the other handlers.
pub fn feed(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let (player, mob) = (click.player?, click.mob?);
    let breeder = breeder(mob)?;
    let foods = format!("saintsdragons:foods/{}", breeder.name);
    let crouching = if breeder.name == "nulljaw" {
        player.is_crouching() == Some(true)
    } else {
        click.sneaking
    };
    if !crouching || !taming::is_tamed(mob) || !TAGS.get()?.contains("item", &foods, item) {
        return None;
    }
    if let Err(result) = breeding_access(
        MOBS.get()?.game_mode(player),
        crate::config::gameplay("dragonBreedingEnabled"),
    ) {
        if result == UseResult::Pass {
            return None;
        }
        message(player, "Dragon breeding is disabled on this server", "");
        return Some(result);
    }
    let name = crate::roster::display(breeder.name);
    let now = tick_count();
    let id = mob.id();
    let busy = with(|state| {
        state.fed.retain(|_, until| *until > now);
        state.fed.contains_key(&id)
    });
    let shared_cooldown = matches!(
        breeder.name,
        "varasuchus"
            | "nulljaw"
            | "stegonaut"
            | "volitans"
            | "ignivorus"
            | "atroxiia"
            | "raevyx"
            | "cindervane"
    );
    if (breeder.name != "volitans" && busy)
        || (shared_cooldown && !crate::baby::start_eating(mob, 0))
    {
        message(player, "%s is still eating...", name);
        return Some(UseResult::Consume);
    }
    if crate::eggs::is_juvenile(mob) {
        message(player, "%s is too young to breed", name);
        return Some(UseResult::Success);
    }
    let mut breeding = Breeding::load(mob);
    if breeding.cooldown > 0 {
        message(player, "%s is not ready to breed yet", name);
        return Some(UseResult::Success);
    }
    if breeding.love > 0 {
        message(player, "%s is already ready to breed", name);
        return Some(UseResult::Success);
    }
    if shared_cooldown && !crate::baby::start_eating(mob, breeder.feed_ticks()) {
        message(player, "%s is still eating...", name);
        return Some(UseResult::Consume);
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    crate::audio::eat(click.world, mob, item);
    if breeder.name == "ignivorus" {
        crate::multipart::trigger(click.world, mob, "eat");
    }
    if breeder.name != "volitans" && breeder.feed_ticks() > 0 {
        with(|state| state.fed.insert(id, now + breeder.feed_ticks()));
    }
    breeding.love = LOVE_TICKS as i32;
    breeding.cause = MOBS.get().and_then(|mobs| mobs.uuid(player)).map(|uuid| {
        std::array::from_fn(|i| i32::from_be_bytes(uuid[i * 4..i * 4 + 4].try_into().unwrap()))
    });
    breeding.save(mob);
    taming::feed_particles(click.world, mob, true);
    message(player, "%s is ready to breed!", name);
    Some(UseResult::Success)
}

/// `breedingAllowed` and the age half of `canMate`.
fn ready(world: World<'_>, mob: Entity<'_>, breeder: &Breeder) -> bool {
    let wet = mob.water_contact().map_or_else(
        || position(mob).is_some_and(|at| crate::eggs::water_at(world, block(at))),
        |(water, _, _)| water,
    );
    crate::config::gameplay("dragonBreedingEnabled")
        && taming::is_tamed(mob)
        && mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && breeding_medium(
            breeder.name,
            wet,
            breeder.name == "volitans" && crate::combat_volitans::is_burrowing(mob),
            breeder.name == "volitans" && crate::roost::sleep_clip(mob.id()).is_some(),
            breeder.name == "volitans"
                && MOBS
                    .get()
                    .is_some_and(|mobs| !mobs.passengers(mob).is_empty()),
        )
        && {
            let state = Breeding::load(mob);
            state.love > 0 && state.cooldown == 0
        }
}

/// DragonBreedBehaviour.java:205-214 and DragonEntity.java:798-816 do not
/// invoke the species' canBreed() health predicate. The two overrides differ
/// only in medium/locks (VolitansUnderwaterBreedBehaviour.java:65-75,
/// NulljawBreedBehaviour.java:28-34).
fn breeding_medium(name: &str, wet: bool, burrowing: bool, sleeping: bool, mounted: bool) -> bool {
    match name {
        "nulljaw" => true,
        "volitans" => wet && !burrowing && !sleeping && !mounted,
        _ => !wet,
    }
}

fn aerial(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_FLYING != 0
        || crate::flight::active(mob.id())
        || crate::rider_flight::airborne(mob.id(), tick_count())
}

fn position(mob: Entity<'_>) -> Option<[f64; 3]> {
    mob.view().map(|view| view.position)
}

/// `findMate`: the nearest ready dragon of the same species and the other sex that hasn't paired
/// with someone else.
fn find_mate(world: World<'_>, mob: Entity<'_>, breeder: &Breeder) -> Option<i32> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let kind = mobs.kind(mob)?;
    let at = position(mob)?;
    let female = Appearance::is_female(mob);
    let body = mob.body()?;
    let now = tick_count();
    let mut best: Option<(f64, i32)> = None;
    // DragonBreedBehaviour.java:227-232 inflates the entire body on all axes.
    for id in entities.entities_in(
        world,
        body.min.map(|c| c - breeder.range),
        body.max.map(|c| c + breeder.range),
        mob.id(),
    ) {
        if id == mob.id() {
            continue;
        }
        let candidate = entities.with_entity(world, id, |other| {
            let fits = mobs.kind(other) == Some(kind)
                && Appearance::is_female(other) != female
                && ready(world, other, breeder)
                && with(|state| {
                    state.retry_ready(id, now)
                        && state
                            .courting
                            .get(&id)
                            .is_none_or(|court| court.partner == mob.id())
                });
            fits.then(|| position(other)).flatten()
        });
        if let Some(Some(other)) = candidate {
            let distance = distance_sqr(at, other);
            if best.is_none_or(|(closest, _)| distance < closest) {
                best = Some((distance, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

fn distance_sqr(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

/// DragonBreedBehaviour.java:352-360: center distance or intersection with
/// the first dragon's box inflated by (2, 0.5, 2).
fn close_enough(distance: f64, limit: f64, body: EntityBody, other: EntityBody) -> bool {
    distance <= limit.min(16.0)
        || [2.0, 0.5, 2.0].into_iter().enumerate().all(|(i, margin)| {
            body.min[i] - margin < other.max[i] && body.max[i] + margin > other.min[i]
        })
}

/// Whether a ready dragon has a mate to court, so it gets up from sitting.
pub fn wants_mate(world: World<'_>, mob: Entity<'_>) -> bool {
    if Breeding::load(mob).love == 0 || !with(|state| state.retry_ready(mob.id(), tick_count())) {
        return false;
    }
    with(|state| state.courting.contains_key(&mob.id()))
        || breeder(mob).is_some_and(|breeder| {
            ready(world, mob, breeder) && find_mate(world, mob, breeder).is_some()
        })
}

fn courtship(mob: Entity<'_>) -> Option<Courtship> {
    with(|state| {
        let court = *state.courting.get(&mob.id())?;
        (state.courting.get(&court.partner)?.partner == mob.id()).then_some(court)
    })
}

/// DragonBreedBehaviour.java:125: Java UUID.compareTo compares signed 64-bit halves.
fn coordinates(first: [u8; 16], second: [u8; 16]) -> bool {
    let key = |uuid: [u8; 16]| {
        (
            i64::from_be_bytes(uuid[..8].try_into().unwrap()),
            i64::from_be_bytes(uuid[8..].try_into().unwrap()),
        )
    };
    key(first) < key(second)
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let now = tick_count();
    let Some(breeder) = breeder(mob) else {
        return false;
    };
    match phase {
        goal_phase::CAN_START => {
            if !ready(world, mob, breeder) || !with(|state| state.retry_ready(mob.id(), now)) {
                return false;
            }
            if courtship(mob).is_some() {
                return true;
            }
            let Some(partner) = find_mate(world, mob, breeder) else {
                return false;
            };
            let ends = now + MAX_ATTEMPT_TICKS;
            let [first, second] = if breeder.breeds_off_ground() {
                // Nulljaw and Volitans count their own active goal ticks. Either parent can finish.
                [CourtshipTimer::ActiveTicks(0); 2]
            } else {
                let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
                    return false;
                };
                let Some(first_uuid) = mobs.uuid(mob) else {
                    return false;
                };
                let Some(Some(second_uuid)) =
                    entities.with_entity(world, partner, |other| mobs.uuid(other))
                else {
                    return false;
                };
                // `start`: the dragon with the lower Java UUID coordinates a ground pair.
                let timer = CourtshipTimer::Coordinated(now + 60 + random(50));
                if coordinates(first_uuid, second_uuid) {
                    [timer, CourtshipTimer::WaitingForPartner]
                } else {
                    [CourtshipTimer::WaitingForPartner, timer]
                }
            };
            with(|state| {
                if state.courting.contains_key(&mob.id()) {
                    return true;
                }
                if state.courting.contains_key(&partner) {
                    return false;
                }
                state.courting.insert(
                    mob.id(),
                    Courtship {
                        partner,
                        timer: first,
                        ends,
                        laying: false,
                    },
                );
                state.courting.insert(
                    partner,
                    Courtship {
                        partner: mob.id(),
                        timer: second,
                        ends,
                        laying: false,
                    },
                );
                true
            })
        }
        goal_phase::CONTINUE => {
            let Some(court) = courtship(mob) else {
                return false;
            };
            now <= court.ends
                && ready(world, mob, breeder)
                && ENTITIES
                    .get()
                    .and_then(|entities| {
                        entities
                            .with_entity(world, court.partner, |other| ready(world, other, breeder))
                    })
                    .unwrap_or(false)
        }
        goal_phase::TICK => {
            tick(world, mob, breeder, now);
            false
        }
        goal_phase::STOP => {
            // DragonBehaviour.java:118-124 sets cooldown when a behavior stops.
            with(|state| state.stop_courtship(mob.id(), now, [retry_delay(), retry_delay()]));
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            // VolitansUnderwaterBreedBehaviour.stop damps residual swim motion.
            if breeder.name == "volitans"
                && mob.water_contact().is_some_and(|(water, _, _)| water)
                && let Some(view) = mob.view()
            {
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: view.motion.map(|v| v * 0.8),
                    ..EntityChange::default()
                });
            }
            false
        }
        _ => false,
    }
}

fn tick(world: World<'_>, mob: Entity<'_>, breeder: &Breeder, now: u64) {
    let (Some(court), Some(entities), Some(ai), Some(at)) =
        (courtship(mob), ENTITIES.get(), MOB_AI.get(), position(mob))
    else {
        return;
    };
    let Some(body) = mob.body() else {
        return;
    };
    let Some(Some((other, other_body))) = entities.with_entity(world, court.partner, |other| {
        Some((position(other)?, other.body()?))
    }) else {
        return;
    };
    let close = close_enough(
        distance_sqr(at, other),
        breeder.distance_sqr,
        body,
        other_body,
    );
    ai.look_at(mob, other);
    if close {
        ai.stop(mob);
        if matches!(breeder.name, "volitans" | "nulljaw") {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..EntityChange::default()
            });
        }
    } else if matches!(breeder.name, "volitans" | "nulljaw") {
        // shortcut: direct collision-checked motion until the shared dragon waypoint planner is ported.
        let speed = if breeder.name == "nulljaw" {
            0.22
        } else {
            1.42 * 0.20
        };
        // Nulljaw courts toward the middle of its partner's body, not its feet.
        let destination = if breeder.name == "nulljaw" {
            [
                other[0],
                other[1] + (other_body.max[1] - other_body.min[1]) * 0.5,
                other[2],
            ]
        } else {
            other
        };
        let delta = crate::flight::offset(destination, at);
        let motion =
            delta.map(|v| v * speed / crate::flight::length_squared(delta).sqrt().max(speed));
        if mob
            .body()
            .is_some_and(|body| crate::flight::clear_body(world, body, motion))
        {
            mob.reset_fall_distance();
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..EntityChange::default()
            });
        }
    } else if (now + mob.id() as u64).is_multiple_of(10) {
        ai.walk_to(mob, other, ground_courtship_speed(1.0));
    }
    let ready_to_lay = with(|state| {
        state
            .courting
            .get_mut(&mob.id())
            .is_some_and(|court| court.timer.tick(now))
    });
    if close && ready_to_lay {
        entities.with_entity(world, court.partner, |partner| {
            // DragonBreedBehaviour.java:216-224 rejects aerial egg laying;
            // the underwater/live-birth behaviours override that requirement.
            if (breeder.breeds_off_ground() || (!aerial(mob) && !aerial(partner)))
                && with(|state| state.claim_laying(mob.id(), partner.id()))
                && !lay(world, mob, partner, breeder)
            {
                // No spawn or egg was placed. Either parent may retry next tick.
                with(|state| {
                    if let Some(court) = state.courting.get_mut(&mob.id())
                        && court.partner == partner.id()
                    {
                        court.laying = false;
                    }
                });
            }
        });
    }
}

fn block(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}

// DragonBreedBehaviour.java:409-415 uses the female and the stored partner,
// which are the same dragon when the male coordinates the courtship.
fn ground_egg_center(female: [f64; 3], partner: [f64; 3]) -> [f64; 3] {
    [
        (female[0] + partner[0]) * 0.5,
        female[1].min(partner[1]),
        (female[2] + partner[2]) * 0.5,
    ]
}

/// `breed`: find a laying spot, falling back to the mother.
fn lay(world: World<'_>, mob: Entity<'_>, partner: Entity<'_>, breeder: &Breeder) -> bool {
    let (Some(at), Some(other)) = (position(mob), position(partner)) else {
        return false;
    };
    let mother = if Appearance::is_female(mob) {
        mob
    } else {
        partner
    };
    let Some(mother_at) = position(mother) else {
        return false;
    };
    let midpoint = if breeder.name == "nulljaw" {
        std::array::from_fn(|i| (at[i] + other[i]) * 0.5)
    } else if breeder.name == "volitans" {
        // Like ground breeding, the release searches from the female and
        // the coordinating dragon's stored partner, even if both are her.
        std::array::from_fn(|i| (mother_at[i] + other[i]) * 0.5)
    } else {
        ground_egg_center(mother_at, other)
    };
    let child = if breeder.name == "nulljaw" {
        let Some(child) = crate::eggs::birth_nulljaw(
            world,
            midpoint,
            taming::owner(mob).or_else(|| taming::owner(partner)),
            MOBS.get().and_then(|mobs| mobs.uuid(mother)),
        ) else {
            return false;
        };
        Some(child)
    } else {
        if !crate::eggs::lay(
            world,
            [block(midpoint), block(mother_at)],
            breeder.name,
            taming::owner(mother),
        ) {
            return false;
        }
        None
    };
    taming::feed_particles(world, mother, true);
    if let Some(mobs) = MOBS.get() {
        if mobs.boolean_gamerule(world, "minecraft:mob_drops") == Some(true) {
            let at = if breeder.name == "nulljaw" {
                midpoint
            } else {
                mother_at
            };
            let _ = mobs.award_experience(world, at, (1 + random(7)) as u32);
        }
        let causes = [mob, partner].map(|dragon| Breeding::load(dragon).cause());
        if let Some(entities) = ENTITIES.get() {
            for uuid in causes.into_iter().flatten() {
                if let Some(id) = mobs.by_uuid(world, &uuid)
                    && entities.with_entity(world, id, |player| {
                        let awarded = mobs.award_stat(
                            player,
                            "minecraft:custom",
                            "minecraft:animals_bred",
                            1,
                        );
                        if let Some(content) = crate::CONTENT.get() {
                            if let Some(child) = child {
                                entities.with_entity(world, child, |child| {
                                    content.trigger_bred_entities(
                                        player,
                                        mob,
                                        partner,
                                        Some(child),
                                    );
                                });
                            } else {
                                content.trigger_bred_entities(player, mob, partner, None);
                            }
                        }
                        awarded
                    }) == Some(Some(true))
                {
                    break;
                }
            }
        }
    }
    for dragon in [mob, partner] {
        Breeding {
            cooldown: COOLDOWN_TICKS as i32,
            ..Breeding::default()
        }
        .save(dragon);
        with(|state| release(state, dragon.id()));
    }
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
        ai.stop(partner);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breeding_rejects_spectators_before_checking_the_config() {
        assert_eq!(breeding_access(Some(3), false), Err(UseResult::Pass));
        assert_eq!(breeding_access(Some(3), true), Err(UseResult::Pass));
        assert_eq!(breeding_access(Some(0), false), Err(UseResult::Consume));
        assert_eq!(breeding_access(Some(0), true), Ok(()));
    }

    #[test]
    fn ground_egg_search_uses_female_and_coordinators_partner() {
        let female = [10.0, 4.0, 20.0];
        let male = [14.0, 2.0, 24.0];
        for (actual, expected) in [
            (ground_egg_center(female, male), [12.0, 2.0, 22.0]),
            (ground_egg_center(female, female), female),
        ] {
            for (a, b) in actual.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn coordinator_uses_java_signed_uuid_order() {
        // DragonBreedBehaviour.java:125, including UUID.compareTo's signed halves.
        let zero = [0; 16];
        let mut negative_high = zero;
        negative_high[0] = 0x80;
        let mut negative_low = zero;
        negative_low[8] = 0x80;
        assert!(coordinates(negative_high, negative_low));
        assert!(coordinates(negative_low, zero));
        assert!(!coordinates(zero, negative_low));
        assert!(!coordinates(zero, zero));
    }

    #[test]
    fn ground_courtship_caps_the_species_speed_without_speeding_up_slower_dragons() {
        // DragonBreedBehaviour.java:33, 152-163.
        assert_eq!(ground_courtship_speed(1.0), 0.55);
        assert_eq!(ground_courtship_speed(0.4), 0.4);
    }

    #[test]
    fn contact_uses_inflated_boxes_not_radial_or_fixed_height_distance() {
        // DragonBreedBehaviour.java:352-360.
        let body = EntityBody {
            min: [-1.0, 0.0, -1.0],
            max: [1.0, 5.0, 1.0],
            ..Default::default()
        };
        let diagonal = EntityBody {
            min: [2.9, 4.0, 2.9],
            max: [4.9, 6.0, 4.9],
            ..Default::default()
        };
        assert!(close_enough(50.0, 16.0, body, diagonal));
        let touching = EntityBody {
            min: [3.0, 4.0, 2.9],
            ..diagonal
        };
        assert!(!close_enough(50.0, 16.0, body, touching));
        assert!(close_enough(16.0, 2500.0, body, touching));
        assert!(!close_enough(16.1, 2500.0, body, touching));
    }

    #[test]
    fn breeding_medium_and_locks_match_the_actual_brain_predicates() {
        // DragonBreedBehaviour.java:205-214, VolitansUnderwaterBreedBehaviour.java:65-75,
        // NulljawBreedBehaviour.java:28-34. Species canBreed() is not called here.
        for name in [
            "raevyx",
            "stegonaut",
            "ignivorus",
            "varasuchus",
            "cindervane",
            "atroxiia",
        ] {
            assert!(breeding_medium(name, false, false, false, false));
            assert!(!breeding_medium(name, true, false, false, false));
        }
        assert!(breeding_medium("nulljaw", true, false, false, false));
        assert!(breeding_medium("nulljaw", false, false, false, false));
        assert!(breeding_medium("volitans", true, false, false, false));
        assert!(!breeding_medium("volitans", false, false, false, false));
        assert!(!breeding_medium("volitans", true, true, false, false));
        assert!(!breeding_medium("volitans", true, false, true, false));
        assert!(!breeding_medium("volitans", true, false, false, true));
    }

    #[test]
    fn breeding_countdowns_and_cause_survive_nbt_roundtrip() {
        let mut state = Breeding {
            love: 2,
            cooldown: 4,
            cause: Some([-1; 4]),
        };
        state.advance();
        let bytes = fastnbt::to_bytes(&state).unwrap();
        let mut restored: Breeding = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            (restored.love, restored.cooldown, restored.cause()),
            (1, 3, Some([255; 16]))
        );
        restored.advance();
        assert_eq!(
            (restored.love, restored.cooldown, restored.cause()),
            (0, 2, None)
        );
        let restored: Breeding =
            fastnbt::from_bytes(&fastnbt::to_bytes(&restored).unwrap()).unwrap();
        assert_eq!((restored.cooldown, restored.cause()), (2, None));
    }

    #[test]
    fn breakup_releases_both_dragons() {
        let mut state = State::default();
        let court = |partner| Courtship {
            partner,
            timer: CourtshipTimer::Coordinated(0),
            ends: 0,
            laying: false,
        };
        state.courting.insert(1, court(2));
        state.courting.insert(2, court(1));
        state.courting.insert(3, court(2));
        assert!(state.claim_laying(1, 2));
        assert!(!state.claim_laying(2, 1));
        assert!(!state.claim_laying(3, 2));
        release(&mut state, 1);
        assert!(!state.courting.contains_key(&2));
        // A one-sided claim stays until its own dragon lets go.
        assert!(state.courting.contains_key(&3));
        assert!(breeds("raevyx") && breeds("volitans") && breeds("nulljaw"));
    }

    #[test]
    fn interrupted_pair_cannot_restart_during_retry_cooldown() {
        // DragonBreedBehaviour.java:39-40, 199-203; DragonBehaviour.java:118-124.
        let mut state = State::default();
        let court = |partner| Courtship {
            partner,
            timer: CourtshipTimer::Coordinated(160),
            ends: 400,
            laying: false,
        };
        state.courting.insert(1, court(2));
        state.courting.insert(2, court(1));
        state.stop_courtship(1, 100, [MIN_RETRY_TICKS, MAX_RETRY_TICKS]);
        assert!(state.courting.is_empty());
        // The other goal's delayed STOP must not extend its existing cooldown.
        state.stop_courtship(2, 101, [MAX_RETRY_TICKS, MAX_RETRY_TICKS]);
        assert!(!state.retry_ready(1, 139));
        assert!(state.retry_ready(1, 140));
        assert!(!state.retry_ready(2, 179));
        assert!(state.retry_ready(2, 180));
        assert!(state.retry_ready(3, 100));
        assert!(state.retry_until.is_empty());
    }

    #[test]
    fn aquatic_and_live_birth_courtship_use_fixed_released_timings() {
        assert_eq!(
            BREEDERS
                .iter()
                .find(|b| b.name == "atroxiia")
                .unwrap()
                .feed_ticks(),
            40
        );
        for (name, range, distance, feed) in
            [("volitans", 20.0, 16.0, 61), ("nulljaw", 24.0, 9.0, 24)]
        {
            let b = BREEDERS.iter().find(|b| b.name == name).unwrap();
            assert_eq!(
                (
                    b.range,
                    b.distance_sqr,
                    b.feed_ticks(),
                    b.breeds_off_ground()
                ),
                (range, distance, feed, true)
            );
        }
        let mut laid = CourtshipTimer::ActiveTicks(0);
        let mut idle_partner = laid;
        for world_tick in 900..959 {
            assert!(!laid.tick(world_tick));
        }
        assert!(laid.tick(974));
        assert!(!idle_partner.tick(975));
    }
}
