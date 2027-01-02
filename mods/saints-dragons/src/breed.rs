//! Crouch-feeding an eligible tame adult its food puts it in love, and two tame adults of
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
// DragonBreedBehaviour.java:33, 152-163. Ground profiles use BREED_SPEED = 1.0.
const GROUND_COURTSHIP_SPEED: f64 = 0.55;

/// A species' `BREED_PARTNER_RANGE` and `BREED_DISTANCE_SQR`.
struct Breeder {
    name: &'static str,
    range: f64,
    distance_sqr: f64,
}

const BREEDERS: [Breeder; 10] = [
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
        name: "hakuguma",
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
        name: "sylvestria",
        range: 20.0,
        distance_sqr: 16.0,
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
            "hakuguma" => crate::baby::HAKUGUMA_EAT_TICKS,
            "stegonaut" => 0,
            // Sylvestria.playEatingFeedback sets eatingUntil even though the
            // breeding helper receives zero extra feeding cooldown ticks.
            "sylvestria" => taming::sylvestria::ADULT_EAT_TICKS,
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

    fn mate_available(&mut self, id: i32, requester: i32, now: u64) -> bool {
        self.retry_ready(id, now)
            && self
                .courting
                .get(&id)
                .is_none_or(|court| court.partner == requester)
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
        if state.love > 0
            && breeder(mob).is_some_and(|entry| entry.name == "ignivorus")
            && !Appearance::can_breed(mob, "ignivorus")
        {
            state.love = 0;
        }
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

/// Atroxiia and Hakuguma check both parents and each proposed egg site.
pub(crate) fn allows_site(species: &str, cold: impl FnOnce() -> Option<bool>) -> bool {
    !matches!(species, "atroxiia" | "hakuguma") || cold() == Some(true)
}

fn current_site(world: World<'_>, mob: Entity<'_>, breeder: &Breeder) -> bool {
    allows_site(breeder.name, || {
        crate::eggs::cold_overworld(world, block(position(mob)?))
    })
}

/// `DragonBreedingInteractionHelper.handleBreeding`, for a crouching player with the species'
/// food. None leaves the click to the other handlers.
pub fn feed(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let (player, mob) = (click.player?, click.mob?);
    let breeder = breeder(mob)?;
    let foods = format!("saintsdragons:foods/{}", breeder.name);
    let crouching = if matches!(breeder.name, "nulljaw" | "sylvestria") {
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
    if !Appearance::can_breed(mob, breeder.name) {
        message(
            player,
            "%s cannot breed",
            crate::roster::display(breeder.name),
        );
        return Some(UseResult::Success);
    }
    let name = crate::roster::display(breeder.name);
    let now = tick_count();
    let id = mob.id();
    let busy = with(|state| {
        state.fed.retain(|_, until| *until > now);
        state.fed.contains_key(&id)
    });
    if (breeder.name != "volitans" && busy) || !crate::baby::start_eating(mob, 0) {
        message(player, "%s is still eating...", name);
        return Some(UseResult::Consume);
    }
    if crate::eggs::is_juvenile(mob) {
        message(player, "%s is too young to breed", name);
        return Some(UseResult::Success);
    }
    if !current_site(click.world, mob, breeder) {
        message(player, "%s can only breed in a cold Overworld biome.", name);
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
    if !crate::baby::start_eating(mob, breeder.feed_ticks()) {
        message(player, "%s is still eating...", name);
        return Some(UseResult::Consume);
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if breeder.name == "sylvestria" {
        taming::sylvestria::play_eating_feedback(click.world, mob);
    } else {
        crate::audio::eat(click.world, mob, item);
    }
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
            state.love > 0 && state.cooldown == 0 && Appearance::can_breed(mob, breeder.name)
        }
        && current_site(world, mob, breeder)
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
    select_mate(
        at,
        (body.min, body.max),
        breeder.range,
        mob.id(),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
        |id| {
            entities
                .with_entity(world, id, |other| {
                    let fits = mobs.kind(other) == Some(kind)
                        && Appearance::is_female(other) != female
                        && ready(world, other, breeder)
                        && with(|state| state.mate_available(id, mob.id(), now));
                    fits.then(|| position(other)).flatten()
                })
                .flatten()
        },
    )
}

/// Search every living nonplayer in the existing inflated body box. A fixed
/// raw-match cap could hide a ready mate or the nearest ready candidate.
fn select_mate(
    at: [f64; 3],
    (min, max): ([f64; 3], [f64; 3]),
    range: f64,
    requester: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
    mut sample: impl FnMut(i32) -> Option<[f64; 3]>,
) -> Option<i32> {
    let mut best: Option<(f64, i32)> = None;
    // DragonBreedBehaviour.java:227-232 inflates the entire body on all axes.
    for id in query(
        min.map(|c| c - range),
        max.map(|c| c + range),
        requester,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        if id == requester {
            continue;
        }
        if let Some(other) = sample(id) {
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
            stop_route(mob, breeder);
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

fn stop_route(mob: Entity<'_>, breeder: &Breeder) {
    match breeder.name {
        "nulljaw" => crate::flight_route::forget(mob.id()),
        "volitans" => crate::swim_route::forget(mob.id()),
        _ => {}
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
        if breeder.breeds_off_ground() {
            stop_route(mob, breeder);
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..EntityChange::default()
            });
        }
    } else if breeder.breeds_off_ground() {
        let height = other_body.max[1] - other_body.min[1];
        if breeder.name == "nulljaw" {
            // NulljawBreedBehaviour.tick requests strict air at mid-body.
            let target = crate::flight::add(other, [0.0, height * 0.5, 0.0]);
            crate::combat_nulljaw::courtship(world, mob, at, target);
        } else {
            // DragonAIMovementController.resolveTargetPosition in water.
            let target = crate::flight::add(other, [0.0, height * 0.35, 0.0]);
            crate::swim_route::volitans_courtship(world, mob, target);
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
                && Appearance::can_breed(mob, breeder.name)
                && Appearance::can_breed(partner, breeder.name)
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
    if !current_site(world, mob, breeder) || !current_site(world, partner, breeder) {
        return false;
    }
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
            mother,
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
    fn breeding_site_is_checked_each_time_for_both_cold_species() {
        for breeder in &BREEDERS {
            if !matches!(breeder.name, "atroxiia" | "hakuguma") {
                assert!(allows_site(breeder.name, || unreachable!()));
            }
        }
        for name in ["atroxiia", "hakuguma"] {
            assert!(breeds(name));
            for cold in [Some(true), Some(false), None, Some(true)] {
                assert_eq!(allows_site(name, || cold), cold == Some(true));
            }
        }
    }

    #[test]
    fn sylvestria_courts_on_land_and_uses_the_adult_eating_window() {
        let syl = BREEDERS.iter().find(|b| b.name == "sylvestria").unwrap();
        assert_eq!((syl.range, syl.distance_sqr), (20.0, 16.0));
        assert_eq!(syl.feed_ticks(), 28);
        assert!(!syl.breeds_off_ground());
        assert!(!breeding_medium(syl.name, true, false, false, false));
        assert!(breeding_medium(syl.name, false, false, false, false));
    }

    #[test]
    fn hakuguma_courts_on_land_with_the_release_profile() {
        let bear = BREEDERS.iter().find(|b| b.name == "hakuguma").unwrap();
        assert_eq!((bear.range, bear.distance_sqr), (20.0, 2500.0));
        assert_eq!(bear.feed_ticks(), 33);
        assert!(!bear.breeds_off_ground());
        assert!(!breeding_medium(bear.name, true, false, false, false));
        assert!(breeding_medium(bear.name, false, false, false, false));
    }

    #[test]
    fn mate_search_uses_complete_body_query_and_nearest_eligible_candidate() {
        let select = |ids: Vec<i32>| {
            select_mate(
                [0.0; 3],
                ([-1.0, 0.0, -2.0], [1.0, 3.0, 2.0]),
                BREEDERS
                    .iter()
                    .find(|b| b.name == "varasuchus")
                    .unwrap()
                    .range,
                1,
                |min, max, except, exclude| {
                    assert_eq!(min, [-31.0, -30.0, -32.0]);
                    assert_eq!(max, [31.0, 33.0, 32.0]);
                    assert_eq!(except, 1);
                    assert_eq!(
                        exclude,
                        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                    );
                    ids
                },
                |id| match id {
                    1 => panic!("the requester must never be sampled"),
                    2 => Some([18.0, 0.0, 0.0]),
                    601 => Some([7.0, 0.0, 0.0]),
                    _ => None,
                },
            )
        };
        assert_eq!(select((1..=601).collect()), Some(601));
        assert_eq!(select((1..=601).rev().collect()), Some(601));
        assert_eq!(select((1..=256).collect()), Some(2));
    }

    #[test]
    fn mate_search_retains_first_exact_tie_and_no_candidate() {
        let select = |ids| {
            select_mate(
                [0.0; 3],
                ([-1.0; 3], [1.0; 3]),
                20.0,
                1,
                |_, _, _, _| ids,
                |id| match id {
                    2 => Some([8.0, 0.0, 0.0]),
                    3 => Some([-8.0, 0.0, 0.0]),
                    _ => None,
                },
            )
        };
        assert_eq!(select(vec![2, 3]), Some(2));
        assert_eq!(select(vec![3, 2]), Some(3));
        assert_eq!(select(vec![1, 4, 5]), None);
    }

    #[test]
    fn mate_availability_retains_retry_clock_and_existing_partner_rule() {
        let mut state = State::default();
        state.retry_until.insert(2, 40);
        assert!(!state.mate_available(2, 1, 39));
        assert_eq!(state.retry_until.get(&2), Some(&40));
        assert!(state.mate_available(2, 1, 40));
        assert!(!state.retry_until.contains_key(&2));

        state.courting.insert(
            2,
            Courtship {
                partner: 3,
                timer: CourtshipTimer::WaitingForPartner,
                ends: 300,
                laying: false,
            },
        );
        assert!(!state.mate_available(2, 1, 40));
        assert!(state.mate_available(2, 3, 40));
        assert_eq!(state.courting.get(&2).unwrap().partner, 3);

        state.retry_until.insert(2, 80);
        assert!(!state.mate_available(2, 3, 79));
        assert!(state.mate_available(2, 3, 80));
    }
}
