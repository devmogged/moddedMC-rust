//! Sylvestria 1.0.0c adult food interactions and renewable parts.
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    effects::{SOUND_NEUTRAL, SOUND_PLAYERS},
    entities::{ENTITY_ALIVE, ENTITY_FLYING, ENTITY_ITEM, Entity},
    interaction::{UseMob, UseResult},
    mob_ai::goal_phase,
    mobs::PLAYER_INPUT_SNEAK,
    tick_count,
};
use serde::{Deserialize, Serialize};

use super::{HEARTY_MEAL, Order, grooming};
use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, STACKS, TAGS, flight};

pub(crate) const KIND: &str = "saintsdragons:sylvestria";
pub(crate) const ADULT_EAT_TICKS: u64 = 28;
const FOOD: &str = "saintsdragons:foods/sylvestria";
const PARTS: &str = "saintsdragons:sylvestria_parts";
const TRUST: &str = "saintsdragons:sylvestria_trust";

const REGROW: i32 = 6000;
const OBSERVE: i64 = 5;
const CALM: i64 = 100;
const WINDOW: i64 = 600;
const INTERVAL: i64 = 40;
const MEMORY: i64 = 2400;
const RETRY: i64 = 200;
const NOTICE_SQ: f64 = 256.0;

type Uuid = [u8; 16];
type Point = [f64; 3];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Parts {
    #[serde(rename = "SylvestriaHornRegrowthTicks")]
    horns: i32,
    #[serde(rename = "SylvestriaMossRegrowthTicks")]
    moss: i32,
}

impl Parts {
    fn normalized(mut self) -> Self {
        self.horns = self.horns.clamp(0, REGROW);
        self.moss = self.moss.clamp(0, REGROW);
        self
    }

    fn load(mob: Entity<'_>) -> Option<Self> {
        match mob.data(PARTS) {
            None => Some(Self::default()),
            Some(bytes) => fastnbt::from_bytes::<Self>(&bytes)
                .ok()
                .map(Self::normalized),
        }
    }

    fn save(self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|bytes| mob.set_data(PARTS, &bytes))
    }

    fn advance(&mut self) -> bool {
        let changed = self.horns == 1 || self.moss == 1;
        self.horns = (self.horns - 1).max(0);
        self.moss = (self.moss - 1).max(0);
        changed
    }

    fn take(&mut self, part: Part) -> bool {
        let timer = match part {
            Part::Horns => &mut self.horns,
            Part::Moss => &mut self.moss,
        };
        if *timer != 0 {
            return false;
        }
        *timer = REGROW;
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Horns,
    Moss,
}

impl Part {
    fn tool(item: &str) -> Option<Self> {
        if TAGS.get()?.contains("item", "minecraft:axes", item)
            || matches!(
                item,
                "minecraft:wooden_axe"
                    | "minecraft:stone_axe"
                    | "minecraft:iron_axe"
                    | "minecraft:golden_axe"
                    | "minecraft:diamond_axe"
                    | "minecraft:netherite_axe"
                    | "saintsdragons:worldroot_axe"
            )
        {
            Some(Self::Horns)
        } else if item == "minecraft:shears" {
            Some(Self::Moss)
        } else {
            None
        }
    }

    fn reward(self, female: bool) -> (&'static str, i32, &'static str) {
        match self {
            Self::Horns => (
                "saintsdragons:sylvestria_horn",
                2,
                "minecraft:item.axe.strip",
            ),
            Self::Moss => (
                "saintsdragons:sylvestria_moss",
                if female { 10 } else { 6 },
                "minecraft:entity.sheep.shear",
            ),
        }
    }
}

pub(crate) fn regrowth(mob: Entity<'_>) -> Option<(i32, i32)> {
    let parts = Parts::load(mob)?;
    let percent = |remaining| (REGROW - remaining) * 100 / REGROW;
    Some((percent(parts.horns), percent(parts.moss)))
}

pub(crate) fn grown(mob: Entity<'_>) -> Option<(bool, bool)> {
    let parts = Parts::load(mob)?;
    Some((parts.horns == 0, parts.moss == 0))
}

fn refresh(world: World<'_>, mob: Entity<'_>) {
    crate::visuals::invalidate_appearance(mob.id());
    crate::codex::track(world, mob, true);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Trust {
    #[serde(
        rename = "SylvestriaTrustPlayer",
        skip_serializing_if = "Option::is_none"
    )]
    player: Option<[i32; 4]>,
    #[serde(rename = "SylvestriaLastFeedAt")]
    last_feed: i64,
    #[serde(rename = "SylvestriaNextTameAt")]
    retry: i64,
}

fn uuid_words(uuid: Uuid) -> [i32; 4] {
    std::array::from_fn(|i| {
        let n = i * 4;
        i32::from_be_bytes([uuid[n], uuid[n + 1], uuid[n + 2], uuid[n + 3]])
    })
}

fn words_uuid(words: [i32; 4]) -> Uuid {
    std::array::from_fn(|i| words[i / 4].to_be_bytes()[i % 4])
}

impl Trust {
    fn load(mob: Entity<'_>, now: i64) -> Option<Self> {
        let mut saved = match mob.data(TRUST) {
            None => Self::default(),
            Some(bytes) => fastnbt::from_bytes::<Self>(&bytes).ok()?,
        };
        saved.retry = saved.retry.min(now.saturating_add(RETRY));
        saved.last_feed = saved.last_feed.min(now);
        if !saved.recent(now) {
            saved.player = None;
        }
        Some(saved)
    }

    fn save(self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|bytes| mob.set_data(TRUST, &bytes))
    }

    fn recent(self, now: i64) -> bool {
        self.player.is_some() && now.saturating_sub(self.last_feed) < MEMORY
    }

    fn allows(self, uuid: Uuid, now: i64) -> bool {
        !self.recent(now) || self.player == Some(uuid_words(uuid))
    }

    fn ready(self, uuid: Uuid, now: i64) -> bool {
        self.allows(uuid, now)
            && (self.player != Some(uuid_words(uuid))
                || now.saturating_sub(self.last_feed) >= INTERVAL)
    }
}

#[derive(Default)]
struct Session {
    player: Option<Uuid>,
    calm: i64,
    deadline: i64,
    next_observation: i64,
    next_move: i64,
    next_scare: i64,
    scares: u8,
    retreat: Option<(Point, i64)>,
    thrown: Option<(i32, Uuid)>,
}

impl Session {
    fn begin(&mut self, player: Uuid, now: i64) {
        if self.player != Some(player) {
            self.player = Some(player);
            self.deadline = 0;
            self.scares = 0;
            self.calm = 0;
        }
        if self.deadline == 0 {
            self.deadline = now + WINDOW;
        }
    }

    fn observe(&mut self, player: Uuid, now: i64) -> bool {
        self.begin(player, now);
        let was_ready = self.calm >= CALM;
        self.calm = (self.calm + OBSERVE).min(CALM);
        !was_ready && self.calm == CALM
    }

    fn accepting(&self, player: Uuid, now: i64) -> bool {
        self.player == Some(player)
            && self.calm >= CALM
            && now < self.deadline
            && self.retreat.is_none()
    }

    fn interrupt(&mut self) {
        self.calm = 0;
        self.thrown = None;
    }

    fn retreat_from(&mut self, mob: Entity<'_>, at: Point, now: i64) {
        self.interrupt();
        self.retreat = Some((at, now + RETRY));
        self.next_move = 0;
        crate::roost::wake(mob, true, RETRY as u64);
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
    }

    fn abandon(&mut self, mob: Entity<'_>, at: Point, now: i64) {
        self.player = None;
        self.deadline = 0;
        self.scares = 0;
        let saved = Trust {
            retry: now + RETRY,
            ..Trust::default()
        };
        if !saved.save(mob) {
            moddedmc_api::warn("Sylvestria retry state could not be saved");
        }
        self.retreat_from(mob, at, now);
    }

    fn spook(&mut self, mob: Entity<'_>, player: Uuid, at: Point, now: i64) {
        if self.retreat.is_some() || now < self.next_scare {
            return;
        }
        self.next_scare = now + 60;
        if self.player == Some(player) {
            self.scares = self.scares.saturating_add(1);
            if self.scares >= 3 {
                self.abandon(mob, at, now);
                return;
            }
        }
        self.retreat_from(mob, at, now);
    }
}

// Separate actor reservations keep a re-entering drop callback from
// harvesting or ticking the same part while publication is in progress.
type Entry = (Uuid, Arc<Mutex<Session>>);
static SESSIONS: LazyLock<Mutex<HashMap<i32, Entry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn session(mob: Entity<'_>) -> Option<Arc<Mutex<Session>>> {
    let uuid = MOBS.get()?.uuid(mob)?;
    let mut all = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = all
        .entry(mob.id())
        .or_insert_with(|| (uuid, Arc::default()));
    if entry.0 != uuid {
        *entry = (uuid, Arc::default());
    }
    Some(Arc::clone(&entry.1))
}

pub(crate) fn forget(id: i32) {
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

pub(crate) fn sweep() {
    SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|id, (_, session)| Arc::strong_count(session) > 1 || crate::ai::seen(*id));
}

fn alive(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && MOBS
            .get()
            .and_then(|m| m.health(mob))
            .is_some_and(|(hp, _)| hp > 0.0)
}

fn unmounted(mob: Entity<'_>) -> bool {
    mob.vehicle().is_none() && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
}

fn aerial(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_FLYING != 0
        || flight::active(mob.id())
        || crate::rider_flight::airborne(mob.id(), tick_count())
}

fn busy(mob: Entity<'_>) -> bool {
    crate::combat::recovery_ability_active(mob)
}

fn calm(player: Entity<'_>) -> bool {
    player.flags() & ENTITY_ALIVE != 0
        && player.vehicle().is_none()
        && MOBS.get().is_some_and(|m| {
            matches!(m.game_mode(player), Some(0..=2))
                && m.player_input(player)
                    .is_some_and(|keys| keys & PLAYER_INPUT_SNEAK != 0)
        })
        && player.player_activity().is_some_and(|a| !a.sprinting)
        && player.view().is_some_and(|v| calm_speed(v.motion))
}

fn calm_speed(motion: Point) -> bool {
    motion[0] * motion[0] + motion[2] * motion[2] <= 0.0121
}

fn distance_sq(a: Point, b: Point) -> f64 {
    flight::length_squared(flight::offset(a, b))
}

fn food(id: &str) -> bool {
    TAGS.get()
        .is_some_and(|tags| tags.contains("item", FOOD, id))
}

fn held_food(player: Entity<'_>) -> bool {
    player
        .player_selected_slot()
        .and_then(|slot| player.player_inventory_item(slot))
        .is_some_and(|id| food(&id))
        || player.player_inventory_item(40).is_some_and(|id| food(&id))
}

fn stack_id(bytes: &[u8]) -> Option<String> {
    match fastnbt::from_bytes::<HashMap<String, Value>>(bytes)
        .ok()?
        .remove("id")?
    {
        Value::String(id) => Some(id),
        _ => None,
    }
}

fn approach(mob: Entity<'_>) -> Option<f64> {
    let body = mob.body()?;
    Some((body.max[0] - body.min[0]) * 0.5 + 2.0)
}

fn visible(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) -> bool {
    crate::senses::visible(world, mob, player)
        || (MOBS.get().and_then(|m| m.game_mode(player)) == Some(1)
            && crate::senses::sylvestria_creative_visible(world, mob, player))
}

pub(crate) fn lifecycle(world: World<'_>, mob: Entity<'_>) {
    if !alive(mob) || mob.data(PARTS).is_none() {
        return;
    }
    let Some(slot) = session(mob) else { return };
    let Ok(_guard) = slot.try_lock() else { return };
    let Some(mut parts) = Parts::load(mob) else {
        return;
    };
    if parts == Parts::default() {
        return;
    }
    let changed = parts.advance();
    if parts.save(mob) && changed {
        refresh(world, mob);
    }
}

fn harvest(click: &mut UseMob<'_>, mob: Entity<'_>, player: Entity<'_>, part: Part) -> UseResult {
    if !super::is_owner(mob, player)
        || crate::eggs::is_juvenile(mob)
        || !unmounted(mob)
        || busy(mob)
    {
        return UseResult::Consume;
    }
    let (Some(before), Some(view), Some(original), Some(stacks)) = (
        Parts::load(mob),
        mob.view(),
        click.stack.read(),
        STACKS.get(),
    ) else {
        return UseResult::Fail;
    };
    let mut after = before;
    if !after.take(part) {
        return UseResult::Consume;
    }
    let female = match part {
        Part::Horns => false,
        Part::Moss => {
            let Some(female) = crate::appearance::Appearance::gender(mob) else {
                return UseResult::Fail;
            };
            female
        }
    };
    let (id, count, sound) = part.reward(female);
    let Ok(reward) = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.to_owned())),
        ("count", Value::Int(count)),
    ])) else {
        return UseResult::Fail;
    };
    if stacks
        .info(&reward)
        .is_none_or(|info| info.count != count as u32 || info.max_count < count as u32)
        || !alive(mob)
        || !super::is_owner(mob, player)
        || Parts::load(mob) != Some(before)
        || click.stack.read().as_deref() != Some(original.as_slice())
        || !after.save(mob)
    {
        return UseResult::Fail;
    }
    if !click.creative && !super::wear_tool(click, &original) {
        if Parts::load(mob) == Some(after) {
            before.save(mob);
        }
        return UseResult::Fail;
    }
    let hand = grooming::hand_witness(&click.stack);
    let drops = grooming::drop_at(click.world, view.position, &[reward]);
    if drops == grooming::Drops::RolledBack {
        let same = Parts::load(mob) == Some(after)
            && (click.creative
                || hand.as_ref().is_some_and(|expected| {
                    grooming::hand_witness(&click.stack).as_ref() == Some(expected)
                }));
        if same && (click.creative || click.stack.write(&original)) && before.save(mob) {
            return UseResult::Fail;
        }
        moddedmc_api::warn("Sylvestria harvest refund lost its exact preimage");
    } else if drops == grooming::Drops::Partial {
        moddedmc_api::warn("Sylvestria harvest publication could not be verified");
    }
    refresh(click.world, mob);
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            click.world,
            view.position.map(|p| p.floor() + 0.5),
            sound,
            SOUND_PLAYERS,
            1.0,
            1.0,
        );
    }
    UseResult::Consume
}

pub(crate) fn play_eating_feedback(world: World<'_>, mob: Entity<'_>) {
    crate::visuals::interaction_eat(world, mob, "sylvestria");
    if cfg!(feature = "original-assets") {
        if let Some(effects) = EFFECTS.get() {
            effects.start_entity_audio(
                world,
                mob.id(),
                "saintsdragons:sylvestria_eat",
                SOUND_NEUTRAL,
                1.0,
                1.0,
                30,
                false,
            );
        }
    } else {
        crate::audio::play(world, mob, "entity.generic.eat", 0.9, 0.8);
    }
}

fn accepts_roll(roll: f64, percent: f64) -> bool {
    roll < percent.clamp(0.0, 100.0) / 100.0
}

fn accept(
    world: World<'_>,
    mob: Entity<'_>,
    uuid: Uuid,
    item: &str,
    session: &mut Session,
    pay: impl FnOnce() -> bool,
) -> bool {
    let Some(now) = world.game_time() else {
        return false;
    };
    let Some(before) = Trust::load(mob, now) else {
        return false;
    };
    if !session.accepting(uuid, now)
        || !before.ready(uuid, now)
        || now < before.retry
        || !alive(mob)
        || !unmounted(mob)
        || aerial(mob)
        || busy(mob)
        || crate::eggs::is_juvenile(mob)
        || crate::roost::sleep_clip(mob.id()).is_some()
        || super::is_tamed(mob)
    {
        return false;
    }
    let hearty = item == HEARTY_MEAL;
    let chance = if hearty {
        crate::dragon_config::food_chance(KIND, "hearty", 33.3333)
    } else {
        crate::dragon_config::food_chance(KIND, "base", 20.0)
    };
    let Some(roll) = world.random_double() else {
        return false;
    };
    let saved = Trust {
        player: Some(uuid_words(uuid)),
        last_feed: now,
        retry: before.retry,
    };
    if !saved.save(mob) {
        return false;
    }
    if !pay() {
        if Trust::load(mob, now) == Some(saved) {
            before.save(mob);
        }
        return false;
    }
    session.deadline = now + WINDOW;
    crate::spawners::keep_from_despawning(mob);
    crate::hunger::feed(mob, hearty);
    if crate::baby::start_eating(mob, ADULT_EAT_TICKS) {
        play_eating_feedback(world, mob);
    }
    let won = accepts_roll(roll, chance)
        && super::with_attachment_lock(|| {
            !super::is_tamed(mob)
                && alive(mob)
                && super::tame_with_order(world, mob, uuid, Order::Follow)
        });
    super::feed_particles(world, mob, won);
    if won {
        crate::advancements::award_uuid(world, uuid, "encounter_dragon", "encounter_dragon");
        mob.set_data(TRUST, &[]);
        *session = Session::default();
        crate::visuals::invalidate_appearance(mob.id());
    }
    true
}

pub(crate) fn interact(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let mob = click.mob?;
    let player = click.player?;
    let mobs = MOBS.get()?;
    if mobs.kind(mob) != Some(KIND) {
        return None;
    }
    let part = Part::tool(item);
    if part.is_none() && (!food(item) || super::is_tamed(mob) || crate::eggs::is_juvenile(mob)) {
        return None;
    }
    let Some(uuid) = mobs.uuid(player) else {
        return Some(UseResult::Fail);
    };
    if !alive(mob) || !matches!(mobs.game_mode(player), Some(0..=2)) {
        return Some(if part.is_some() {
            UseResult::Pass
        } else {
            UseResult::Consume
        });
    }
    let Some(slot) = session(mob) else {
        return Some(UseResult::Fail);
    };
    let Ok(mut s) = slot.try_lock() else {
        return Some(UseResult::Consume);
    };
    let Some(now) = click.world.game_time() else {
        return Some(UseResult::Fail);
    };
    let Some(at) = player.view().map(|v| v.position) else {
        return Some(UseResult::Fail);
    };
    if let Some(part) = part {
        if !super::is_tamed(mob) {
            s.spook(mob, uuid, at, now);
            return Some(UseResult::Consume);
        }
        return Some(harvest(click, mob, player, part));
    }
    let Some(saved) = Trust::load(mob, now) else {
        return Some(UseResult::Fail);
    };
    if aerial(mob)
        || !unmounted(mob)
        || busy(mob)
        || crate::roost::sleep_clip(mob.id()).is_some()
        || now < saved.retry
        || s.retreat.is_some()
    {
        return Some(UseResult::Consume);
    }
    if !calm(player) {
        s.spook(mob, uuid, at, now);
        return Some(UseResult::Consume);
    }
    let Some(origin) = mob.view().map(|v| v.position) else {
        return Some(UseResult::Fail);
    };
    let d2 = distance_sq(origin, at);
    if !saved.allows(uuid, now) || d2 > NOTICE_SQ || !visible(click.world, mob, player) {
        return Some(UseResult::Consume);
    }
    if s.player != Some(uuid) || s.calm < CALM {
        s.begin(uuid, now);
        return Some(UseResult::Consume);
    }
    if now >= s.deadline {
        s.abandon(mob, at, now);
        return Some(UseResult::Consume);
    }
    if approach(mob).is_none_or(|reach| d2 > (reach + 1.0).powi(2)) {
        return Some(UseResult::Consume);
    }
    let Some(original) = click.stack.read() else {
        return Some(UseResult::Fail);
    };
    let world = click.world;
    accept(world, mob, uuid, item, &mut s, || {
        let count = click.stack.count();
        if count == 0
            || click.stack.read().as_deref() != Some(original.as_slice())
            || stack_id(&original).as_deref() != Some(item)
        {
            return false;
        }
        if !click.creative {
            click.stack.shrink(1);
            return click.stack.count() == count - 1;
        }
        true
    });
    Some(UseResult::Consume)
}

struct Offering {
    uuid: Uuid,
    position: Point,
    dropped: Option<(i32, Uuid)>,
}

fn dropped(world: World<'_>, mob: Entity<'_>, owner: Uuid) -> Option<(i32, Uuid)> {
    let entities = ENTITIES.get()?;
    let stacks = STACKS.get()?;
    let mobs = MOBS.get()?;
    let body = mob.body()?;
    let at = mob.view()?.position;
    let mut eye = at;
    eye[1] += mob.eye_height()?;
    let min = flight::offset(body.min, [16.0, 4.0, 16.0]);
    let max = flight::add(body.max, [16.0, 4.0, 16.0]);
    let mut nearest = NOTICE_SQ;
    let mut result = None;
    for id in entities.entities_matching(world, min, max, mob.id(), 0) {
        let candidate = entities
            .with_entity(world, id, |e| {
                let view = e.view()?;
                if view.kind & ENTITY_ITEM == 0
                    || e.age()? > 600
                    || stacks.thrower(e) != Some(owner)
                {
                    return None;
                }
                let d2 = distance_sq(at, view.position);
                if d2 >= nearest || !food(&stack_id(&stacks.entity_stack(e)?)?) {
                    return None;
                }
                let mut point = view.position;
                point[1] += e.eye_height().unwrap_or(0.0);
                if world.raycast(eye, point, Some(mob.id()))?.0.is_some() {
                    return None;
                }
                Some((d2, mobs.uuid(e)?))
            })
            .flatten();
        if let Some((d2, uuid)) = candidate {
            nearest = d2;
            result = Some((id, uuid));
        }
    }
    result
}

fn offering(
    world: World<'_>,
    mob: Entity<'_>,
    s: &Session,
    saved: Trust,
    now: i64,
) -> Option<Offering> {
    let entities = ENTITIES.get()?;
    let mobs = MOBS.get()?;
    let at = mob.view()?.position;
    let preferred = s.player.or_else(|| saved.player.map(words_uuid));
    let mut best: Option<(u8, f64, Offering)> = None;
    for id in entities.players(world) {
        let candidate = entities
            .with_entity(world, id, |p| {
                let uuid = mobs.uuid(p)?;
                let position = p.view()?.position;
                let d2 = distance_sq(at, position);
                if d2 > NOTICE_SQ || !calm(p) || !saved.allows(uuid, now) || !visible(world, mob, p)
                {
                    return None;
                }
                let thrown = dropped(world, mob, uuid);
                let held = held_food(p);
                let remembered =
                    saved.player == Some(uuid_words(uuid)) && saved.recent(now) && now < s.deadline;
                if !held && thrown.is_none() && !remembered {
                    return None;
                }
                let rank = if preferred == Some(uuid) {
                    0
                } else if crate::senses::recognizes(mob, p) {
                    1
                } else if thrown.is_some() && d2 < NOTICE_SQ {
                    2
                } else {
                    return None;
                };
                Some((
                    rank,
                    d2,
                    Offering {
                        uuid,
                        position,
                        dropped: thrown,
                    },
                ))
            })
            .flatten();
        if let Some(candidate) = candidate
            && best.as_ref().is_none_or(|old| {
                candidate.0 < old.0 || (candidate.0 == old.0 && candidate.1 < old.1)
            })
        {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, offer)| offer)
}

pub(crate) fn observe(world: World<'_>, mob: Entity<'_>) {
    if super::is_tamed(mob) || crate::eggs::is_juvenile(mob) || !alive(mob) {
        return;
    }
    let (Some(now), Some(slot), Some(ai)) = (world.game_time(), session(mob), MOB_AI.get()) else {
        return;
    };
    let Ok(mut s) = slot.try_lock() else { return };
    if !unmounted(mob) {
        *s = Session::default();
        return;
    }
    if ai.target(mob).is_some() {
        return;
    }
    if let Some((_, until)) = s.retreat {
        if now < until {
            return;
        }
        s.retreat = None;
        ai.stop(mob);
    }
    if now < s.next_observation {
        return;
    }
    s.next_observation = now + OBSERVE;
    if crate::roost::sleep_clip(mob.id()).is_some() {
        return;
    }
    let Some(saved) = Trust::load(mob, now) else {
        return;
    };
    if now < saved.retry || aerial(mob) {
        s.interrupt();
        return;
    }
    let offer = offering(world, mob, &s, saved, now);
    if s.deadline > 0 && now >= s.deadline {
        let at = offer
            .as_ref()
            .map(|o| o.position)
            .or_else(|| mob.view().map(|v| v.position));
        if let Some(at) = at {
            s.abandon(mob, at, now);
        }
        return;
    }
    let Some(offer) = offer else {
        s.interrupt();
        return;
    };
    s.thrown = offer.dropped;
    if s.observe(offer.uuid, now)
        && let (Some(effects), Some(view), Some(height)) =
            (EFFECTS.get(), mob.view(), mob.eye_height())
    {
        let mut at = view.position;
        at[1] += height;
        effects.particles(
            world,
            "minecraft:happy_villager",
            at,
            [0.4, 0.3, 0.4],
            0.0,
            5,
        );
    }
}

pub(crate) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(slot), Some(ai), Some(mobs), Some(entities), Some(now)) = (
        session(mob),
        MOB_AI.get(),
        MOBS.get(),
        ENTITIES.get(),
        world.game_time(),
    ) else {
        return false;
    };
    let Ok(mut s) = slot.try_lock() else {
        return false;
    };
    let active = !super::is_tamed(mob)
        && alive(mob)
        && unmounted(mob)
        && ai.target(mob).is_none()
        && (s.retreat.is_some() || s.player.is_some());
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return active;
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    if !active || phase != goal_phase::TICK {
        return false;
    }
    let Some(at) = mob.view().map(|v| v.position) else {
        return false;
    };
    if let Some((threat, until)) = s.retreat {
        if now >= until || aerial(mob) || now < s.next_move || ai.navigating(mob) {
            return false;
        }
        s.next_move = now + 20;
        for _ in 0..4 {
            if let Some(target) = ai.random_ground_away(mob, 18, 7, threat)
                && distance_sq(target, threat) > distance_sq(at, threat)
                && ai.walk_to(mob, target, 0.35 / 0.11)
            {
                break;
            }
        }
        return false;
    }
    let Some(uuid) = s.player else { return false };
    let Some(id) = mobs.by_uuid(world, &uuid) else {
        ai.stop(mob);
        return false;
    };
    let player = entities
        .with_entity(world, id, |p| {
            let pos = p.view()?.position;
            let saved = Trust::load(mob, now)?;
            (mobs.uuid(p) == Some(uuid)
                && calm(p)
                && visible(world, mob, p)
                && distance_sq(at, pos) <= NOTICE_SQ
                && (held_food(p)
                    || s.thrown.is_some()
                    || (saved.player == Some(uuid_words(uuid))
                        && saved.recent(now)
                        && now < s.deadline)))
                .then_some(pos)
        })
        .flatten();
    let Some(player) = player else {
        ai.stop(mob);
        return false;
    };
    let mut target = player;
    let mut reach = approach(mob).unwrap_or(2.0);
    if s.accepting(uuid, now)
        && let Some((item_id, expected_uuid)) = s.thrown
        && let Some(stacks) = STACKS.get()
    {
        let handled = entities
            .with_entity(world, item_id, |item| {
                let view = item.view()?;
                if view.kind & ENTITY_ITEM == 0
                    || item.age()? > 600
                    || mobs.uuid(item) != Some(expected_uuid)
                    || stacks.thrower(item) != Some(uuid)
                    || distance_sq(at, view.position) >= NOTICE_SQ
                {
                    return None;
                }
                let mut eye = at;
                eye[1] += mob.eye_height()?;
                let mut point = view.position;
                point[1] += item.eye_height().unwrap_or(0.0);
                if world.raycast(eye, point, Some(mob.id()))?.0.is_some() {
                    return None;
                }
                let original = stacks.entity_stack(item)?;
                let item_name = stack_id(&original)?;
                if !food(&item_name) {
                    return None;
                }
                target = view.position;
                reach = 2.0;
                if distance_sq(at, target) <= 4.0 {
                    ai.stop(mob);
                    accept(world, mob, uuid, &item_name, &mut s, || {
                        mobs.uuid(item) == Some(expected_uuid)
                            && stacks.thrower(item) == Some(uuid)
                            && stacks.take_one(item, &original).is_some()
                    });
                    return Some(true);
                }
                Some(false)
            })
            .flatten();
        if handled == Some(true) {
            return false;
        }
        if handled.is_none() {
            s.thrown = None;
        }
    }
    ai.look_at(mob, target);
    if s.calm < CALM || distance_sq(at, target) <= reach * reach {
        ai.stop(mob);
    } else if now >= s.next_move {
        s.next_move = now + 20;
        ai.walk_to(mob, target, 1.0);
    }
    false
}

pub(crate) fn hurt(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(mobs), Some(now), Some(slot)) = (
        MOB_AI.get(),
        ENTITIES.get(),
        MOBS.get(),
        world.game_time(),
        session(mob),
    ) else {
        return;
    };
    if super::is_tamed(mob) || ai.target(mob).is_some() || !alive(mob) {
        return;
    }
    let Ok(mut s) = slot.try_lock() else { return };
    let Some(mut saved) = Trust::load(mob, now) else {
        return;
    };
    let attacker = ai.damage_source().and_then(|(causing, _)| {
        entities
            .with_entity(world, causing, |e| {
                Some((mobs.uuid(e)?, e.view()?.position))
            })
            .flatten()
    });
    let Some(view) = mob.view() else { return };
    let threat = if let Some((uuid, position)) = attacker {
        if s.player == Some(uuid) || saved.player == Some(uuid_words(uuid)) {
            saved.player = None;
            saved.last_feed = 0;
            s.player = None;
        }
        position
    } else {
        let yaw = f64::from(view.yaw).to_radians();
        flight::add(view.position, [yaw.sin(), 0.0, -yaw.cos()])
    };
    saved.retry = now + RETRY;
    if !saved.save(mob) {
        moddedmc_api::warn("Sylvestria damage retry could not be saved");
    }
    s.retreat_from(mob, threat, now);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_horns_and_moss_require_six_thousand_loaded_ticks() {
        let mut p = Parts::default();
        assert!(p.take(Part::Horns));
        assert!(!p.take(Part::Horns));
        for _ in 0..100 {
            assert!(!p.advance());
        }
        assert!(p.take(Part::Moss));
        let bytes = fastnbt::to_bytes(&p).unwrap();
        let mut p: Parts = fastnbt::from_bytes(&bytes).unwrap();
        for _ in 0..5899 {
            assert!(!p.advance());
        }
        assert_eq!((p.horns, p.moss), (1, 101));
        assert!(p.advance());
        assert_eq!((p.horns, p.moss), (0, 100));
        assert!(p.take(Part::Horns));
        assert!(!p.take(Part::Moss));
        for _ in 0..99 {
            assert!(!p.advance());
        }
        assert!(p.advance());
        assert_eq!((p.horns, p.moss), (5900, 0));
    }

    #[test]
    fn regrowth_load_clamps_and_yields_match_sex() {
        assert_eq!(
            Parts {
                horns: -4,
                moss: 9900
            }
            .normalized(),
            Parts {
                horns: 0,
                moss: 6000
            },
        );
        assert_eq!(Part::Horns.reward(false).1, 2);
        assert_eq!(Part::Horns.reward(true).1, 2);
        assert_eq!(Part::Moss.reward(false).1, 6);
        assert_eq!(Part::Moss.reward(true).1, 10);
    }

    #[test]
    fn observation_cannot_be_replaced_by_repeated_clicks() {
        let mut s = Session::default();
        let player = [7; 16];
        for now in 0..100 {
            s.begin(player, now);
        }
        assert_eq!(s.calm, 0);
        for i in 0..19 {
            assert!(!s.observe(player, i * 5));
        }
        assert!(!s.accepting(player, 90));
        assert!(s.observe(player, 95));
        assert!(s.accepting(player, 95));
        assert!(!s.accepting([8; 16], 95));
        assert!(!s.accepting(player, 600));
        s.interrupt();
        assert_eq!(s.calm, 0);
    }

    #[test]
    fn trust_survives_nbt_and_expires_at_the_release_boundary() {
        let uuid = std::array::from_fn(|i| (i * 17) as u8);
        let saved = Trust {
            player: Some(uuid_words(uuid)),
            last_feed: 100,
            retry: 0,
        };
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        let saved: Trust = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(words_uuid(saved.player.unwrap()), uuid);
        assert!(!saved.ready(uuid, 139));
        assert!(saved.ready(uuid, 140));
        assert!(!saved.allows([99; 16], 2499));
        assert!(saved.allows([99; 16], 2500));
    }

    #[test]
    fn calm_motion_and_configured_chance_boundaries() {
        assert!(calm_speed([0.11, 3.0, 0.0]));
        assert!(!calm_speed([0.11001, 0.0, 0.0]));
        assert!(!accepts_roll(0.0, 0.0));
        assert!(accepts_roll(0.19999, 20.0));
        assert!(!accepts_roll(0.2, 20.0));
        assert!(accepts_roll(0.333332, 33.3333));
        assert!(!accepts_roll(0.333334, 33.3333));
        assert!(accepts_roll(0.9999999, 100.0));
    }
}
