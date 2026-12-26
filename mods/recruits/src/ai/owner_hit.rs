//! A guard's recent owner attack is distinct from an attack against the owner.
use moddedmc_api::{content::World, entities::Entity, mobs::Mobs};

use super::runtime;
use crate::model::Recruit;

type Scope = ([u8; 16], u64);

// An engaged guard scans at most every 60 ticks. Do not replay a hit that
// persisted in player memory while an owner or recruit was absent.
const MAX_SCAN_AGE: i64 = 60;

#[derive(Default)]
pub(super) struct Cursor {
    scope: Option<Scope>,
    after: i64,
}

impl Cursor {
    fn observe(&mut self, scope: Scope, now: i64) {
        if self.scope != Some(scope) {
            self.scope = Some(scope);
            self.after = now;
        }
    }

    fn clear(&mut self, now: i64) {
        self.after = self.after.max(now);
    }

    fn take(&mut self, stamp: i64, now: i64) -> bool {
        if stamp <= self.after || stamp > now || now.saturating_sub(stamp) > MAX_SCAN_AGE {
            return false;
        }
        self.after = stamp;
        true
    }
}

pub(super) fn pause(mob: Entity<'_>) {
    if let Some(rt) = runtime().get_mut(&mob.id()) {
        rt.owner_hit.scope = None;
    }
}

pub(super) fn start(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    if let (Some(owner), Some(now)) = (state.owner, world.game_time()) {
        runtime()
            .entry(mob.id())
            .or_default()
            .owner_hit
            .observe((owner, state.ownership_epoch), now);
    }
}

// A prior hit must not undo a subsequent movement order or explicit target reset.
pub(crate) fn clear(world: World<'_>, mob: Entity<'_>) {
    if let Some(now) = world.game_time()
        && let Some(rt) = runtime().get_mut(&mob.id())
    {
        rt.owner_hit.clear(now);
    }
}

pub(super) fn read(mobs: Mobs, player: Entity<'_>, owner: [u8; 16]) -> Option<(i32, i64)> {
    if mobs.uuid(player) == Some(owner) && mobs.game_mode(player).is_some() {
        mobs.last_hurt_mob(player)
    } else {
        None
    }
}

pub(super) fn candidate(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    hit: Option<(i32, i64)>,
) -> Option<i32> {
    let owner = state.owner?;
    let now = world.game_time()?;
    // Seed the current term even on a scan where the owner had never hit anybody.
    let mut map = runtime();
    let cursor = &mut map.entry(mob.id()).or_default().owner_hit;
    cursor.observe((owner, state.ownership_epoch), now);
    let (target, stamp) = hit?;
    cursor.take(stamp, now).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn only_new_observed_owner_events_survive_resets_and_transfers() {
        let mut c = Cursor::default();
        c.observe(([1; 16], 12), 20);
        assert!(!c.take(19, 21));
        assert!(c.take(21, 21));
        assert!(!c.take(21, 40));
        c.clear(48);
        c.clear(4);
        assert!(!c.take(47, 50));
        assert!(!c.take(51, 50));
        assert!(c.take(50, 50));
        c.observe(([2; 16], 13), 60);
        assert!(!c.take(51, 60));
        assert!(c.take(61, 62));
        assert!(!c.take(62, 124));
        c.observe(([1; 16], 14), 65);
        assert!(!c.take(63, 65));
    }
}
