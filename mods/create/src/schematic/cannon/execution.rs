use super::{
    FUEL,
    plan::{self, Plan},
    storage::{Feed, Machine, SavedFeed, settings},
};
use crate::{
    belt_inventory::{count, with_count},
    processing_recipes::item_id,
};
use fastnbt::Value;
use moddedmc_api::{Pos, block_output, containers, content::World, multi_entity_cas};

const SEARCH_LIMIT: usize = 1_000;

struct Debit {
    position: Pos,
    face: u8,
    slot: u32,
    state: u32,
    expected: Vec<u8>,
    moved: Vec<u8>,
}

impl Debit {
    fn compare(
        &self,
        world: World<'_>,
        cannon: Pos,
        machine: &Machine,
        saved: &mut SavedFeed,
        next: Feed,
    ) -> Option<bool> {
        saved.set(next);
        let bytes = saved.bytes()?;
        let committed = containers::require_guarded_archive_transfer()
            .ok()?
            .compare_at(
                world,
                self.position,
                self.face,
                self.slot,
                self.state,
                &self.expected,
                &self.moved,
                false,
                (cannon, &machine.before),
                saved.edit(&bytes),
            );
        if committed {
            saved.advance(bytes);
        }
        Some(committed)
    }
}

fn attached(world: World<'_>, cannon: Pos, item: &str, mut remaining: u32) -> Option<Vec<Debit>> {
    let api = *crate::CONTAINERS.get()?;
    let mut debits = Vec::new();
    for (face, delta) in crate::kinetics::FACES.iter().enumerate() {
        let face = face as u8 ^ 1;
        let position = crate::offset(cannon, *delta);
        let Some(state) = world.block_state(position) else {
            continue;
        };
        // Use the actual touching face. Opaque mod inventories are
        // not part of the native slot settlement; they cannot mask a later Barrel.
        if !crate::CONTENT
            .get()
            .and_then(|content| content.describe_state(state))
            .is_some_and(|id| id.starts_with("minecraft:"))
            || world.block_entity(position).is_none()
        {
            continue;
        }
        let Some(container) = api.at(world, position, face) else {
            continue;
        };
        // ItemHelper.extract(UPTO) takes one stack-equivalence group per
        // handler, but the Cannon adds those group counts across handlers.
        let mut sample = None;
        let mut start = 0;
        while let Some(page) = container.page(start, 27) {
            for (slot, bytes) in page.stacks {
                let Ok(candidate) = fastnbt::from_bytes::<Value>(&bytes) else {
                    continue;
                };
                if item_id(&candidate) != Some(item) {
                    continue;
                }
                let Some(moved) = container.extract(slot, remaining, true) else {
                    continue;
                };
                let Ok(removed) = fastnbt::from_bytes::<Value>(&moved) else {
                    continue;
                };
                let Ok(amount) = u32::try_from(count(&removed)) else {
                    continue;
                };
                if item_id(&removed) != Some(item) || amount == 0 || amount > remaining {
                    continue;
                }
                let normalized = with_count(&removed, 1);
                if sample.as_ref().is_some_and(|sample| *sample != normalized) {
                    continue;
                }
                sample.get_or_insert(normalized);
                debits.push(Debit {
                    position,
                    face,
                    slot,
                    state,
                    expected: bytes,
                    moved,
                });
                remaining -= amount;
                if remaining == 0 {
                    return Some(debits);
                }
            }
            if page.next <= start {
                break;
            }
            start = page.next;
        }
    }
    None
}

fn creative(world: World<'_>, p: Pos) -> bool {
    let Some(states) = crate::states() else {
        return false;
    };
    crate::kinetics::FACES.iter().any(|d| {
        world
            .block_state(crate::offset(p, *d))
            .is_some_and(|s| crate::creative_crate::is_crate(states, s))
    })
}

fn commit_progress(
    world: World<'_>,
    pos: Pos,
    machine: &Machine,
    saved: &mut SavedFeed,
    next: Feed,
) -> Option<bool> {
    saved.set(next);
    let bytes = saved.bytes()?;
    if !saved.changed(&bytes) {
        return Some(true);
    }
    let committed = world.compare_entity_archive(
        pos,
        &machine.before,
        &machine.before.nbt,
        saved.edit(&bytes),
    );
    if committed {
        saved.advance(bytes);
    }
    Some(committed)
}

pub(super) fn refund(
    world: World<'_>,
    pos: Pos,
    machine: &Machine,
    saved: &mut SavedFeed,
    mut next: Feed,
) -> Option<bool> {
    let pending = saved.parts();
    if pending.is_empty() {
        return commit_progress(world, pos, machine, saved, next);
    }
    next.pending.clear();
    saved.set(next);
    let bytes = saved.bytes()?;
    let drops = pending.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let committed = block_output::require_archive_drops().ok()?.spawn(
        world,
        center(pos),
        &drops,
        saved.edit(&bytes),
        Some((pos, &machine.before)),
    );
    if committed {
        saved.advance(bytes);
    }
    Some(committed)
}

fn center(p: Pos) -> [f64; 3] {
    [p.x, p.y, p.z].map(|n| f64::from(n) + 0.5)
}

fn next_cell(feed: &mut Feed, index: usize) -> Option<()> {
    feed.index = u32::try_from(index + 1).ok()?;
    Some(())
}

pub(super) fn tick(world: World<'_>, pos: Pos) {
    let _ = run(world, pos);
}

enum Choice {
    Skip,
    Wait,
    Shoot(u32),
}

fn target(world: World<'_>, pos: Pos, shot: &plan::Shot, mode: plan::Replace) -> Option<Choice> {
    let Some(before) = world.block_state(shot.at) else {
        return Some(Choice::Wait);
    };
    if before == shot.state
        || plan::within(pos, shot.at, 2)
        || world.block_entity(shot.at).is_some()
        || world.destroy_speed(shot.at).is_none_or(|speed| speed < 0.0)
    {
        return Some(Choice::Skip);
    }
    let properties = moddedmc_api::content::state_properties::require()
        .ok()?
        .get(shot.state)?;
    if !mode.allows(
        shot.air,
        (0..6).all(|face| properties.face_sturdy(face)) && !properties.liquid,
        world.redstone_conductor(shot.at)?,
    ) || (!shot.air && world.can_survive(shot.at, shot.state) != Some(true))
    {
        return Some(Choice::Skip);
    }
    Some(Choice::Shoot(before))
}

fn run(world: World<'_>, pos: Pos) -> Option<()> {
    let mut machine = Machine::read(world, pos)?;
    if !machine.data.running && machine.data.powder.is_none() {
        return None;
    }
    let mut saved = SavedFeed::read(world, pos)?;
    let mut feed = saved.feed();
    let creative = creative(world, pos);
    if !creative && feed.fuel == 0 {
        let shots = settings().shots;
        if let Some(powder) = machine.data.powder.take() {
            let units = count(&powder);
            if item_id(&powder) != Some(FUEL) || units <= 0 {
                return None;
            }
            machine.data.powder = (units > 1).then(|| with_count(&powder, units - 1));
            feed.fuel = shots;
            saved.set(feed);
            machine.with_feed(world, pos, &saved)?;
            return None;
        }
        if machine.data.running
            && let Some(debit) =
                attached(world, pos, FUEL, 1).and_then(|plan| plan.into_iter().next())
        {
            feed.fuel = shots;
            debit.compare(world, pos, &machine, &mut saved, feed)?;
            return None;
        }
        return None;
    }
    if !machine.data.running {
        return None;
    }
    let plan = Plan::read(machine.data.schematic.as_ref()?)?;
    if !plan.near(pos) {
        return None;
    }
    let content = *crate::CONTENT.get()?;
    let start = usize::try_from(feed.index).ok()?;
    let end = plan.size().min(start.saturating_add(SEARCH_LIMIT));
    for index in start..end {
        let shot = plan.shot(content, index);
        let choice = shot
            .as_ref()
            .and_then(|shot| target(world, pos, shot, machine.data.replace))
            .unwrap_or(Choice::Skip);
        let before = match choice {
            Choice::Skip => {
                next_cell(&mut feed, index)?;
                if !feed.pending.is_empty() {
                    refund(world, pos, &machine, &mut saved, feed)?;
                    return None;
                }
                continue;
            }
            Choice::Wait => {
                commit_progress(world, pos, &machine, &mut saved, feed)?;
                return None;
            }
            Choice::Shoot(before) => before,
        };
        let shot = shot?;
        if creative && !feed.pending.is_empty() {
            refund(world, pos, &machine, &mut saved, feed)?;
            return None;
        }
        if !creative && let Some((item, amount)) = &shot.item {
            let need = amount.checked_sub(feed.reserved()?)?;
            if need > 0 {
                let Some(payment) = attached(world, pos, item, need) else {
                    if machine.data.skip_missing {
                        next_cell(&mut feed, index)?;
                        if !feed.pending.is_empty() {
                            refund(world, pos, &machine, &mut saved, feed)?;
                            return None;
                        }
                        continue;
                    }
                    commit_progress(world, pos, &machine, &mut saved, feed)?;
                    return None;
                };
                // Re-read the native inventory after each actual withdrawal.
                // Simulated counts for a second slot are not a fresh inventory image.
                let split = payment.len() > 1;
                let part = payment.into_iter().next()?;
                feed.reserve(&part.moved);
                if !part.compare(world, pos, &machine, &mut saved, feed.clone())? || split {
                    return None;
                }
            }
        }
        feed.pending.clear();
        next_cell(&mut feed, index)?;
        feed.fuel = if creative {
            0
        } else {
            feed.fuel.checked_sub(1)?
        };
        saved.set(feed);
        let bytes = saved.bytes()?;
        if multi_entity_cas::compare_archived_cell(
            world,
            (pos, &machine.before),
            (shot.at, before, shot.state),
            saved.edit(&bytes),
        ) && let Some(effects) = crate::EFFECTS.get()
        {
            effects.play_sound(
                world,
                center(pos),
                "minecraft:block.dispenser.launch",
                moddedmc_api::effects::SOUND_BLOCKS,
                0.7,
                1.0,
            );
        }
        return None;
    }
    if end != plan.size() {
        commit_progress(world, pos, &machine, &mut saved, feed)?;
    } else if machine.data.empty_schematics < 64 {
        feed.index = 0;
        machine.data.empty_schematics += 1;
        machine.data.schematic = None;
        machine.data.running = false;
        machine.data.finished = true;
        saved.set(feed);
        machine.with_feed(world, pos, &saved)?;
    }
    Some(())
}
