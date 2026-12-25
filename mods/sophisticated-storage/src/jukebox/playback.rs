//! Live transport for placed jukeboxes only. Sessions own one invisible
//! position emitter; neither an entity ID nor a playing flag is persisted.
use super::{Anchor, NEXT, PLAY, PREV, Repeat, STOP, State, Tier, song, song::Song};
use crate::{
    double_chests::Container, filters, pages::control_stack, stack_upgrades, upgrade_menu,
};
use moddedmc_api::{Pos, abi::ItemDisplay, content::World, effects, stacks};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Playback belongs to the loaded physical speaker, not the menu that requested it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Speaker {
    position: Pos,
    incarnation: u64,
    partner: u64,
    group: Option<u64>,
    index: u8,
    tier: Tier,
}

impl Speaker {
    fn at(container: &Container, anchor: Anchor) -> Self {
        Self {
            position: container.position,
            incarnation: container.snapshot.incarnation,
            partner: container
                .other
                .as_ref()
                .map_or(0, |(_, side)| side.incarnation),
            group: container.shared_bank_id(),
            index: anchor.index,
            tier: anchor.tier,
        }
    }

    fn key(self, world: World<'_>) -> Key {
        (world.id(), self.position, self.index)
    }

    fn load(self, world: World<'_>) -> Option<State> {
        let container = Container::load(world, self.position)?;
        if self.position != container.position
            || self.incarnation != container.snapshot.incarnation
            || self.partner
                != container
                    .other
                    .as_ref()
                    .map_or(0, |(_, side)| side.incarnation)
            || self.group != container.shared_bank_id()
            || container
                .shared_bank()
                .is_some_and(|bank| !bank.is_primary())
        {
            return None;
        }
        // An ordinary primary owns its own upgrades; a linked primary owns a
        // group archive. Never look for a second copy in the physical shell.
        let data = fastnbt::from_bytes(container.data()).ok()?;
        let slots = stack_upgrades::read_slots(
            &data,
            crate::upgrade_slots::count(container.storage, &data),
        )?;
        let item = slots.get(usize::from(self.index))?.as_ref()?;
        if Tier::of(filters::item_id(item)?) != Some(self.tier) {
            return None;
        }
        State::read(item, self.tier)
    }
}

impl Anchor {
    fn with_speaker<R>(
        self,
        world: World<'_>,
        visit: impl for<'a> FnOnce(World<'a>, Speaker) -> Option<R>,
    ) -> Option<R> {
        let clicked = Container::load(world, self.view.position)?;
        let source = Speaker::at(&clicked, self);
        if source.position != self.view.position
            || source.incarnation != self.view.incarnation
            || source.partner != self.view.partner
        {
            return None;
        }
        let Some(bank) = clicked.shared_bank() else {
            return visit(world, source);
        };
        if bank.is_primary() {
            return visit(world, source);
        }

        // A secondary controls the group's registered loaded primary, not a
        // local block at equal coordinates and never a replacement speaker.
        let (dimension, pos) = bank.primary_address()?;
        let group = bank.id();
        let resolve = move |primary_world: World<'_>| {
            let primary = Container::load(primary_world, pos)?;
            let real = primary.shared_bank()?;
            if primary.position != pos || real.id() != group || !real.is_primary() {
                return None;
            }
            visit(primary_world, Speaker::at(&primary, self))
        };
        if world.dimension_id() == Some(dimension) {
            resolve(world)
        } else {
            moddedmc_api::content::loaded_worlds::require()
                .ok()?
                .with_world(dimension, resolve)
                .flatten()
        }
    }
}

#[derive(Default)]
struct Queue {
    active: Option<usize>,
    pending: VecDeque<usize>,
    history: VecDeque<usize>,
}

impl Queue {
    fn refill(
        &mut self,
        state: &State,
        capacity: usize,
        exclude_active: bool,
        mut random: impl FnMut(usize) -> usize,
    ) {
        self.pending = (0..capacity)
            .filter(|&i| {
                (!exclude_active || self.active != Some(i))
                    && state.discs[i].as_ref().and_then(song).is_some()
            })
            .collect();
        if state.shuffle {
            for i in (1..self.pending.len()).rev() {
                self.pending.swap(i, random(i + 1));
            }
        }
    }

    fn forward(
        &mut self,
        state: &State,
        capacity: usize,
        manual: bool,
        random: impl FnMut(usize) -> usize,
    ) -> Option<usize> {
        if !manual && state.repeat == Repeat::One {
            return self.active;
        }
        if self.pending.is_empty() && (manual || state.repeat == Repeat::All) {
            self.refill(state, capacity, false, random);
        }
        let index = self.pending.pop_front()?;
        if let Some(old) = self.active.replace(index) {
            self.history.push_back(old);
            if self.history.len() > capacity {
                self.history.pop_front();
            }
        }
        Some(index)
    }

    fn back(&mut self) -> Option<usize> {
        let active = self.active?;
        let previous = self.history.pop_back()?;
        self.pending.push_front(active);
        self.active = Some(previous);
        Some(previous)
    }

    fn update(
        &mut self,
        current: &State,
        new: &State,
        capacity: usize,
        random: impl FnMut(usize) -> usize,
    ) -> bool {
        let Some(active) = self.active else {
            return false;
        };
        if current.discs[active] != new.discs[active] {
            return false;
        }
        if current.discs != new.discs {
            // Incremental disc edits retain the unplayed queue and history.
            // Rebuilding here would replay consumed tracks when Repeat is off.
            self.history.retain(|&i| current.discs[i] == new.discs[i]);
            self.pending.retain(|&i| current.discs[i] == new.discs[i]);
            self.pending.extend((0..capacity).filter(|&i| {
                current.discs[i] != new.discs[i] && new.discs[i].as_ref().and_then(song).is_some()
            }));
        }
        if current.shuffle != new.shuffle {
            self.refill(new, capacity, true, random);
        }
        true
    }
}

type Key = (usize, Pos, u8);
static LIVE: LazyLock<Mutex<HashMap<Key, Session>>> = LazyLock::new(Mutex::default);
static ACTIVE: AtomicBool = AtomicBool::new(false);

struct Session {
    anchor: Speaker,
    queue: Queue,
    state: State,
    emitter: i32,
    track: Song,
    until: u64,
    check_at: u64,
}

fn now(world: World<'_>) -> Option<u64> {
    u64::try_from(world.game_time()?).ok()
}

fn random(world: World<'_>) -> impl FnMut(usize) -> usize + '_ {
    move |limit| world.random_int(limit as i32).unwrap_or(0) as usize
}

fn start(world: World<'_>, emitter: i32, track: &Song) -> bool {
    effects::require().is_ok_and(|api| {
        api.start_entity_audio(
            world,
            emitter,
            &track.sound,
            effects::SOUND_RECORDS,
            2.0,
            1.0,
            track.ticks,
            false,
        )
    })
}

impl Session {
    fn create(world: World<'_>, anchor: Speaker, state: State, time: u64) -> Option<Self> {
        let mut queue = Queue::default();
        let index = queue.forward(&state, anchor.tier.layout().capacity, true, random(world))?;
        let track = song(state.discs[index].as_ref()?)?;
        let Pos { x, y, z } = anchor.position;
        let displays = stacks::require_displays().ok()?;
        let emitter = displays.spawn_item(
            world,
            &control_stack("minecraft:paper", " ")?,
            &ItemDisplay {
                position: [x, y, z].map(|n| f64::from(n) + 0.5),
                scale: 0.0,
                rotation: [0.0, 0.0, 0.0, 1.0],
                context: 0,
                interpolation: 0,
            },
        )?;
        if !start(world, emitter, &track) {
            displays.remove(world, emitter);
            return None;
        }
        Some(Self {
            anchor,
            emitter,
            state,
            queue,
            until: time.saturating_add(u64::from(track.ticks)),
            track,
            check_at: time,
        })
    }

    fn stop_audio(&self, world: World<'_>) {
        if let Ok(api) = effects::require() {
            api.stop_entity_audio(world, self.emitter, &self.track.sound);
        }
    }

    fn dispose(self, world: World<'_>) {
        self.stop_audio(world);
        if let Ok(api) = stacks::require_displays() {
            api.remove(world, self.emitter);
        }
    }

    fn advance(&mut self, world: World<'_>, time: u64, button: Option<usize>) -> Option<()> {
        let index = if button == Some(PREV) {
            let Some(index) = self.queue.back() else {
                return Some(());
            };
            index
        } else {
            self.queue.forward(
                &self.state,
                self.anchor.tier.layout().capacity,
                button.is_some(),
                random(world),
            )?
        };
        let track = song(self.state.discs[index].as_ref()?)?;
        self.stop_audio(world);
        if !start(world, self.emitter, &track) {
            return None;
        }
        self.until = time.saturating_add(u64::from(track.ticks));
        self.track = track;
        Some(())
    }

    fn check(&mut self, world: World<'_>, time: u64) -> Option<bool> {
        let state = self.anchor.load(world)?;
        if !self.queue.update(
            &self.state,
            &state,
            self.anchor.tier.layout().capacity,
            random(world),
        ) {
            return None;
        }
        let changed = self.state != state;
        self.state = state;
        let advance = time >= self.until;
        if advance {
            self.advance(world, time, None)?;
        }
        self.check_at = time.saturating_add(6);
        if let Ok(api) = effects::require() {
            let Pos { x, y, z } = self.anchor.position;
            api.particles(
                world,
                "minecraft:note",
                [f64::from(x) + 0.5, f64::from(y) + 1.15, f64::from(z) + 0.5],
                [0.0; 3],
                0.0,
                1,
            );
        }
        Some(advance || changed)
    }
}

pub(super) fn current(world: World<'_>, anchor: Anchor) -> Option<usize> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    anchor.with_speaker(world, |world, source| {
        let live = LIVE.lock().ok()?;
        let session = live.get(&source.key(world))?;
        (session.anchor == source).then_some(())?;
        session.queue.active
    })
}

pub(super) fn press(world: World<'_>, anchor: Anchor, state: State, button: usize) -> Option<()> {
    anchor.with_speaker(world, |world, speaker| {
        press_at(world, speaker, state, button)?;
        upgrade_menu::refresh_transport(world, speaker.position, speaker.group);
        Some(())
    })
}

fn press_at(world: World<'_>, anchor: Speaker, state: State, button: usize) -> Option<()> {
    (anchor.load(world)? == state).then_some(())?;
    let time = now(world)?;
    let key = anchor.key(world);
    let mut live = LIVE.lock().ok()?;
    let Some(mut session) = live.remove(&key) else {
        if button == PLAY {
            live.insert(key, Session::create(world, anchor, state, time)?);
            ACTIVE.store(true, Ordering::Relaxed);
        }
        return Some(());
    };
    if session.anchor != anchor
        || button == STOP
        || !session.queue.update(
            &session.state,
            &state,
            anchor.tier.layout().capacity,
            random(world),
        )
    {
        session.dispose(world);
        ACTIVE.store(!live.is_empty(), Ordering::Relaxed);
        return Some(());
    }
    session.state = state;
    if matches!(button, NEXT | PREV) && session.advance(world, time, Some(button)).is_none() {
        session.dispose(world);
        ACTIVE.store(!live.is_empty(), Ordering::Relaxed);
        return Some(());
    }
    live.insert(key, session);
    Some(())
}

pub(crate) fn tick(world: World<'_>) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let Some(time) = now(world) else {
        return;
    };
    let Ok(mut live) = LIVE.lock() else {
        return;
    };
    let due: Vec<_> = live
        .iter()
        .filter_map(|(&key, s)| {
            (key.0 == world.id() && (time >= s.check_at || time >= s.until)).then_some(key)
        })
        .collect();
    let mut refresh = Vec::new();
    for key in due {
        let Some(mut session) = live.remove(&key) else {
            continue;
        };
        let group = session.anchor.group;
        match session.check(world, time) {
            Some(changed) => {
                if changed {
                    refresh.push((key.1, group));
                }
                live.insert(key, session);
            }
            None => {
                session.dispose(world);
                refresh.push((key.1, group));
            }
        }
    }
    ACTIVE.store(!live.is_empty(), Ordering::Relaxed);
    drop(live);
    // Rendering a menu reads the current transport. Never hold LIVE across it.
    for (pos, group) in refresh {
        upgrade_menu::refresh_transport(world, pos, group);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jukebox::tests::item;

    fn state() -> State {
        State {
            discs: vec![
                Some(item("minecraft:music_disc_13")),
                None,
                Some(item("minecraft:music_disc_cat")),
                Some(item("minecraft:music_disc_11")),
            ],
            shuffle: false,
            repeat: Repeat::Off,
        }
    }

    #[test]
    fn transport_skips_gaps_bounds_history_and_distinguishes_manual_wrap_from_finish() {
        let mut s = state();
        let mut q = Queue::default();
        assert_eq!(q.forward(&s, 4, true, |_| 0), Some(0));
        assert_eq!(q.back(), None);
        assert_eq!(q.forward(&s, 4, false, |_| 0), Some(2));
        assert_eq!(q.back(), Some(0));
        assert_eq!(q.forward(&s, 4, true, |_| 0), Some(2));
        s.repeat = Repeat::One;
        assert_eq!(q.forward(&s, 4, false, |_| 0), Some(2));
        assert_eq!(q.forward(&s, 4, true, |_| 0), Some(3));
        s.repeat = Repeat::Off;
        assert_eq!(q.forward(&s, 4, false, |_| 0), None);
        assert_eq!(q.forward(&s, 4, true, |_| 0), Some(0));
        s.repeat = Repeat::All;
        for expected in [2, 3, 0, 2, 3, 0] {
            assert_eq!(q.forward(&s, 4, false, |_| 0), Some(expected));
        }
        assert_eq!(q.history.len(), 4);
    }

    #[test]
    fn editing_an_unplayed_slot_does_not_requeue_consumed_tracks() {
        let before = state();
        let mut after = state();
        let mut q = Queue::default();
        assert_eq!(q.forward(&before, 4, true, |_| 0), Some(0));
        assert_eq!(q.forward(&before, 4, true, |_| 0), Some(2));
        after.discs[1] = Some(item("minecraft:music_disc_5"));
        assert!(q.update(&before, &after, 4, |_| 0));
        assert_eq!(q.pending, VecDeque::from([3, 1]));
        assert_eq!(q.history, VecDeque::from([0]));
        let mut edited = state();
        edited.discs[0] = None;
        assert!(q.update(&after, &edited, 4, |_| 0));
        assert!(q.history.is_empty());
        assert_eq!(q.forward(&edited, 4, false, |_| 0), Some(3));
        assert_eq!(q.forward(&edited, 4, false, |_| 0), None);
    }

    #[test]
    fn switching_shuffle_excludes_current_and_replacing_active_marker_invalidates_anchor() {
        let s = state();
        let mut t = state();
        let mut q = Queue::default();
        assert_eq!(q.forward(&s, 4, true, |_| 0), Some(0));
        t.shuffle = true;
        assert!(q.update(&s, &t, 4, |_| 0));
        assert_eq!(q.pending, VecDeque::from([3, 2]));
        t.discs[0]
            .as_mut()
            .unwrap()
            .insert("mark".into(), fastnbt::Value::Int(8));
        assert!(!q.update(&s, &t, 4, |_| 0));
        t.discs[0] = None;
        assert!(!q.update(&s, &t, 4, |_| 0));
    }
}
