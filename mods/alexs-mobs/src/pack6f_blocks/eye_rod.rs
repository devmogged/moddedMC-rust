//! The Eye is a block transform, not an item recipe. Offer the upper container first.
use super::{
    Capsid, CapsidRise, CapsidTrack, EntitySnapshot, Pos, World, block_output, content,
    passive_lift,
};

const EYE: &str = "minecraft:ender_eye";

/// Only handle an observed Eye over an actual supported rod. Unknown upper handlers stay
/// on the existing path; do not consume their input by guessing that they refused it.
pub(super) fn tick(
    world: World<'_>,
    c: content::Content,
    track: &mut CapsidTrack,
    (pos, before, data): (Pos, &EntitySnapshot, &Capsid),
    (above, upper): (Pos, u32),
) -> bool {
    if data.item_id() != Some(EYE) {
        return false;
    }
    let (Some(below_y), Some(now), Ok(output)) = (
        pos.y.checked_sub(1),
        world.game_time(),
        block_output::require_vertical_catalyst_hatch(),
    ) else {
        return false;
    };
    let Some(rod) = world.block_state(Pos { y: below_y, ..pos }) else {
        return false;
    };
    if ![
        c.state("minecraft:end_rod[facing=up]"),
        c.state("minecraft:end_rod[facing=down]"),
    ]
    .contains(&Some(rod))
    {
        return false;
    }
    let Some(name) = c.describe_state(upper) else {
        return false;
    };
    let furnace = super::is_furnace(&name);
    let stacked = name.split('[').next() == Some(super::CAPSID);
    let inventory = stacked || furnace || passive_lift::single_inventory(&name);
    if !inventory
        && !matches!(
            name.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air" | "minecraft:stone"
        )
    {
        // Prior lift behavior remains active, but don't infer that an unqualified capability
        // (including a double chest) refused the Eye.
        return false;
    }
    let Some(due) = track.eye.step(before.incarnation, now) else {
        return true;
    };
    track.rise = CapsidRise::default();
    if track.eye.offer_due(inventory) {
        let outcome = if stacked {
            world
                .entity_snapshot(above)
                .filter(|snapshot| snapshot.state == upper)
                .ok_or(())
                .and_then(|snapshot| {
                    super::offer_capsid(world, (pos, before, data), (above, &snapshot))
                })
        } else if furnace {
            super::offer_furnace(world, (pos, before, data), (above, upper))
        } else {
            passive_lift::offer(world, (pos, before, data), (above, upper))
        };
        match outcome {
            Ok(true) => {
                *track = CapsidTrack::default();
                return true;
            }
            Ok(false) => track.eye.retry_upper = false,
            Err(()) => {
                track.eye.retry_upper = true;
                return true;
            }
        }
    }
    if !due {
        return true;
    }
    // The upper debit may already own the whole Eye stack. Never spend its old snapshot.
    let Some(remaining) = world.entity_snapshot(pos).filter(|after| {
        after.incarnation == before.incarnation
            && after.state == before.state
            && after.nbt == before.nbt
    }) else {
        track.eye = Phase::default();
        return true;
    };
    let valid_eye = data
        .stack
        .as_ref()
        .and_then(|s| fastnbt::to_bytes(s).ok())
        .and_then(|bytes| moddedmc_api::stacks::require().ok()?.info(&bytes))
        .is_some_and(|stack| stack.count > 0 && stack.count <= stack.max_count);
    if valid_eye
        && let Some(state) = crate::enderiophage::capsid_hatch_state()
        && output.settle(
            world,
            pos,
            &remaining,
            rod,
            crate::enderiophage::KIND,
            &state,
        )
    {
        *track = CapsidTrack::default();
    }
    true
}

#[derive(Default)]
pub(super) struct Phase {
    incarnation: Option<u64>,
    last_tick: Option<i64>,
    consecutive: u8,
    float_ticks: u8,
    retry_upper: bool,
}

impl Phase {
    fn step(&mut self, incarnation: u64, tick: i64) -> Option<bool> {
        if incarnation == 0 {
            *self = Self::default();
            return None;
        }
        if self.incarnation == Some(incarnation) && self.last_tick == Some(tick) {
            return None;
        }
        if self.incarnation != Some(incarnation)
            || self.last_tick.and_then(|prior| prior.checked_add(1)) != Some(tick)
        {
            *self = Self::default();
        }
        self.incarnation = Some(incarnation);
        self.last_tick = Some(tick);
        let due = self.consecutive > 20;
        self.consecutive = self.consecutive.saturating_add(1);
        Some(due)
    }

    // The release tracks continuous container presence, not upper block incarnation.
    fn offer_due(&mut self, container: bool) -> bool {
        if !container {
            self.float_ticks = 0;
            self.retry_upper = false;
            return false;
        }
        if self.retry_upper {
            return true;
        }
        if self.float_ticks == 20 {
            self.float_ticks = 0;
            return true;
        }
        self.float_ticks += 1;
        false
    }
    #[cfg(test)]
    fn due(&mut self, incarnation: u64, tick: i64, eligible: bool) -> bool {
        if !eligible {
            *self = Self::default();
            return false;
        }
        self.step(incarnation, tick) == Some(true)
    }
}

#[test]
fn fresh_eye_first_becomes_due_on_tick_22_and_never_counts_the_same_tick_twice() {
    let mut p = Phase::default();
    for tick in 100..=120 {
        assert!(!p.due(1, tick, true));
        assert!(!p.due(1, tick, true));
    }
    assert!(p.due(1, 121, true));
    assert!(!p.due(1, 121, true));
    assert!(p.due(1, 122, true)); // previous compare/refusal did not consume either block
}

#[test]
fn transfer_to_upper_inventory_or_horizontal_rod_resets_progress() {
    let mut p = Phase::default();
    for tick in 0..21 {
        assert!(!p.due(1, tick, true));
    }
    assert!(!p.due(1, 21, false));
    for tick in 22..43 {
        assert!(!p.due(1, tick, true));
    }
    assert!(p.due(1, 43, true));
}

#[test]
fn replacement_skipped_tick_restart_and_missing_incarnation_cannot_inherit_charge() {
    let mut p = Phase::default();
    for tick in 0..21 {
        assert!(!p.due(1, tick, true));
    }
    assert!(!p.due(2, 21, true));
    assert!(!p.due(2, 50, true));
    assert!(!p.due(0, 51, true));
    let mut after_restart = Phase::default();
    for tick in 50..71 {
        assert!(!after_restart.due(2, tick, true));
    }
    assert!(after_restart.due(2, 71, true));
}

#[test]
fn offer_phase_tracks_containers_not_inventory_identity_and_never_invents_a_refusal() {
    let mut p = Phase::default();
    for t in 1..=20 {
        assert_eq!(p.step(100, t), Some(false));
        assert!(!p.offer_due(true));
    }
    // Replacing one supported barrel with another never resets the shared rise.
    assert_eq!(p.step(100, 21), Some(false));
    assert!(p.offer_due(true));
    // An indeterminate journal outcome at the offer boundary has first claim, even at hatch age.
    p.retry_upper = true;
    assert_eq!(p.step(100, 22), Some(true));
    assert!(p.offer_due(true));
    assert!(!p.offer_due(false));
    assert_eq!(p.step(100, 23), Some(true));
    assert!(!p.offer_due(true));
}

#[test]
fn late_inventory_gets_only_its_real_float_age_and_gaps_cannot_reuse_it() {
    let mut p = Phase::default();
    for t in 1..=21 {
        let _ = p.step(10, t);
        assert!(!p.offer_due(false));
    }
    assert_eq!(p.step(10, 22), Some(true));
    assert!(!p.offer_due(true));
    for t in 23..=41 {
        let _ = p.step(10, t);
        assert!(!p.offer_due(true));
    }
    let _ = p.step(10, 44);
    assert!(!p.offer_due(true));
}
