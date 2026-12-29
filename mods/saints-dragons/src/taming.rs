//! Dragon taming, mounting, following, and rider movement.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    effects::{SOUND_NEUTRAL, SOUND_PLAYERS},
    entities::{Entity, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    interaction::{UseMob, UseResult},
    mob_ai::goal_phase,
    mobs::{PLAYER_INPUT_JUMP, PLAYER_INPUT_SPRINT},
    tick_count,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, STACKS, TAGS, ai::random, appearance};

pub(crate) mod air_follow;
pub(crate) mod cargo;
pub(crate) mod grooming;
mod ground_follow;
pub(crate) mod release_equipment;
pub(crate) mod sylvestria;

pub const RIDE_OR_SIT: u64 = 5;
pub const FOLLOW: u64 = 6;
const FOOD_TAG: &str = "saintsdragons:foods/cindervane";
pub const HEARTY_MEAL: &str = "saintsdragons:hearty_dragon_meal";
pub const CREATIVE_MEAL: &str = "saintsdragons:creative_dragon_tame_meal";
pub const PLUCKER: &str = "saintsdragons:scale_plucker";
pub const BRUSH: &str = "saintsdragons:dragon_brush";
pub const GOLDEN_BRUSH: &str = "saintsdragons:golden_dragon_brush";
const REGROWTH_TICKS: u16 = 6000;
const BRUSH_COOLDOWN: u64 = 10;
const SADDLE: &str = "minecraft:saddle";
const CHEST: &str = "minecraft:chest";
pub(crate) const CINDERVANE_FEED_COOLDOWN: u64 = 44;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MountProfile {
    saddle: bool,
    seats: usize,
    flying: bool,
}

/// The released DragonSaddleCarrier implementations and player passenger limits.
fn mount_profile(kind: &str) -> Option<MountProfile> {
    let (saddle, seats, flying) = match kind {
        "saintsdragons:sylvestria" => (true, 1, true),
        "saintsdragons:cindervane" => (true, 2, true),
        "saintsdragons:atroxiia" | "saintsdragons:stegonaut" => (true, 1, false),
        "saintsdragons:varasuchus" => (false, 1, false),
        "saintsdragons:ignivorus"
        | "saintsdragons:raevyx"
        | "saintsdragons:volitans"
        | "saintsdragons:nulljaw" => (false, 1, true),
        _ => return None,
    };
    Some(MountProfile {
        saddle: saddle
            || release_equipment::armor_for(kind).is_some()
            || kind == "saintsdragons:sylvestria",
        seats,
        flying,
    })
}

impl MountProfile {
    fn owner_can_mount(self, state: Tamed, juvenile: bool) -> bool {
        !juvenile && (!self.saddle || state.saddle) && state.happiness > 30
    }

    fn guest_seat(self, passengers: usize, owner_in_first_seat: bool) -> Result<(), &'static str> {
        if passengers >= self.seats {
            return Err("Sorry, but the seats are full.");
        }
        if self.seats == 1 || !owner_in_first_seat {
            return Err("The owner needs to mount it first before you can do it.");
        }
        Ok(())
    }
}

#[derive(Default)]
struct InteractionTimers {
    brush: HashMap<i32, u64>,
    brushing: HashSet<i32>,
}

impl InteractionTimers {
    fn begin_brush(&mut self, id: i32, now: u64) -> bool {
        self.brush.retain(|_, until| *until > now);
        !self.brush.contains_key(&id) && self.brushing.insert(id)
    }
}

// Serializes state writes and keeps the short interaction cooldowns off disk.
// Never hold this mutex across the new loot/spawn/retirement callbacks.
static TIMERS: Mutex<Option<InteractionTimers>> = Mutex::new(None);

struct BrushReservation(i32);

impl BrushReservation {
    fn claim(id: i32, now: u64) -> Option<Self> {
        let admitted = TIMERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .begin_brush(id, now);
        if admitted { Some(Self(id)) } else { None }
    }

    fn completed(&self, now: u64) {
        TIMERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .brush
            .insert(self.0, now.saturating_add(BRUSH_COOLDOWN));
    }
}

impl Drop for BrushReservation {
    fn drop(&mut self) {
        if let Some(timers) = TIMERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            timers.brushing.remove(&self.0);
        }
    }
}

#[cfg(test)]
#[test]
fn brush_claim_blocks_same_actor_without_holding_up_another() {
    let mut timers = InteractionTimers::default();
    assert!(timers.begin_brush(1, 10));
    assert!(!timers.begin_brush(1, 30));
    assert!(timers.begin_brush(2, 30));
    timers.brushing.remove(&1);
    assert!(timers.begin_brush(1, 30));
    timers.brush.insert(1, 40);
    timers.brushing.remove(&1);
    assert!(!timers.begin_brush(1, 39));
    assert!(timers.begin_brush(1, 40));
}

pub(crate) fn with_attachment_lock<T>(f: impl FnOnce() -> T) -> T {
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    f()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Follow,
    Sit,
    Wander,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tamed {
    owner: [u8; 16],
    order: Order,
    saddle: bool,
    chest: bool,
    regrowth: u16,
    happiness: u8,
    plucked: bool,
}

impl Tamed {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let (bytes, chest) = match bytes {
            [base @ .., chest @ (0 | 1)] if base.len() == 23 => (base, *chest == 1),
            _ => (bytes, false),
        };
        let [1, order, saddle @ (0 | 1), owner @ ..] = bytes else {
            return None;
        };
        let order = match order {
            0 => Order::Follow,
            1 => Order::Sit,
            2 => Order::Wander,
            _ => return None,
        };
        let (owner, regrowth, happiness, plucked) = match owner {
            [owner @ .., low, high, happiness, plucked @ (0 | 1)] if owner.len() == 16 => (
                owner,
                u16::from_le_bytes([*low, *high]),
                (*happiness).min(100),
                *plucked == 1,
            ),
            [owner @ .., low, high] if owner.len() == 16 => {
                (owner, u16::from_le_bytes([*low, *high]), 100, false)
            }
            owner => (owner, 0, 100, false),
        };
        Some(Self {
            owner: owner.try_into().ok()?,
            regrowth,
            happiness,
            plucked,
            order,
            saddle: *saddle == 1 || chest,
            chest,
        })
    }

    fn encode(self) -> [u8; 24] {
        let mut data = [0; 24];
        data[0] = 1;
        data[1] = match self.order {
            Order::Follow => 0,
            Order::Sit => 1,
            Order::Wander => 2,
        };
        data[2] = u8::from(self.saddle);
        data[3..19].copy_from_slice(&self.owner);
        data[19..21].copy_from_slice(&self.regrowth.to_le_bytes());
        data[21] = self.happiness;
        data[22] = u8::from(self.plucked);
        data[23] = u8::from(self.chest);
        data
    }

    // DragonGroomingComponent.tick counts only ticks while the dragon is loaded.
    fn tick_regrowth(&mut self) -> bool {
        if self.regrowth == 0 {
            return false;
        }
        self.regrowth -= 1;
        if self.regrowth == 0 {
            self.plucked = false;
        }
        true
    }
}

fn tamed(mob: Entity<'_>) -> Option<Tamed> {
    Tamed::decode(&MOBS.get()?.state(mob)?)
}

pub(crate) fn visual_equipment(mob: Entity<'_>) -> u8 {
    tamed(mob).map_or(0, |state| {
        u8::from(state.saddle) | (u8::from(state.chest) << 1)
    })
}

pub fn rescue_eligible(mob: Entity<'_>) -> bool {
    let Some(state) = tamed(mob) else {
        return false;
    };
    let Some(kind) = MOBS.get().and_then(|m| m.kind(mob)) else {
        return false;
    };
    state.order == Order::Wander && (kind != "saintsdragons:cindervane" || state.saddle)
}

pub fn codex_stats(mob: Entity<'_>) -> Option<([u8; 16], u8)> {
    if MOBS.get()?.kind(mob) == Some(crate::ivy::KIND) {
        return None;
    }
    tamed(mob).map(|state| (state.owner, state.happiness))
}

pub fn happiness(mob: Entity<'_>) -> Option<u8> {
    tamed(mob).map(|state| state.happiness)
}

/// DragonGroomingComponent.getBrushingProgressPercent.
pub fn brushing_progress(mob: Entity<'_>) -> Option<u16> {
    if MOBS.get()?.kind(mob) == Some("saintsdragons:nulljaw") {
        return None;
    }
    let remaining = u32::from(tamed(mob)?.regrowth);
    let total = u32::from(REGROWTH_TICKS);
    Some((total.saturating_sub(remaining) * 100 / total) as u16)
}

/// Change a tamed dragon's happiness within 0..=100 and return the new value.
pub fn add_happiness(mob: Entity<'_>, delta: i32) -> Option<u8> {
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut state = tamed(mob)?;
    if !crate::config::gameplay("happinessDecayEnabled") {
        return Some(state.happiness);
    }
    let next = (i32::from(state.happiness) + delta).clamp(0, 100) as u8;
    if next != state.happiness {
        state.happiness = next;
        MOBS.get()?.set_state(mob, &state.encode());
    }
    Some(next)
}

pub fn order_name(mob: Entity<'_>) -> &'static str {
    match tamed(mob).map(|state| state.order) {
        Some(Order::Follow) => "follow",
        Some(Order::Sit) => "stay",
        _ => "wander",
    }
}

pub(crate) fn clear_cindervane_sit_order(mob: Entity<'_>) {
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    if let (Some(mut state), Some(mobs)) = (tamed(mob), MOBS.get())
        && state.order == Order::Sit
    {
        state.order = Order::Follow;
        mobs.set_state(mob, &state.encode());
    }
}

/// Save the command before the sleep component temporarily orders a tamed dragon to sit.
pub(crate) fn sleep_lock_command(mob: Entity<'_>, name: &str) -> Option<i32> {
    let mut state = tamed(mob)?;
    let snapshot = match state.order {
        Order::Follow => 0,
        Order::Sit => 1,
        Order::Wander => 2,
    };
    if !matches!(name, "ignivorus" | "stegonaut") && state.order != Order::Sit {
        state.order = Order::Sit;
        MOBS.get()?.set_state(mob, &state.encode());
    }
    Some(snapshot)
}

pub(crate) fn sleep_unlock_command(mob: Entity<'_>, name: &str, snapshot: i32) {
    if matches!(name, "ignivorus" | "stegonaut") {
        return;
    }
    let (Some(mut state), Some(mobs)) = (tamed(mob), MOBS.get()) else {
        return;
    };
    state.order = match snapshot {
        0 => Order::Follow,
        1 => Order::Sit,
        2 => Order::Wander,
        _ => return,
    };
    mobs.set_state(mob, &state.encode());
}

pub fn cycle_ivy_order(ivy: Entity<'_>, viewer: Entity<'_>) {
    let (Some(mut state), Some(mobs)) = (tamed(ivy), MOBS.get()) else {
        return;
    };
    state.order = match state.order {
        Order::Follow => Order::Sit,
        Order::Sit => Order::Wander,
        Order::Wander => Order::Follow,
    };
    if mobs.set_state(ivy, &state.encode()) {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(ivy);
        }
        mobs.message(viewer, &format!("Ivy: {}", order_name(ivy)), true);
    }
}

pub fn inherit_owner(mob: Entity<'_>, owner: [u8; 16]) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_state(
            mob,
            &Tamed {
                owner,
                order: Order::Follow,
                saddle: false,
                chest: false,
                regrowth: 0,
                happiness: 100,
                plucked: false,
            }
            .encode(),
        );
        mobs.make_persistent(mob);
    }
}

pub fn set_follow(mob: Entity<'_>) {
    if let (Some(mobs), Some(mut state)) = (MOBS.get(), tamed(mob)) {
        state.order = Order::Follow;
        mobs.set_state(mob, &state.encode());
    }
}

/// Check the owner in a saved dragon without consulting the live host.
pub(crate) fn saved_owner(bytes: &[i8]) -> Option<[u8; 16]> {
    let bytes: Vec<_> = bytes.iter().copied().map(i8::cast_unsigned).collect();
    Tamed::decode(&bytes).map(|state| state.owner)
}

pub fn owner(mob: Entity<'_>) -> Option<[u8; 16]> {
    tamed(mob).map(|state| state.owner)
}

/// Owner of a mod companion or a native tameable.
pub fn companion_owner(entity: Entity<'_>) -> Option<[u8; 16]> {
    owner(entity).or_else(|| MOBS.get()?.pet_owner(entity))
}

/// Shared owner and native alliance checks for dragon combat.
pub fn companion_ally(mob: Entity<'_>, other: Entity<'_>) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    mobs.allied(mob, other)
        || owner(mob)
            .is_some_and(|id| mobs.uuid(other) == Some(id) || companion_owner(other) == Some(id))
}

/// Neutral server anchors from DragonRiderSeatOffsets and Nulljaw.positionRider.
/// Ordinary Java seats use animated GeckoLib locators only on the client.
/// The companion samples them from the associated display rig; the server
/// deliberately retains the released neutral coordinates.
fn sylvestria_seat(female: bool) -> [f64; 3] {
    // DragonSeatDefinition.scaledOffset keeps the -0.6 adjustment unscaled.
    let model = if female { 1.0 } else { 0.78 };
    [0.0, 55.0 / 16.0 * model - 0.6, 27.0 / 16.0 * model]
}

pub fn configure_seats(mob: Entity<'_>, kind: &str, grabbed: bool) {
    let Some(mobs) = MOBS.get() else { return };
    let seat = match kind {
        "saintsdragons:cindervane" if grabbed => [
            0.95,
            mob.body().map_or(0.0, |b| (b.max[1] - b.min[1]) * 0.05),
            -0.15,
        ],
        "saintsdragons:cindervane" => [0.0, 2.0, 1.0],
        "saintsdragons:raevyx" => [0.0, 3.53, 2.5],
        "saintsdragons:ignivorus" => [0.0, 5.20, 12.5],
        "saintsdragons:stegonaut" => [0.0, 1.55, 1.75],
        "saintsdragons:volitans" => [0.0, 2.40, 2.15],
        "saintsdragons:varasuchus" => [0.0, 2.78, 3.25],
        "saintsdragons:sylvestria" => sylvestria_seat(appearance::Appearance::is_female(mob)),
        "saintsdragons:atroxiia" => [0.0, 3.80, 0.55],
        // Keep the 1.20.1 player offset (-0.35) when Pumpkin subtracts the 26.3 attachment (0.6).
        "saintsdragons:nulljaw" => [0.0, -1.65 - 0.35 + 0.6, 0.0],
        _ => return,
    };
    mobs.set_seat_offset(mob, 0, seat);
    if kind == "saintsdragons:cindervane" {
        mobs.set_seat_offset(mob, 1, [0.0, 2.0, -0.25]);
    }
    if !grabbed
        && matches!(
            kind,
            crate::wild::VARASUCHUS | "saintsdragons:stegonaut" | "saintsdragons:atroxiia"
        )
    {
        // GroundDragonRiderControllerHelper uses the horse-style side search.
        // Live widths, the rider's main hand, and the permitted poses come from the host.
        mobs.set_ground_side_dismount(mob);
        return;
    }
    let mut candidates = Vec::new();
    if grabbed {
        candidates.push([1.8, seat[1] + 0.2, 0.1]);
    } else if kind == "saintsdragons:ignivorus" {
        candidates.push([0.0, 0.0, 2.0]);
    } else {
        let nulljaw = kind == "saintsdragons:nulljaw";
        let angles: &[i32] = if nulljaw {
            &[0, 30, -30, 60, -60, 90, -90, 180]
        } else {
            &[0, 30, -30, 60, -60, 90, -90, 150, -150, 180]
        };
        for radius in [2.5, 3.5, if nulljaw { 1.75 } else { 1.8 }] {
            for &angle in angles {
                let (sin, cos) = f64::from(angle).to_radians().sin_cos();
                for y in (-5..=1).rev() {
                    candidates.push([radius * cos, f64::from(y), radius * sin]);
                }
            }
        }
        candidates.push([0.0, 0.0, 2.0]);
    }
    mobs.set_dismount_offsets(mob, &candidates);
}

pub fn is_tamed(mob: Entity<'_>) -> bool {
    tamed(mob).is_some()
}

pub fn is_kin(mob: Entity<'_>, other: Entity<'_>) -> bool {
    other.type_id() == crate::CINDERVANE_CARRIER.trim_start_matches("minecraft:")
        && MOBS
            .get()
            .is_some_and(|mobs| mobs.kind(other) == Some(crate::CINDERVANE))
        && tamed(mob).map(|state| state.owner) == tamed(other).map(|state| state.owner)
}

pub fn describe(bytes: &[u8]) -> &'static str {
    match Tamed::decode(bytes) {
        Some(state) if state.saddle => "tamed+saddled",
        Some(_) => "tamed",
        None => "wild",
    }
}

pub fn is_owner(mob: Entity<'_>, entity: Entity<'_>) -> bool {
    tamed(mob).is_some_and(|state| MOBS.get().and_then(|m| m.uuid(entity)) == Some(state.owner))
}

pub fn held_item(click: &UseMob<'_>) -> Option<String> {
    let held = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    match held {
        Some(Value::Compound(mut nbt)) => match nbt.remove("id") {
            Some(Value::String(id)) => Some(id),
            _ => None,
        },
        _ => None,
    }
}

fn apply_creative_meal(click: &UseMob<'_>) -> UseResult {
    let (Some(player), Some(mob), Some(mobs)) = (click.player, click.mob, MOBS.get()) else {
        return UseResult::Pass;
    };
    if !click.creative {
        mobs.message(
            player,
            "Creative Dragon Tame Meal requires Creative mode.",
            true,
        );
        return UseResult::Fail;
    }
    let Some(owner) = mobs.uuid(player) else {
        return UseResult::Fail;
    };
    if mobs.health(mob).is_none_or(|(health, _)| health <= 0.0) {
        return UseResult::Fail;
    }
    if let Some(state) = tamed(mob) {
        let message = if state.owner == owner {
            "This dragon is already yours."
        } else {
            "This dragon already has an owner."
        };
        mobs.message(player, message, true);
        return UseResult::Consume;
    }
    if !admin_tame(click.world, mob, owner) {
        return UseResult::Fail;
    }
    mobs.message(player, "Dragon tamed.", true);
    UseResult::Success
}

pub(crate) fn admin_tame(world: World<'_>, mob: Entity<'_>, owner: [u8; 16]) -> bool {
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    tamed(mob).is_none()
        && MOBS
            .get()
            .and_then(|mobs| mobs.health(mob))
            .is_some_and(|(hp, _)| hp > 0.0)
        && tame_with_order(world, mob, owner, Order::Follow)
}

/// Only these seven species expose a grooming table and a pluckable scale.
fn grooming_species(kind: &str) -> Option<&str> {
    let species = kind.strip_prefix("saintsdragons:")?;
    matches!(
        species,
        "atroxiia"
            | "cindervane"
            | "ignivorus"
            | "raevyx"
            | "stegonaut"
            | "varasuchus"
            | "volitans"
    )
    .then_some(species)
}

fn brush_target(state: Option<Tamed>, health: Option<(f32, f32)>) -> Option<Tamed> {
    state.filter(|_| health.is_some_and(|(current, _)| current > 0.0))
}

/// DragonGroomingComponent.tryBrush.
fn brush(click: &mut UseMob<'_>, golden: bool) -> UseResult {
    let (Some(player), Some(mob), Some(mobs)) = (click.player, click.mob, MOBS.get()) else {
        return UseResult::Pass;
    };
    let species = mobs.kind(mob).and_then(grooming_species);
    let now = tick_count();
    let Some(reservation) = BrushReservation::claim(mob.id(), now) else {
        return UseResult::Consume;
    };
    let Some(before_state) = mobs.state(mob) else {
        return UseResult::Consume;
    };
    let Some(old) = brush_target(Tamed::decode(&before_state), mobs.health(mob)) else {
        return UseResult::Consume;
    };
    if (old.regrowth > 0 || species.is_none()) && old.happiness == 100 {
        mobs.message(player, "This dragon's scales are still growing.", true);
        return UseResult::Consume;
    }
    let Some(view) = mob.view() else {
        return UseResult::Fail;
    };
    let Some(original) = click.stack.read() else {
        return UseResult::Fail;
    };
    let (count, rewards) = if let Some(species) = species.filter(|_| old.regrowth == 0) {
        let count = (if golden { 6 } else { 1 }) + random(5) as i32;
        let Some(rewards) = grooming::roll(mob, player, species, count) else {
            return UseResult::Fail;
        };
        (count, rewards)
    } else {
        (0, Vec::new())
    };
    let mut next = old;
    if crate::config::gameplay("happinessDecayEnabled") {
        next.happiness = (old.happiness + if golden { 20 } else { 10 }).min(100);
    }
    if count > 0 {
        next.regrowth = REGROWTH_TICKS;
        next.plucked = false;
    }
    let after_state = next.encode();
    // The loot roll happened outside the global timer lock. Recheck the exact
    // participant preimages before staging state or wear.
    if !stage_brush(click, mob, &before_state, &after_state, &original) {
        return UseResult::Fail;
    }
    if !click.creative && !wear_tool(click, &original) {
        let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
        if mobs.state(mob).as_deref() == Some(after_state.as_slice()) {
            mobs.set_state(mob, &before_state);
        }
        return UseResult::Fail;
    }
    let after_hand = grooming::hand_witness(&click.stack);
    let mut drops = grooming::drop_at(click.world, view.position, &rewards);
    if drops == grooming::Drops::RolledBack {
        // Every witnessed item has been retired. Refund only the same actual
        // held stack and state; a nonempty unreadable hand is not a witness.
        if refund_brush(
            click,
            mob,
            &after_state,
            &before_state,
            &original,
            after_hand.as_deref(),
        ) {
            return UseResult::Fail;
        }
        drops = grooming::Drops::Partial;
    }
    reservation.completed(now);
    if let Some(effects) = EFFECTS.get() {
        if next.happiness > old.happiness {
            let pitch = 1.25 + (random(1024) as f32 / 1024.0) * 0.15;
            effects.play_sound(
                click.world,
                view.position,
                "minecraft:entity.experience_orb.pickup",
                SOUND_PLAYERS,
                0.45,
                pitch,
            );
        }
        let sound = if cfg!(feature = "original-assets") {
            "saintsdragons:brushing"
        } else {
            "minecraft:item.brush.brushing.generic"
        };
        effects.play_sound(click.world, view.position, sound, SOUND_PLAYERS, 1.0, 1.0);
    }
    if drops == grooming::Drops::Partial {
        mobs.message(player, "Some grooming drops were blocked.", true);
    } else if count > 0 && rewards.is_empty() {
        mobs.message(player, "The brush yielded no drops.", true);
    } else if count > 0 {
        mobs.message(player, &format!("Brushed off {count} scales."), true);
    } else {
        mobs.message(player, "Brushing raised the dragon's happiness.", true);
    }
    UseResult::Success
}

fn stage_brush(
    click: &UseMob<'_>,
    mob: Entity<'_>,
    before: &[u8],
    after: &[u8],
    hand: &[u8],
) -> bool {
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    MOBS.get().is_some_and(|mobs| {
        mobs.health(mob).is_some_and(|(hp, _)| hp > 0.0)
            && mobs.state(mob).as_deref() == Some(before)
            && click.stack.read().as_deref() == Some(hand)
            && mobs.set_state(mob, after)
    })
}

fn refund_brush(
    click: &mut UseMob<'_>,
    mob: Entity<'_>,
    after: &[u8],
    before: &[u8],
    original: &[u8],
    after_hand: Option<&[u8]>,
) -> bool {
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    MOBS.get().is_some_and(|mobs| {
        mobs.state(mob).as_deref() == Some(after)
            && (click.creative
                || after_hand.is_some_and(|expected| {
                    grooming::hand_witness(&click.stack).as_deref() == Some(expected)
                }))
            && (click.creative || click.stack.write(original))
            && mobs.set_state(mob, before)
    })
}

/// DragonGroomingComponent.tryPluck.
fn pluck(click: &mut UseMob<'_>) -> UseResult {
    let (Some(player), Some(mob), Some(mobs), Some(vitals)) =
        (click.player, click.mob, MOBS.get(), crate::MOB_HEALTH.get())
    else {
        return UseResult::Pass;
    };
    let guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    if guard
        .as_ref()
        .is_some_and(|timers| timers.brushing.contains(&mob.id()))
    {
        return UseResult::Consume;
    }
    let old = tamed(mob);
    let health = mobs.health(mob).map_or(0.0, |(health, _)| health);
    let kind = mobs.kind(mob).unwrap_or_default();
    let id = grooming_species(kind).map(|_| format!("{kind}_scale"));
    let name = crate::binders::saved_name(mob).unwrap_or_else(|| {
        crate::roster::display(kind.strip_prefix("saintsdragons:").unwrap_or(kind)).to_owned()
    });
    let reason = match old {
        None => format!("{name} must be tamed before a scale can be plucked."),
        Some(state) if mobs.uuid(player) != Some(state.owner) => {
            format!("{name} will not let you near its scales.")
        }
        Some(_) if crate::eggs::is_juvenile(mob) => {
            format!("{name} is too young to have a scale plucked.")
        }
        Some(_) if id.is_none() => format!("{name} has no scale that can be plucked."),
        Some(state) if state.regrowth == 0 => {
            format!("{name}'s scales are ready to be brushed normally.")
        }
        Some(state) if state.plucked => format!(
            "A scale has already been forcibly plucked from {name} during this shedding cycle."
        ),
        Some(_) if health <= 5.0 => format!("{name} is too weak to endure having a scale plucked."),
        Some(_) => String::new(),
    };
    if !reason.is_empty() {
        mobs.message(player, &reason, true);
        return UseResult::Consume;
    }
    let (Some(old), Some(id)) = (old, id) else {
        return UseResult::Fail;
    };
    let (Ok(reward), Some(original)) = (
        fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(id)),
            ("count", Value::Int(3)),
        ])),
        click.stack.read(),
    ) else {
        return UseResult::Fail;
    };
    let mut next = old;
    next.regrowth = REGROWTH_TICKS;
    next.plucked = true;
    if crate::config::gameplay("happinessDecayEnabled") {
        next.happiness = old.happiness.saturating_sub(40);
    }
    if !mobs.set_state(mob, &next.encode()) {
        return UseResult::Fail;
    }
    let wore_tool = !click.creative && wear_tool(click, &original);
    if (!click.creative && !wore_tool) || !vitals.set(mob, health - 5.0) {
        if wore_tool {
            click.stack.write(&original);
        }
        mobs.set_state(mob, &old.encode());
        return UseResult::Fail;
    }
    if !click.give(&reward)
        && !mob.view().is_some_and(|view| {
            STACKS.get().is_some_and(|stacks| {
                stacks
                    .spawn(click.world, view.position, [0.0, 0.2, 0.0], &reward)
                    .is_some()
            })
        })
    {
        vitals.set(mob, health);
        if wore_tool {
            click.stack.write(&original);
        }
        mobs.set_state(mob, &old.encode());
        return UseResult::Fail;
    }
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        let sound = if cfg!(feature = "original-assets") {
            "saintsdragons:plucking"
        } else {
            "minecraft:item.shears.snip"
        };
        effects.play_sound(click.world, view.position, sound, SOUND_NEUTRAL, 1.0, 1.0);
    }
    crate::roost::wake(mob, false, 100);
    if kind != "saintsdragons:nulljaw" {
        crate::visuals::hurt_reaction(click.world, mob, kind);
    }
    crate::audio::hurt(click.world, mob, kind);
    crate::codex::remember(click.world, mob, None);
    mobs.message(
        player,
        &format!("You forcibly pluck a scale from {name}."),
        true,
    );
    UseResult::Success
}

fn wear_tool(click: &mut UseMob<'_>, original: &[u8]) -> bool {
    // DragonGroomingComponent.damageBrush/damagePlucker use hurtAndBreak(1).
    // Native wear honors Unbreaking, Unbreakable and the stack's durability.
    STACKS
        .get()
        .and_then(|stacks| stacks.damage(original, 1))
        .is_some_and(|bytes| click.stack.write(&bytes))
}

pub fn regrow(mob: Entity<'_>) {
    if !tamed(mob).is_some_and(|state| state.regrowth > 0) {
        return;
    }
    let guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    if guard
        .as_ref()
        .is_some_and(|timers| timers.brushing.contains(&mob.id()))
    {
        return;
    }
    if let (Some(mobs), Some(mut state)) = (MOBS.get(), tamed(mob))
        && state.tick_regrowth()
    {
        mobs.set_state(mob, &state.encode());
    }
}

// Nulljaw.java:620-622 rejects its own rider before food or command handling.
fn blocks_mounted_interaction(kind: Option<&str>, vehicle: Option<i32>, mob_id: i32) -> bool {
    kind == Some("saintsdragons:nulljaw") && vehicle == Some(mob_id)
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let item = held_item(click).unwrap_or_default();
    if item == crate::nucleus::CONTROLLER {
        return crate::nucleus::use_on_mob(click);
    }
    if click.mob.and_then(|mob| MOBS.get()?.kind(mob)) == Some(crate::mossback::KIND) {
        return crate::mossback::interact(click);
    }
    let (Some(player), Some(mob), Some(mobs), Some(tags)) =
        (click.player, click.mob, MOBS.get(), TAGS.get())
    else {
        return UseResult::Pass;
    };
    let Some(uuid) = mobs.uuid(player) else {
        return UseResult::Pass;
    };
    if mobs.health(mob).is_none_or(|(health, _)| health <= 0.0) {
        return UseResult::Pass;
    }
    if mobs.kind(mob) == Some(crate::ivy::KIND) {
        return crate::ivy::use_on_mob(click);
    }
    if crate::debug::stick(click, &item) {
        return UseResult::Success;
    }
    crate::advancements::award(player, "encounter_dragon", "encounter_dragon");
    if item == CREATIVE_MEAL {
        if mobs.kind(mob).and_then(mount_profile).is_none() {
            return UseResult::Pass;
        }
        return apply_creative_meal(click);
    }
    let item = item.as_str();
    if item == crate::codex::traits::FLOWER
        && mobs
            .kind(mob)
            .is_some_and(|kind| crate::spawns::DRAGONS.contains(&kind))
    {
        return crate::codex::traits::use_on_mob(click.world, player, mob);
    }
    if item == crate::codex::ID {
        if mobs.kind(mob).and_then(mount_profile).is_none() {
            return UseResult::Pass;
        }
        return crate::codex::use_on_mob(click);
    }
    if let Some(result) = crate::binders::capture(click, item) {
        return result;
    }
    if matches!(item, appearance::GENDER_WAND | appearance::VARIANT_BRUSH) {
        return appearance::use_tool(click, item);
    }
    if item == PLUCKER {
        return pluck(click);
    }
    if matches!(item, BRUSH | GOLDEN_BRUSH) {
        return brush(click, item == GOLDEN_BRUSH);
    }
    if let Some(result) = sylvestria::interact(click, item) {
        return result;
    }
    if blocks_mounted_interaction(mobs.kind(mob), player.vehicle(), mob.id()) {
        return UseResult::Pass;
    }
    if let Some(result) = crate::wild::sleep_refusal(click) {
        return result;
    }
    // These Java handlers route crouch-feeding through breeding even for tame babies.
    if matches!(
        mobs.kind(mob),
        Some(
            "saintsdragons:volitans"
                | "saintsdragons:nulljaw"
                | "saintsdragons:ignivorus"
                | "saintsdragons:raevyx"
                | crate::CINDERVANE
        )
    ) && let Some(result) = crate::breed::feed(click, item)
    {
        return result;
    }
    if mobs.kind(mob) == Some("saintsdragons:sylvestria") {
        if !click.main_hand || mobs.game_mode(player) == Some(3) {
            return UseResult::Pass;
        }
        if tags.contains("item", "saintsdragons:foods/sylvestria", item) {
            if owner(mob) != Some(uuid) {
                return UseResult::Pass;
            }
            let juvenile = crate::eggs::is_juvenile(mob);
            if !juvenile && click.sneaking {
                return UseResult::Pass;
            }
            if !crate::baby::start_eating(mob, if juvenile { 13 } else { 28 }) {
                return UseResult::Consume;
            }
            let hearty = item == HEARTY_MEAL;
            if !click.creative {
                click.stack.shrink(1);
            }
            crate::hunger::feed(mob, hearty);
            crate::audio::eat(click.world, mob, item);
            if !juvenile {
                mobs.heal(mob, if hearty { 28.0 } else { 10.0 });
            }
            return UseResult::Consume;
        }
    }
    if let Some(result) = crate::baby::interact(click, item) {
        return result;
    }
    if let Some(result) = release_equipment::attach(click, item) {
        return result;
    }
    if let Some(result) = attach_equipment(click, item) {
        return result;
    }
    if let Some(result) = crate::breed::feed(click, item) {
        return result;
    }
    if let Some(result) = crate::wild::feed(click, item) {
        return result;
    }
    if let Some(result) = crate::wild::interact(click, item) {
        return result;
    }
    if let Some(result) = crate::stun::feed(click, item) {
        return result;
    }
    if mobs.kind(mob) != Some(crate::CINDERVANE) {
        return mount_interact(click, item);
    }
    let state = tamed(mob);

    if tags.contains("item", FOOD_TAG, item) {
        if state.is_some() && mobs.game_mode(player) == Some(3) {
            return UseResult::Pass;
        }
        if !crate::baby::start_eating(mob, CINDERVANE_FEED_COOLDOWN) {
            mobs.message(player, "Cindervane is still eating.", true);
            return UseResult::Consume;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        crate::audio::eat(click.world, mob, item);
        let remaining_food = cindervane_remaining_food(item, click.stack.count());
        let hearty = remaining_food == HEARTY_MEAL;
        if hearty {
            mob.add_effect("minecraft:regeneration", 200, 1, false, true);
        }
        let hungry = crate::hunger::feed(mob, hearty);
        if state.is_some() {
            let heal = if hearty { 15.0 } else { 5.0 };
            let full = mobs
                .health(mob)
                .is_some_and(|(health, max)| health + heal >= max);
            mobs.heal(mob, heal);
            feed_particles(click.world, mob, true);
            let message = match (full, hungry) {
                (true, true) => "Feeding Cindervane...",
                (true, false) => "Cindervane is fully healed!",
                _ => "Cindervane is being healed...",
            };
            mobs.message(player, message, true);
        } else {
            let chance =
                (crate::dragon_config::cindervane_food_chance(remaining_food) * 10_000.0) as u64;
            let success = random(1_000_000) < chance && tame(click.world, mob, uuid);
            feed_particles(click.world, mob, success);
        }
        return UseResult::Success;
    }

    mount_interact(click, item)
}

// CindervaneInteractionHandler.java:53-61, 237-256 checks food after shrinking the stack.
fn cindervane_remaining_food(item: &str, remaining: u32) -> &str {
    if remaining == 0 { "" } else { item }
}

/// DragonSaddleInteractionHelper and each species' mounting handler.
fn mount_interact(click: &mut UseMob<'_>, item: &str) -> UseResult {
    let (Some(player), Some(mob), Some(mobs), Some(ai), Some(entities)) = (
        click.player,
        click.mob,
        MOBS.get(),
        MOB_AI.get(),
        ENTITIES.get(),
    ) else {
        return UseResult::Pass;
    };
    let Some(kind) = mobs.kind(mob) else {
        return UseResult::Pass;
    };
    let Some(profile) = mount_profile(kind) else {
        return UseResult::Pass;
    };
    if !click.main_hand {
        return UseResult::Pass;
    }
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut state) = tamed(mob) else {
        return UseResult::Pass;
    };
    let owner = mobs.uuid(player) == Some(state.owner);
    if !owner && profile.seats == 1 {
        return UseResult::Pass;
    }
    // Food clicks never cycle commands for these handlers, including refused feeds.
    if matches!(
        kind,
        "saintsdragons:ignivorus" | "saintsdragons:atroxiia" | "saintsdragons:raevyx"
    ) && TAGS.get().is_some_and(|tags| {
        tags.contains(
            "item",
            &format!(
                "saintsdragons:foods/{}",
                kind.trim_start_matches("saintsdragons:")
            ),
            item,
        )
    }) {
        return UseResult::Pass;
    }
    let crouching = if kind == "saintsdragons:nulljaw" {
        player.is_crouching() == Some(true)
    } else {
        click.sneaking
    };
    if crouching {
        if !owner
            || !matches!(
                kind,
                crate::CINDERVANE
                    | crate::wild::VARASUCHUS
                    | "saintsdragons:stegonaut"
                    | "saintsdragons:nulljaw"
                    | "saintsdragons:atroxiia"
                    | "saintsdragons:volitans"
                    | "saintsdragons:ignivorus"
                    | "saintsdragons:raevyx"
                    | "saintsdragons:sylvestria"
            )
            || (!item.is_empty() && kind == "saintsdragons:nulljaw")
        {
            return UseResult::Pass;
        }
        if kind == "saintsdragons:raevyx" && crate::roost::sleep_clip(mob.id()).is_some() {
            let name = crate::binders::saved_name(mob).unwrap_or_else(|| "Raevyx".to_owned());
            mobs.message(player, &format!("{name} is sleeping."), true);
            return UseResult::Success;
        }
        let (order, label) = match state.order {
            Order::Follow
                if kind != "saintsdragons:nulljaw"
                    && matches!(
                        kind,
                        "saintsdragons:atroxiia"
                            | "saintsdragons:stegonaut"
                            | "saintsdragons:volitans"
                            | "saintsdragons:ignivorus"
                            | crate::wild::VARASUCHUS
                    )
                    && mob.view().is_some_and(|v| !v.on_ground)
                    && mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER == 0 =>
            {
                (Order::Wander, "wandering")
            }
            Order::Follow
                if kind == "saintsdragons:atroxiia"
                    && mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0 =>
            {
                (Order::Sit, "staying")
            }
            Order::Follow => (Order::Sit, "sitting"),
            Order::Sit => (Order::Wander, "wandering"),
            Order::Wander => (Order::Follow, "following"),
        };
        let was_sitting = state.order == Order::Sit;
        state.order = order;
        if !mobs.set_state(mob, &state.encode()) {
            return UseResult::Fail;
        }
        if kind == "saintsdragons:raevyx" && mobs.passengers(mob).is_empty() {
            if state.order == Order::Sit
                && mob.view().is_some_and(|view| !view.on_ground)
                && crate::combat_raevyx::flying_for_sit(mob)
            {
                crate::flight::released(mob);
                ai.set_target(click.world, mob, None);
            } else if was_sitting && crate::flight::released_active(mob.id()) {
                crate::combat_raevyx::clear_aerial_for_sit(mob);
            }
        }
        ai.stop(mob);
        let name = crate::roster::display(kind.trim_start_matches("saintsdragons:"));
        mobs.message(player, &format!("{name} is {label}."), true);
        return UseResult::Success;
    }
    if kind == "saintsdragons:atroxiia" && !item.is_empty() {
        return UseResult::Pass;
    }
    if crate::eggs::is_juvenile(mob) {
        return if juvenile_mount_consumes(kind, owner) {
            UseResult::Consume
        } else {
            UseResult::Pass
        };
    }
    if kind == "saintsdragons:sylvestria" {
        if player.vehicle().is_some() {
            return UseResult::Consume;
        }
        if owner && !state.saddle {
            drop(_guard);
            cargo::open_sylvestria_equipment(click.world, player, mob);
            return UseResult::Consume;
        }
    }
    if owner && profile.saddle && !state.saddle {
        let name = crate::binders::saved_name(mob).unwrap_or_else(|| {
            crate::roster::display(kind.trim_start_matches("saintsdragons:")).to_owned()
        });
        mobs.message(
            player,
            &format!("{name} won't let you ride without a saddle."),
            true,
        );
        return UseResult::Consume;
    }

    if player.vehicle() == Some(mob.id()) {
        return UseResult::Consume;
    }
    // Species food handlers run first; an unhandled food is not a mounting click.
    if TAGS.get().is_some_and(|tags| {
        tags.contains(
            "item",
            &format!(
                "saintsdragons:foods/{}",
                kind.trim_start_matches("saintsdragons:")
            ),
            item,
        )
    }) {
        return UseResult::Pass;
    }
    let mut passengers = mobs.passengers(mob);
    let owner_in_first_seat = passengers.first().is_some_and(|&first| {
        entities.with_entity(click.world, first, |rider| mobs.uuid(rider))
            == Some(Some(state.owner))
    });
    if owner {
        if !profile.owner_can_mount(state, false) {
            if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
                let [x, y, z] = view.position;
                effects.particles(
                    click.world,
                    "minecraft:angry_villager",
                    [x, y + 2.0, z],
                    [0.3, 0.2, 0.3],
                    0.0,
                    6,
                );
            }
            return UseResult::Consume;
        }
        if !passengers.is_empty() {
            if profile.seats == 1 || owner_in_first_seat {
                return UseResult::Consume;
            }
            // Cindervane's owner can reclaim the controlling seat.
            entities.with_entity(click.world, passengers[0], |rider| rider.stop_riding());
            passengers = mobs.passengers(mob);
            if !passengers.is_empty() {
                return UseResult::Fail;
            }
        }
    } else {
        if let Err(message) = profile.guest_seat(passengers.len(), owner_in_first_seat) {
            mobs.message(player, message, true);
            return UseResult::Fail;
        }
        if !state.saddle {
            return UseResult::Fail;
        }
    }
    configure_seats(mob, kind, false);
    if !player.start_riding(mob.id(), !owner) {
        return UseResult::Fail;
    }
    if kind == "saintsdragons:nulljaw" {
        nudge_nulljaw_rider(click.world, mob, player);
    }
    if owner {
        if matches!(
            kind,
            crate::CINDERVANE | "saintsdragons:nulljaw" | crate::rider_flight::sylvestria::KIND
        ) {
            crate::rider_actions::clear_flight_movement(mob);
        }
        if kind == "saintsdragons:stegonaut" {
            crate::combat_stegonaut::clear_sit(mob);
        }
        if state.order == Order::Sit {
            state.order = Order::Follow;
            mobs.set_state(mob, &state.encode());
        }
        crate::roost::wake(
            mob,
            true,
            match kind {
                crate::wild::VARASUCHUS => 200,
                "saintsdragons:stegonaut" => 0,
                _ => 100,
            },
        );
        ai.stop(mob);
        ai.set_target(click.world, mob, None);
        crate::senses::clear_combat_memory(mob.id());
    }
    UseResult::Success
}

fn juvenile_mount_consumes(kind: &str, owner: bool) -> bool {
    owner
        && matches!(
            kind,
            "saintsdragons:ignivorus"
                | "saintsdragons:atroxiia"
                | "saintsdragons:stegonaut"
                | "saintsdragons:sylvestria"
        )
}

/// DragonSaddleInteractionHelper.handle: attach equipment on an owned adult.
/// Cargo and slot removal require the rider inventory action and entity-backed menu.
fn attach_equipment(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    if !click.main_hand {
        return None;
    }
    let (mob, player, mobs) = (click.mob?, click.player?, MOBS.get()?);
    let kind = mobs.kind(mob)?;
    if !(release_equipment::cargo_carrier(kind)
        || (item == SADDLE && release_equipment::armor_for(kind).is_some()))
        || (!matches!(item, SADDLE | CHEST) && kind != "saintsdragons:atroxiia")
        || crate::eggs::is_juvenile(mob)
    {
        return None;
    }
    let _guard = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut state = tamed(mob)?;
    if state.owner != mobs.uuid(player)? {
        return None;
    }
    let sound = match item {
        SADDLE if !state.saddle => {
            state.saddle = true;
            "minecraft:entity.horse.saddle"
        }
        CHEST if !state.chest => {
            if !state.saddle {
                let name = crate::binders::saved_name(mob).unwrap_or_else(|| {
                    crate::roster::names()
                        .find(|(id, _)| {
                            mobs.kind(mob)
                                .and_then(|kind| kind.strip_prefix("saintsdragons:"))
                                == Some(*id)
                        })
                        .map_or("Dragon", |(_, name)| name)
                        .to_owned()
                });
                mobs.message(
                    player,
                    &format!("{name} needs a saddle before you can attach a chest."),
                    true,
                );
                return Some(UseResult::Success);
            }
            state.chest = true;
            "minecraft:entity.donkey.chest"
        }
        _ if atroxiia_requires_saddle(kind, click.sneaking, state.saddle) => {
            let name = crate::binders::saved_name(mob).unwrap_or_else(|| "Atroxiia".to_owned());
            mobs.message(
                player,
                &format!("{name} won't let you ride without a saddle."),
                true,
            );
            return Some(UseResult::Success);
        }
        _ => return None,
    };
    if !mobs.set_state(mob, &state.encode()) {
        return Some(UseResult::Fail);
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    let award = if item == SADDLE {
        "saddle_up"
    } else {
        "pack_animal"
    };
    crate::advancements::award(player, award, award);
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        effects.play_sound(click.world, view.position, sound, SOUND_NEUTRAL, 1.0, 1.0);
    }
    Some(UseResult::Success)
}

// AtroxiiaInteractionHandler.java:193-215 calls the saddle helper before feeding;
// DragonSaddleInteractionHelper.java:51-54 handles every standing unsaddled click.
fn atroxiia_requires_saddle(kind: &str, sneaking: bool, saddled: bool) -> bool {
    kind == "saintsdragons:atroxiia" && !sneaking && !saddled
}

/// A successful taming feed: Nulljaw retains its initial follow command;
/// the other food taming handlers order the dragon to sit.
pub fn tame(world: World<'_>, mob: Entity<'_>, owner: [u8; 16]) -> bool {
    let order = if MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:nulljaw") {
        Order::Follow
    } else {
        Order::Sit
    };
    tame_with_order(world, mob, owner, order)
}

/// DragonTameCommand and natural taming share ownership initialization and
/// advancement awarding; the creative tool leaves the dragon standing.
fn tame_with_order(world: World<'_>, mob: Entity<'_>, owner: [u8; 16], order: Order) -> bool {
    let (Some(mobs), Some(ai)) = (MOBS.get(), MOB_AI.get()) else {
        return false;
    };
    let state = Tamed {
        owner,
        order,
        saddle: false,
        chest: false,
        regrowth: 0,
        happiness: 100,
        plucked: false,
    };
    if !mobs.set_state(mob, &state.encode()) {
        return false;
    }
    mobs.make_persistent(mob);
    ai.stop(mob);
    ai.set_target(world, mob, None);
    crate::senses::clear_combat_memory(mob.id());
    crate::codex::remember(world, mob, None);
    if let Some(species) = mobs
        .kind(mob)
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
    {
        if species == "ignivorus" {
            crate::combat_ignivorus::clear_taming_cooldown(mob);
        }
        let advancement = format!("tame_{species}");
        crate::advancements::award_uuid(world, owner, &advancement, &advancement);
    }
    true
}

pub fn feed_particles(world: World<'_>, mob: Entity<'_>, happy: bool) {
    crate::particles::tame(world, mob, happy);
}

pub fn death(world: World<'_>, mob: Entity<'_>) {
    crate::dragon_loot::select_death_loot(mob);
    release_equipment::death(world, mob);
    if MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:moop") {
        crate::moop::death(mob);
    }
    crate::rider_actions::clear_flight_movement(mob);
    crate::combat_nulljaw::death(world, mob);
    if MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:ignivorus") {
        crate::combat_ignivorus::death(world, mob);
    }
    if MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some(crate::mossback::KIND)
        && crate::mossback::baby(mob)
        && let Ok(loot) = moddedmc_api::mobs::require_loot()
    {
        loot.suppress(mob);
    }
    crate::audio::death(world, mob);
    crate::nucleus::defeated(world, mob);
    if is_tamed(mob)
        && let Some(id) = MOBS.get().and_then(|m| m.uuid(mob))
    {
        crate::codex::traits::forget(world, id);
    }
    crate::codex::remove(world, mob);
    crate::flight::forget(mob.id());
    crate::rider_flight::forget(mob.id());
    crate::swarm::death(mob);
    crate::breed::forget(mob.id());
    crate::wild::forget(mob.id());
    sylvestria::forget(mob.id());
    crate::family::forget(mob.id());
    crate::dance::forget(mob.id());
    crate::cindervane_wild::forget(mob.id());
    crate::roost::forget(mob.id());
    crate::senses::forget(mob.id());
    crate::nulljaw_pack::forget(mob.id());
    crate::hunger::forget(mob.id());
    crate::hunt::forget(mob.id());
    crate::baby::forget(mob.id());
    crate::combat_volitans::forget(mob.id());
    crate::ivy::forget(mob.id());
    crate::combat_varasuchus::forget(mob.id());
    crate::visuals::death(world, mob);
    let (chest, cargo) = {
        let mut lock = TIMERS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(timers) = lock.as_mut() {
            timers.brush.remove(&mob.id());
        }
        let (Some(mobs), Some(mut state)) = (MOBS.get(), tamed(mob).filter(|state| state.saddle))
        else {
            return;
        };
        let chest = state.chest;
        state.saddle = false;
        state.chest = false;
        if !mobs.set_state(mob, &state.encode()) {
            return;
        }
        (
            chest,
            if chest {
                cargo::take_on_death(mob)
            } else {
                Vec::new()
            },
        )
    };
    cargo::drop_stacks(world, mob, cargo);
    let (Some(stacks), Some(view)) = (STACKS.get(), mob.view()) else {
        return;
    };
    for item in [Some(SADDLE), chest.then_some(CHEST)].into_iter().flatten() {
        if let Ok(stack) = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(item.to_owned())),
            ("count", Value::Int(1)),
        ])) {
            stacks.spawn(world, view.position, [0.0; 3], &stack);
        }
    }
}

pub fn ride_or_sit(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(mobs), Some(ai), Some(entities), Some(state)) =
        (MOBS.get(), MOB_AI.get(), ENTITIES.get(), tamed(mob))
    else {
        return false;
    };
    let passengers = mobs.passengers(mob);
    if passengers.is_empty() {
        crate::rider_flight::forget(mob.id());
    }
    if passengers.is_empty()
        && matches!(
            mobs.kind(mob),
            Some(
                crate::CINDERVANE | "saintsdragons:nulljaw" | crate::rider_flight::sylvestria::KIND
            )
        )
    {
        crate::rider_actions::clear_flight_movement(mob);
    }
    let standing_up = passengers.is_empty()
        && match mobs.kind(mob) {
            Some(crate::CINDERVANE) => crate::combat::sitting_transition(mob),
            Some("saintsdragons:volitans") => crate::combat_volitans::sitting_transition(mob),
            Some(crate::wild::VARASUCHUS) => crate::combat_varasuchus::sitting_transition(mob),
            Some("saintsdragons:stegonaut") => crate::combat_stegonaut::sitting_transition(mob),
            _ => false,
        };
    let active = ((state.order == Order::Sit || standing_up)
        && !released_in_flight(mob)
        && !crate::breed::wants_mate(world, mob))
        || passengers
            .first()
            .is_some_and(|&id| !crate::combat::holding(mob, id));
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => active,
        goal_phase::START => {
            if passengers
                .first()
                .is_some_and(|&id| !crate::combat::holding(mob, id))
                && let Some(kind) = mobs.kind(mob)
            {
                configure_seats(mob, kind, false);
            }
            ai.stop(mob);
            ai.set_target(world, mob, None);
            false
        }
        goal_phase::TICK => {
            if let Some(&first) = passengers.first() {
                entities.with_entity(world, first, |rider| {
                    if mobs.uuid(rider) == Some(state.owner) {
                        if mobs.kind(mob) == Some(crate::taming::sylvestria::KIND)
                            && crate::combat_sylvestria::ground_locked(mob)
                        {
                            crate::combat_sylvestria::hold(mob);
                            return;
                        }
                        if mobs.kind(mob) == Some(crate::wild::VARASUCHUS) {
                            crate::combat_varasuchus::ride(world, mob, rider);
                        } else if mobs.kind(mob) == Some("saintsdragons:stegonaut") {
                            crate::combat_stegonaut::ride(world, mob, rider);
                        } else if mobs.kind(mob) == Some("saintsdragons:atroxiia") {
                            crate::combat_atroxiia::ride(world, mob, rider);
                        } else {
                            ride(world, mob, rider);
                        }
                    } else if mobs.kind(mob) != Some(crate::CINDERVANE) {
                        rider.stop_riding();
                    }
                });
            }
            false
        }
        _ => false,
    }
}

fn ride(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    let (Some(mobs), Some(view), Some(look), Some(body)) =
        (MOBS.get(), mob.view(), rider.view(), rider.body())
    else {
        return;
    };
    if mobs.kind(mob) == Some(crate::rider_flight::sylvestria::KIND) {
        if crate::eggs::is_juvenile(mob) || visual_equipment(mob) & 1 == 0 {
            crate::rider_flight::forget(mob.id());
            crate::rider_actions::clear_flight_movement(mob);
            rider.stop_riding();
            return;
        }
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
            ai.set_target(world, mob, None);
        }
        // The registered physics callback owns the movement step.
        return;
    }
    if crate::combat::flexing(mob) {
        if let Some(
            kind @ (crate::CINDERVANE | "saintsdragons:raevyx" | "saintsdragons:ignivorus"),
        ) = mobs.kind(mob)
        {
            crate::rider_flight::hold_locked(
                kind,
                mob.id(),
                rider.id(),
                tick_count(),
                view.on_ground,
                mob.water_contact()
                    .is_some_and(|(water, _, lava)| water || lava),
            );
        }
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..EntityChange::default()
        });
        return;
    }
    let keys = mobs.player_input(rider).unwrap_or(0);
    if mobs.kind(mob) == Some("saintsdragons:nulljaw") {
        nudge_nulljaw_rider(world, mob, rider);
        let Some(view) = mob.view() else {
            return;
        };
        let [ascend, descend, accelerate] = crate::rider_actions::flight_movement(mob, rider);
        let (yaw, desired) = nulljaw_rider_motion(
            view.motion,
            view.yaw,
            look.yaw,
            look.pitch,
            body.input,
            [
                ascend || keys & PLAYER_INPUT_JUMP != 0,
                descend,
                accelerate || keys & PLAYER_INPUT_SPRINT != 0,
            ],
        );
        let motion = nulljaw_collision_motion(desired, |delta| {
            let at = crate::flight::add(view.position, delta);
            crate::combat_nulljaw::clear_shell(mob, at, false)
        });
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
            ai.set_target(world, mob, None);
        }
        mob.set_pitch(0.0);
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW | SET_MOTION,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            motion,
            ..EntityChange::default()
        });
        mob.reset_fall_distance();
        rider.reset_fall_distance();
        return;
    }
    if mobs.kind(mob) == Some("saintsdragons:volitans") {
        crate::combat_volitans::ride(world, mob, rider, view, look, body.input, keys);
        return;
    }
    let (ascend, mut descend, accelerate, locked) =
        if mobs.kind(mob) == Some("saintsdragons:raevyx") {
            crate::combat_raevyx::rider_movement(mob)
        } else if mobs.kind(mob) == Some(crate::CINDERVANE) {
            let [ascend, descend, accelerate] = crate::rider_actions::flight_movement(mob, rider);
            (ascend, descend, accelerate, false)
        } else {
            (false, false, false, false)
        };
    let water_contact = || {
        mob.water_contact().map_or_else(
            || {
                let wet = crate::swim_route::wet(world, view.position);
                (wet, wet)
            },
            |(water, submerged, lava)| (water || lava, submerged),
        )
    };
    if locked {
        if mobs.kind(mob) == Some("saintsdragons:raevyx") {
            crate::rider_flight::hold_locked(
                "saintsdragons:raevyx",
                mob.id(),
                rider.id(),
                tick_count(),
                view.on_ground,
                water_contact().0,
            );
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
                ai.set_target(world, mob, None);
            }
            let yaw = crate::combat_raevyx::locked_rider_yaw(view.yaw, look.yaw);
            mob.change(&EntityChange {
                mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                yaw,
                body_yaw: yaw,
                head_yaw: yaw,
                ..EntityChange::default()
            });
            mob.reset_fall_distance();
            rider.reset_fall_distance();
        }
        return;
    }
    let mut sprint = accelerate || keys & PLAYER_INPUT_SPRINT != 0;
    let mut jump = ascend || keys & PLAYER_INPUT_JUMP != 0;
    let mut ground_speed = None;
    let mut key_pitch = false;
    if mobs.kind(mob) == Some(crate::CINDERVANE) {
        key_pitch = crate::rider_actions::cinder_key_pitch(mob, rider);
        ground_speed = Some(cindervane_ground_speed(
            sprint,
            happiness(mob).unwrap_or(100),
        ));
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
            ai.set_target(world, mob, None);
        }
    }
    if mobs.kind(mob) == Some("saintsdragons:raevyx") {
        key_pitch = crate::combat_raevyx::rider_key_pitch(mob);
        ground_speed = Some(raevyx_ground_speed(
            sprint,
            view.motion,
            happiness(mob).unwrap_or(100),
        ));
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
            ai.set_target(world, mob, None);
        }
    }
    if mobs.kind(mob) == Some("saintsdragons:ignivorus") {
        let (locked, ascend, down, accelerate, speed) =
            crate::combat_ignivorus::rider_movement(mob, sprint);
        if locked {
            // Keep the explicit flight state through ability movement locks.
            crate::rider_flight::hold_locked(
                "saintsdragons:ignivorus",
                mob.id(),
                rider.id(),
                tick_count(),
                view.on_ground,
                water_contact().0,
            );
            rider.reset_fall_distance();
            mob.reset_fall_distance();
            return;
        }
        sprint |= accelerate;
        jump |= ascend;
        descend = down;
        ground_speed = Some(speed);
        key_pitch = crate::combat_ignivorus::rider_key_pitch(mob);
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
            ai.set_target(world, mob, None);
        }
    }
    let flying = mobs
        .kind(mob)
        .and_then(mount_profile)
        .is_some_and(|profile| profile.flying);
    let air = flying && (jump || !view.on_ground);
    let kind = mobs.kind(mob).unwrap_or_default();
    let controlled_flight = matches!(
        kind,
        crate::CINDERVANE | "saintsdragons:raevyx" | "saintsdragons:ignivorus"
    );
    if controlled_flight {
        let (wet, submerged) = water_contact();
        let air_input = !matches!(kind, "saintsdragons:ignivorus" | "saintsdragons:raevyx")
            || !wet
            || crate::rider_flight::airborne(mob.id(), tick_count());
        let (strafe, forward, yaw) = mounted_input(kind, air_input, body.input, view.yaw, look.yaw);
        let altitude = if !view.on_ground
            && (descend
                || look.pitch > 30.0
                || crate::rider_flight::visual_clip(mob.id(), tick_count()) == Some("landing"))
        {
            if kind == "saintsdragons:ignivorus" {
                crate::multipart::ignivorus_landing_altitude(world, mob, view)
            } else {
                crate::multipart::landing_altitude(world, mob, view)
            }
        } else {
            f64::INFINITY
        };
        let now = tick_count();
        if let Some(motion) = crate::rider_flight::motion(
            kind,
            mob.id(),
            rider.id(),
            now,
            view.motion,
            crate::rider_flight::Input {
                strafe,
                forward,
                yaw: f64::from(yaw),
                pitch: f64::from(look.pitch),
                sprint,
                up: jump,
                down: descend,
                grounded: view.on_ground,
                near_terrain: altitude
                    <= if kind == "saintsdragons:ignivorus" {
                        4.0
                    } else {
                        8.0
                    },
                terrain_altitude: altitude,
                raw_forward: body.input[2],
                raw_strafe: body.input[0],
                key_pitch,
                flight_speed: match kind {
                    "saintsdragons:ignivorus" => Some(
                        mob.attribute_value("minecraft:flying_speed")
                            .unwrap_or(0.35),
                    ),
                    "saintsdragons:raevyx" => {
                        Some(mob.attribute_value("minecraft:flying_speed").unwrap_or(0.5))
                    }
                    crate::CINDERVANE => Some(
                        mob.attribute_value("minecraft:flying_speed")
                            .unwrap_or(0.60),
                    ),
                    _ => None,
                },
                wet,
                submerged,
                launch_clear: jump
                    && mob.body().is_some_and(|body| {
                        crate::flight_route::motion_clear(
                            world,
                            mob,
                            body,
                            view.position,
                            [
                                0.0,
                                if wet
                                    && matches!(
                                        kind,
                                        crate::CINDERVANE
                                            | "saintsdragons:ignivorus"
                                            | "saintsdragons:raevyx"
                                    )
                                {
                                    1.0
                                } else {
                                    3.0
                                },
                                0.0,
                            ],
                        )
                    }),
            },
            (matches!(
                kind,
                crate::CINDERVANE | "saintsdragons:raevyx" | "saintsdragons:ignivorus"
            ) && !crate::eggs::is_juvenile(mob)
                && mobs.health(mob).is_some_and(|(health, _)| health > 0.0))
            .then(|| {
                EFFECTS
                    .get()
                    .and_then(|e| e.fall_distance(mob))
                    .unwrap_or(0.0)
            }),
        ) {
            if kind == "saintsdragons:ignivorus" && crate::rider_flight::airborne(mob.id(), now) {
                crate::combat_ignivorus::enforce_primary_melee_for_flight(mob);
            }
            if kind == "saintsdragons:raevyx"
                && crate::rider_flight::landed_this_tick(mob.id(), now)
            {
                crate::roost::wake(mob, true, 60);
                if cfg!(feature = "original-assets") {
                    crate::audio::moving(world, mob, "saintsdragons:raevyx_landed", 1.0, 1.0);
                }
            }
            mob.change(&EntityChange {
                mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW | SET_MOTION,
                yaw,
                body_yaw: yaw,
                head_yaw: yaw,
                motion,
                ..EntityChange::default()
            });
            mob.reset_fall_distance();
            rider.reset_fall_distance();
            return;
        }
    }
    let air = air && !controlled_flight;
    if matches!(
        kind,
        crate::CINDERVANE | "saintsdragons:ignivorus" | "saintsdragons:raevyx"
    ) {
        mob.set_pitch(0.0);
    }
    let (strafe, forward, yaw) = mounted_input(kind, air, body.input, view.yaw, look.yaw);
    let yaw_rad = f64::from(yaw).to_radians();
    let speed = match (air, sprint) {
        (false, running) if kind == "saintsdragons:sylvestria" => {
            let walk = crate::dragon_config::sylvestria_ground_speed(false);
            let effective = mob
                .attribute_value("minecraft:movement_speed")
                .unwrap_or(walk);
            crate::dragon_config::sylvestria_ground_speed(running) * effective / walk
        }
        (true, accelerating) if kind == "saintsdragons:sylvestria" => {
            let flight = mob
                .attribute_value("minecraft:flying_speed")
                .unwrap_or(0.75);
            flight * if accelerating { 1.5 } else { 1.0 }
        }
        (true, true) if kind == "saintsdragons:raevyx" => 0.5 * 6.0,
        (true, false) if kind == "saintsdragons:raevyx" => 0.5 * 4.0,
        (true, true) if kind == "saintsdragons:ignivorus" => 0.35 * 4.75,
        (true, false) if kind == "saintsdragons:ignivorus" => 0.35 * 3.95,
        (true, true) => 0.60 * 4.0,
        (true, false) => 0.60 * 3.0,
        (false, true) => ground_speed.unwrap_or(0.45),
        (false, false) => ground_speed.unwrap_or(0.18),
    };
    let desired_x = (strafe * yaw_rad.cos() - forward * yaw_rad.sin()) * speed;
    let desired_z = (strafe * yaw_rad.sin() + forward * yaw_rad.cos()) * speed;
    let vertical = if descend && air {
        if mobs.kind(mob) == Some("saintsdragons:ignivorus") {
            -0.45
        } else {
            -0.85
        }
    } else if air && jump {
        0.45
    } else if air {
        let pitch = f64::from(look.pitch).to_radians();
        (-pitch.sin() * forward.abs() * 0.85).clamp(-0.85, 0.45) - 0.08
    } else {
        view.motion[1].min(0.0)
    };
    let horizontal = |current: f64, desired: f64| {
        if air {
            current + (desired - current) * 0.35
        } else {
            desired
        }
    };
    mob.change(&EntityChange {
        mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW | SET_MOTION,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        motion: [
            horizontal(view.motion[0], desired_x),
            vertical,
            horizontal(view.motion[2], desired_z),
        ],
        ..EntityChange::default()
    });
    mob.reset_fall_distance();
    rider.reset_fall_distance();
}

/// Nulljaw.nudgeUpIfCarriedRiderInWall.
fn nudge_nulljaw_rider(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    let (Some(view), Some(rider_view), Some(body)) = (mob.view(), rider.view(), rider.body())
    else {
        return;
    };
    let half_width = (body.max[0] - body.min[0]) * 0.4;
    let lift = nulljaw_escape_lift(|lift| {
        let center = crate::flight::add(rider_view.position, [0.0, 0.5 + lift, 0.0]);
        let min = crate::flight::add(center, [-half_width, -0.0000005, -half_width]);
        let max = crate::flight::add(center, [half_width, 0.0000005, half_width]);
        let low = crate::flight::cell(min);
        let high = crate::flight::cell(max);
        for x in low.x..=high.x {
            for y in low.y..=high.y {
                for z in low.z..=high.z {
                    let pos = moddedmc_api::abi::Pos { x, y, z };
                    // shortcut: the host exposes solid blocks and shapes, not isSuffocating.
                    if world.block_solid(pos) != Some(true) {
                        continue;
                    }
                    let origin = [f64::from(x), f64::from(y), f64::from(z)];
                    if world.collision_shape(pos).is_some_and(|shapes| {
                        shapes.iter().any(|shape| {
                            (0..3).all(|i| {
                                min[i] < origin[i] + shape.max[i]
                                    && max[i] > origin[i] + shape.min[i]
                            })
                        })
                    }) {
                        return true;
                    }
                }
            }
        }
        false
    });
    if lift > 0.0 {
        mob.set_position(crate::flight::add(view.position, [0.0, lift, 0.0]));
        let mut motion = view.motion;
        motion[1] = motion[1].max(0.20);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..EntityChange::default()
        });
    }
}

fn nulljaw_escape_lift(mut in_wall: impl FnMut(f64) -> bool) -> f64 {
    let mut lifts = 0;
    while lifts < 8 && in_wall(f64::from(lifts) * 0.20) {
        lifts += 1;
    }
    f64::from(lifts) * 0.20
}

/// Nulljaw.handleRiderFlight (0.9.88).
fn nulljaw_rider_motion(
    current: [f64; 3],
    yaw: f32,
    target_yaw: f32,
    pitch: f32,
    input: [f64; 3],
    [up, down, accelerate]: [bool; 3],
) -> (f32, [f64; 3]) {
    let yaw = yaw + ((target_yaw - yaw + 180.0).rem_euclid(360.0) - 180.0) * 0.35;
    let (sin_yaw, cos_yaw) = f64::from(yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(pitch).to_radians().sin_cos();
    let forward = input[2] * if input[2] < 0.0 { 0.5 } else { 1.0 };
    let strafe = input[0] * 0.55;
    let mut desired = [
        -sin_yaw * cos_pitch * forward + cos_yaw * strafe,
        -sin_pitch * forward,
        cos_yaw * cos_pitch * forward + sin_yaw * strafe,
    ];
    let length2 = crate::flight::length_squared(desired);
    if length2 > 1.0e-6 {
        let speed = 0.32 * if accelerate { 1.35 } else { 1.0 };
        desired = desired.map(|v| v * speed / length2.sqrt());
    }
    let vertical = desired[1]
        + if up {
            0.16
        } else if down {
            -0.18
        } else {
            0.0
        };
    (
        yaw,
        [
            (current[0] + (desired[0] - current[0]) * 0.25) * 0.96,
            vertical.clamp(-0.45, 0.45),
            (current[2] + (desired[2] - current[2]) * 0.25) * 0.96,
        ],
    )
}

fn nulljaw_collision_motion(
    desired: [f64; 3],
    mut clear: impl FnMut([f64; 3]) -> bool,
) -> [f64; 3] {
    let [x, y, z] = desired;
    [
        desired,
        [x, y.max(0.0), z],
        [x * 0.35, y.max(0.20), z * 0.35],
        [0.0, 0.20, 0.0],
    ]
    .into_iter()
    .find(|&motion| clear(motion))
    .unwrap_or([0.0; 3])
}

/// DragonRiderControllerHelper.riddenInput and syncYawToRider (0.9.88).
fn cindervane_ground_speed(accelerating: bool, happiness: u8) -> f64 {
    (if accelerating { 0.45 } else { 0.18 }) * crate::hunger::speed_multiplier(happiness)
}

fn raevyx_ground_speed(accelerating: bool, motion: [f64; 3], happiness: u8) -> f64 {
    let running = accelerating && motion[0] * motion[0] + motion[2] * motion[2] > 0.0001;
    (if running { 0.35 } else { 0.20 }) * crate::hunger::speed_multiplier(happiness)
}

fn mounted_input(kind: &str, air: bool, input: [f64; 3], yaw: f32, target: f32) -> (f64, f64, f32) {
    let (strafe, forward, blend) = match (kind, air) {
        (crate::CINDERVANE | "saintsdragons:sylvestria", true) => (0.3, 0.8, 0.30),
        (crate::CINDERVANE | "saintsdragons:sylvestria", false) => (0.4, 0.7, 0.25),
        ("saintsdragons:raevyx" | "saintsdragons:ignivorus", true) => (0.4, 1.0, 0.35),
        ("saintsdragons:raevyx" | "saintsdragons:ignivorus", false) => (0.5, 0.9, 0.28),
        _ => return (input[0] * 0.4, input[2], target),
    };
    let backward = if input[2] < 0.0 { 0.5 } else { 1.0 };
    let diff = (target - yaw + 180.0).rem_euclid(360.0) - 180.0;
    (
        input[0] * strafe,
        input[2] * forward * backward,
        yaw + diff * blend,
    )
}

fn released_in_flight(mob: Entity<'_>) -> bool {
    mob.view().is_some_and(|view| !view.on_ground) && crate::flight::released_active(mob.id())
}

pub fn follow(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(mobs), Some(ai), Some(entities), Some(state)) =
        (MOBS.get(), MOB_AI.get(), ENTITIES.get(), tamed(mob))
    else {
        return false;
    };
    if mobs.kind(mob) == Some("saintsdragons:nulljaw") {
        return crate::nulljaw_pack::follow_owner(phase, world, mob, state.owner);
    }
    if let Some(kind) = mobs.kind(mob)
        && air_follow::supported(kind)
    {
        if phase == goal_phase::STOP {
            ai.stop(mob);
            return air_follow::follow(phase, world, mob, -1, kind);
        }
        if released_in_flight(mob) || state.order != Order::Follow {
            return false;
        }
        let Some(owner_id) = mobs.by_uuid(world, &state.owner) else {
            return false;
        };
        return air_follow::follow(phase, world, mob, owner_id, kind);
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    if released_in_flight(mob) {
        return false;
    }
    if mobs.kind(mob) == Some(crate::ivy::KIND) && crate::ivy::underwater(world, mob) {
        return false;
    }
    let ground_dragon = matches!(
        mobs.kind(mob),
        Some("saintsdragons:varasuchus" | "saintsdragons:stegonaut" | "saintsdragons:atroxiia")
    );
    if ground_dragon
        && (crate::breed::in_love(mob)
            || mob.vehicle().is_some()
            || mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
            || ai.target(mob).is_some())
    {
        return false;
    }
    // `DragonFollowOwnerBehaviour` excludes sleep-locked dragons.
    if crate::roost::sleep_clip(mob.id()).is_some() {
        return false;
    }
    let Some(at) = mob.view().map(|view| view.position) else {
        return false;
    };
    let Some(owner_id) = mobs
        .by_uuid(world, &state.owner)
        .filter(|_| state.order == Order::Follow)
    else {
        return false;
    };
    if ground_dragon {
        return ground_follow::follow(phase, world, mob, owner_id);
    }
    let Some(owner) = entities
        .with_entity(world, owner_id, |e| e.view().map(|v| v.position))
        .flatten()
    else {
        return false;
    };
    let distance = at
        .iter()
        .zip(owner)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>();
    let (start, stop, speed) = (6.0, 3.0, 1.0);
    match phase {
        goal_phase::CAN_START => distance > start * start,
        goal_phase::CONTINUE => distance > stop * stop,
        goal_phase::START | goal_phase::TICK => {
            if phase == goal_phase::START || tick_count().is_multiple_of(10) {
                ai.walk_to(mob, owner, speed);
            }
            false
        }
        _ => false,
    }
}

fn ground_follow_tuning(
    baby: bool,
    distance_squared: f64,
    flying_species: bool,
) -> (f64, f64, f64) {
    let (base, max): (f64, f64) = if distance_squared > 100.0 {
        (1.1, 1.6)
    } else {
        (0.7, 1.0)
    };
    (
        if baby { 10.0 } else { 20.0 },
        8.0,
        if flying_species {
            (base * (1.0 + distance_squared.sqrt() / 50.0)).min(max)
        } else {
            base
        },
    )
}

#[test]
fn sylvestria_mount_limits_and_neutral_seats() {
    let profile = mount_profile("saintsdragons:sylvestria").unwrap();
    assert_eq!(
        profile,
        MountProfile {
            saddle: true,
            seats: 1,
            flying: true
        }
    );
    let mut state = Tamed {
        owner: [1; 16],
        order: Order::Follow,
        saddle: false,
        chest: false,
        regrowth: 0,
        happiness: 100,
        plucked: false,
    };
    assert!(!profile.owner_can_mount(state, false));
    state.saddle = true;
    assert!(!profile.owner_can_mount(state, true));
    assert!(profile.owner_can_mount(state, false));
    state.happiness = 30;
    assert!(!profile.owner_can_mount(state, false));
    state.happiness = 31;
    assert!(profile.owner_can_mount(state, false));
    assert!(profile.guest_seat(0, false).is_err());
    assert!(profile.guest_seat(1, true).is_err());
    for (female, y, z) in [(true, 2.8375, 1.6875), (false, 2.08125, 1.31625)] {
        let seat = sylvestria_seat(female);
        assert!((seat[1] - y).abs() < 1e-8);
        assert!((seat[2] - z).abs() < 1e-8);
    }
}
