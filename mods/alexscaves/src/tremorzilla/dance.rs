//! Ordinary single-jukebox admission for Tremorzilla's autonomous goal.
//!
//! The release's client record callback uses the jukebox block AABB inflated
//! by 3, and DinosaurEntity retains that exact block within a strict 15-block
//! centre distance. The native server has short-lived world events, not that
//! client callback. Admit an ordinary observed record insertion followed by its
//! first playback event; a periodic playback event alone is not a new start.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    abi::Pos,
    content::{self, World},
    entities::{self, Entity},
    mobs,
};

use super::Key;

#[derive(Default)]
struct Dance {
    cursor: u64,
    pending: Option<(Pos, i64)>,
    jukebox: Option<Pos>,
    seen: Option<i64>,
}

static DANCES: LazyLock<Mutex<HashMap<Key, Dance>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn block(position: [f64; 3]) -> Option<Pos> {
    if !position.into_iter().all(|v| {
        v.is_finite() && v.floor() >= f64::from(i32::MIN) && v.floor() <= f64::from(i32::MAX)
    }) {
        return None;
    }
    let [x, y, z] = position.map(|v| v.floor() as i32);
    Some(Pos { x, y, z })
}

fn centre_distance(pos: Pos, position: [f64; 3]) -> bool {
    let centre = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
    centre
        .into_iter()
        .zip(position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        < 225.
}

// Minecraft 1.20.1's ordinary record notification uses the full living
// actor box, not a spherical distance from its feet or the whole loaded cube.
fn notified(pos: Pos, min: [f64; 3], max: [f64; 3]) -> bool {
    [pos.x, pos.y, pos.z]
        .into_iter()
        .zip(min.into_iter().zip(max))
        .all(|(v, (low, high))| low < f64::from(v) + 4. && high > f64::from(v) - 3.)
}

impl Dance {
    fn event(&mut self, kind: &str, pos: Pos, tick: i64, near: bool, admitted: bool) {
        if !near {
            return;
        }
        match kind.trim_start_matches("minecraft:") {
            "block_change" if admitted => self.pending = Some((pos, tick)),
            "jukebox_play"
                if admitted
                    && self.pending.is_some_and(|(record, began)| {
                        record == pos && (0..=2).contains(&tick.saturating_sub(began))
                    }) =>
            {
                self.jukebox = Some(pos);
                self.pending = None;
            }
            "jukebox_stop_play" => {
                if self.jukebox == Some(pos) {
                    self.jukebox = None;
                }
                if self.pending.is_some_and(|(record, _)| record == pos) {
                    self.pending = None;
                }
            }
            _ => {}
        }
    }
}

pub(super) fn observe(world: World<'_>, mob: Entity<'_>, key: Key, now: i64) -> Option<bool> {
    let (Some(view), Some(body), Ok(api), Ok(content)) = (
        mob.view(),
        mob.body(),
        entities::require(),
        content::require(),
    ) else {
        return None;
    };
    let empty = content.state("minecraft:jukebox[has_record=false,playlist_mode=false]")?;
    let full = content.state("minecraft:jukebox[has_record=true,playlist_mode=false]")?;
    let mut state = {
        let mut all = DANCES.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|entry, dance| {
            entry.0 != key.0
                || dance
                    .seen
                    .is_some_and(|seen| now.saturating_sub(seen) <= 80)
        });
        all.remove(&key).unwrap_or_default()
    };
    // A newly observed or dormant/recreated actor may not consume historical
    // record starts that predate its own loaded observation. Prime its cursor.
    let prime = state
        .seen
        .is_none_or(|seen| !(0..=2).contains(&now.saturating_sub(seen)));
    if prime {
        state.pending = None;
        state.jukebox = None;
    }
    let (next, events) = api.game_events(world, mob, 15., state.cursor)?;
    state.cursor = next;
    for event in events.into_iter().filter(|_| !prime) {
        let kind = event.kind.trim_start_matches("minecraft:");
        if !matches!(kind, "block_change" | "jukebox_play" | "jukebox_stop_play") {
            continue;
        }
        let Some(pos) = block(event.position) else {
            continue;
        };
        let near = centre_distance(pos, view.position) && notified(pos, body.min, body.max);
        if !near {
            continue;
        }
        // Ordinary insertion publishes the recorded state and BlockChange
        // before native playback starts. Its separate first play event must
        // still match the loaded playing jukebox, not merely a nearby signal.
        let admitted = match kind {
            "block_change" => world.block_state(pos) == Some(full),
            "jukebox_play" => {
                world.block_state(pos) == Some(full)
                    && world.playing_jukebox_nearby(pos, 0) == Some(true)
            }
            _ => false,
        };
        state.event(kind, pos, event.tick, near, admitted);
    }
    if state
        .pending
        .is_some_and(|(_, began)| !(0..=2).contains(&now.saturating_sub(began)))
    {
        state.pending = None;
    }
    if let Some(pos) = state.jukebox {
        let matching = world
            .block_state(pos)
            .is_some_and(|id| id == empty || id == full);
        // Ordinary same-box cessation also covers a stopped record whose
        // native short-lived event is no longer retained. Beyond the
        // notification box leave the original centre/block retention rule.
        if !matching
            || !centre_distance(pos, view.position)
            || (notified(pos, body.min, body.max)
                && world.playing_jukebox_nearby(pos, 0) != Some(true))
        {
            state.jukebox = None;
        }
    }
    state.seen = Some(now);
    let dancing = state.jukebox.is_some();
    DANCES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, state);
    Some(dancing)
}

pub(super) fn active(world: World<'_>, mob: Entity<'_>) -> Option<bool> {
    let (key, now, _) = super::location(world, mob, mobs::require().ok()?)?;
    observe(world, mob, key, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_start_requires_an_ordinary_recent_local_insertion() {
        let pos = Pos { x: 1, y: 150, z: 2 };
        let other = Pos { x: 2, ..pos };
        let mut dance = Dance::default();
        dance.event("jukebox_play", pos, 10, true, true);
        assert_eq!(dance.jukebox, None);
        dance.event("block_change", pos, 11, false, true);
        dance.event("jukebox_play", pos, 12, true, true);
        assert_eq!(dance.jukebox, None);
        dance.event("block_change", pos, 20, true, true);
        dance.event("jukebox_play", other, 21, true, true);
        dance.event("jukebox_play", pos, 23, true, true);
        assert_eq!(dance.jukebox, None);
        dance.event("block_change", pos, 25, true, true);
        dance.event("jukebox_play", pos, 26, true, false);
        dance.event("jukebox_play", pos, 27, true, true);
        assert_eq!(dance.jukebox, Some(pos));
        dance.event("jukebox_stop_play", pos, 28, false, false);
        assert_eq!(dance.jukebox, Some(pos));
        dance.event("jukebox_stop_play", pos, 29, true, false);
        assert_eq!(dance.jukebox, None);
        dance.event("jukebox_play", pos, 30, true, true);
        assert_eq!(dance.jukebox, None);
    }

    #[test]
    fn original_activation_box_and_strict_retention_radius_are_separate() {
        let pos = Pos { x: 0, y: 0, z: 0 };
        assert!(notified(pos, [3.9, 0., 0.], [6., 2., 1.]));
        assert!(!notified(pos, [4., 0., 0.], [6., 2., 1.]));
        assert!(!notified(pos, [-6., 0., 0.], [-3., 2., 1.]));
        assert!(centre_distance(pos, [15.499, 0.5, 0.5]));
        assert!(!centre_distance(pos, [15.5, 0.5, 0.5]));
    }
}
