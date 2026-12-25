use super::{
    FUEL,
    flight::{self, Flight},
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
const MAX_IN_FLIGHT: usize = 32;

struct Debit {
    position: Pos,
    face: u8,
    slot: u32,
    state: u32,
    expected: Vec<u8>,
    moved: Vec<u8>,
}

impl Debit {
    fn wear(
        &self,
        world: World<'_>,
        cannon: Pos,
        machine: &Machine,
        saved: &mut SavedFeed,
        next: Feed,
    ) -> Option<bool> {
        saved.set(next);
        let bytes = saved.bytes()?;
        let committed = containers::require_guarded_archive_wear().ok()?.compare(
            world,
            (self.position, self.face, self.slot, self.state),
            &self.expected,
            (cannon, &machine.before),
            saved.edit(&bytes),
        );
        if committed {
            saved.advance(bytes);
        }
        Some(committed)
    }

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

struct Source<'a> {
    position: Pos,
    face: u8,
    state: u32,
    container: containers::Container<'a>,
}

fn sources(world: World<'_>, cannon: Pos) -> impl Iterator<Item = Source<'_>> {
    crate::kinetics::FACES
        .into_iter()
        .enumerate()
        .filter_map(move |(face, delta)| {
            let api = *crate::CONTAINERS.get()?;
            let face = face as u8 ^ 1;
            let position = crate::offset(cannon, delta);
            let state = world.block_state(position)?;
            // Foreign opaque mod inventories are not part of this native path.
            if !crate::CONTENT
                .get()?
                .describe_state(state)?
                .starts_with("minecraft:")
                || world.block_entity(position).is_none()
            {
                return None;
            }
            let container = api.at(world, position, face)?;
            Some(Source {
                position,
                face,
                state,
                container,
            })
        })
}

pub(super) fn inspect_attached(
    world: World<'_>,
    cannon: Pos,
    mut visit: impl FnMut(&containers::Container<'_>, u32, &[u8]),
) {
    for source in sources(world, cannon) {
        let mut start = 0;
        while let Some(page) = source.container.page(start, 27) {
            for (slot, stack) in page.stacks {
                visit(&source.container, slot, &stack);
            }
            if page.next <= start {
                break;
            }
            start = page.next;
        }
    }
}

fn attached(world: World<'_>, cannon: Pos, item: &str, mut remaining: u32) -> Option<Vec<Debit>> {
    let mut debits = Vec::new();
    for Source {
        position,
        face,
        state,
        container,
    } in sources(world, cannon)
    {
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

fn glue_tool(world: World<'_>, cannon: Pos) -> Option<Debit> {
    let wear = containers::require_guarded_archive_wear().ok()?;
    for Source {
        position,
        face,
        state,
        container,
    } in sources(world, cannon)
    {
        let mut start = 0;
        while let Some(page) = container.page(start, 27) {
            for (slot, expected) in page.stacks {
                let Ok(candidate) = fastnbt::from_bytes::<Value>(&expected) else {
                    continue;
                };
                if item_id(&candidate) != Some(crate::glue::ID)
                    || count(&candidate) != 1
                    || !wear.can_wear(&expected)
                {
                    continue;
                }
                let Some(moved) = container.extract(slot, 1, true) else {
                    continue;
                };
                if !wear.can_wear(&moved) {
                    continue;
                }
                return Some(Debit {
                    position,
                    face,
                    slot,
                    state,
                    expected,
                    moved,
                });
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

fn sound(world: World<'_>, pos: Pos, id: &str, volume: f32, pitch: f32) {
    if let Some(effects) = crate::EFFECTS.get() {
        effects.play_sound(
            world,
            center(pos),
            id,
            moddedmc_api::effects::SOUND_BLOCKS,
            volume,
            pitch,
        );
    }
}

fn next_cell(feed: &mut Feed, index: usize) -> Option<()> {
    feed.index = u32::try_from(index + 1).ok()?;
    Some(())
}

pub(super) fn tick(world: World<'_>, pos: Pos, now: i64) {
    let _ = run(world, pos, now);
}

pub(super) fn tick_flights(world: World<'_>, pos: Pos, now: i64) -> Option<bool> {
    let mut saved = SavedFeed::read(world, pos)?;
    let mut feed = saved.feed();
    flight::draw(world, pos, now, &feed.flights);
    super::visual::draw(world, pos, now, &feed);
    if feed.flights.is_empty() {
        return Some(false);
    }
    let due = feed.flights.iter().position(|shot| {
        shot.arrives <= now
            && world.block_state(shot.position()).is_some()
            && shot
                .other
                .as_ref()
                .is_none_or(|other| world.block_state(other.position()).is_some())
    });
    let Some(index) = due else {
        return Some(true);
    };
    let machine = Machine::read(world, pos)?;
    let shot = feed.flights.remove(index);
    if let Some(glue) = shot.glue {
        let (from, to) = glue.bounds();
        let glue = crate::glue::GlueBox::checked(from, to)?;
        let data = fastnbt::to_bytes(&glue).ok()?;
        saved.set(feed);
        let bytes = saved.bytes()?;
        // The worn tool and fuel already paid the immutable flight. One
        // unchanged cannon guard + its exact archive retires it with one
        // new physical marker, rather than spawning then separately saving.
        let committed = block_output::require_archive_marker().ok()?.spawn(
            world,
            glue.center(),
            crate::glue::ID,
            &data,
            saved.edit(&bytes),
            (pos, &machine.before),
        );
        return Some(!committed || !saved.feed().flights.is_empty());
    }
    let content = crate::CONTENT.get()?;
    let at = shot.position();
    let before = world.block_state(at)?;
    let after = content.state(&shot.after)?;
    let mut can_place = content.describe_state(before).as_deref() == Some(shot.before.as_str())
        && world.block_entity(at).is_none()
        && (shot.after == "minecraft:air" || world.can_survive(at, after) == Some(true));
    let other = if let Some(other) = &shot.other {
        let position = other.position();
        let old = world.block_state(position)?;
        let new = content.state(&other.after)?;
        can_place &= content.describe_state(old).as_deref() == Some(other.before.as_str())
            && world.block_entity(position).is_none();
        Some((position, old, new))
    } else {
        None
    };
    saved.set(feed);
    let bytes = saved.bytes()?;
    let committed = if can_place {
        let carrier = (pos, &machine.before);
        let cell = (at, before, after);
        let edit = saved.edit(&bytes);
        if let Some(mode) = shot.assembler_mode {
            let fields = fastnbt::to_bytes(&fastnbt::nbt!({"ScrollValue": mode})).ok()?;
            multi_entity_cas::compare_archived_owned_cell(world, carrier, cell, &fields, edit)
        } else if let Some(other) = other {
            multi_entity_cas::compare_archived_cells(world, carrier, &[cell, other], edit)
        } else {
            multi_entity_cas::compare_archived_cell(world, carrier, cell, edit)
        }
    } else {
        // A player may occupy the destination after firing. Do not replace
        // their new block or strand paid supplies in a projectile.
        let refund: Vec<_> = shot.stacks().collect();
        if refund.is_empty() {
            world.compare_entity_archive(
                pos,
                &machine.before,
                &machine.before.nbt,
                saved.edit(&bytes),
            )
        } else {
            let drops: Vec<_> = refund.iter().map(Vec::as_slice).collect();
            block_output::require_archive_drops().ok()?.spawn(
                world,
                center(pos),
                &drops,
                saved.edit(&bytes),
                Some((pos, &machine.before)),
            )
        }
    };
    Some(!committed || !saved.feed().flights.is_empty())
}

pub(super) enum Choice {
    Skip,
    Wait,
    Shoot((u32, Option<u32>)),
}

pub(super) fn target(world: World<'_>, pos: Pos, shot: &plan::Shot, mode: plan::Replace) -> Choice {
    let Some(before) = world.block_state(shot.at) else {
        return Choice::Wait;
    };
    // The released printer skips an already-correct primary before
    // consulting the other half's replacement constraints.
    if before == shot.state || plan::within(pos, shot.at, 2) || !may_displace_cell(world, shot.at) {
        return Choice::Skip;
    }
    if shot.assembler_mode.is_some() && !multi_entity_cas::supports_archived_owned_cell() {
        return Choice::Wait;
    }
    let other_before = if let Some((other, _)) = shot.other {
        let Some(before_other) = world.block_state(other) else {
            return Choice::Wait;
        };
        if !may_displace_cell(world, other) {
            return Choice::Skip;
        }
        if !multi_entity_cas::supports_archived_cells() {
            return Choice::Wait;
        }
        Some(before_other)
    } else {
        None
    };
    match replacement_allowed(world, shot, mode) {
        None => Choice::Wait,
        Some(false) => Choice::Skip,
        Some(true) if !shot.air && world.can_survive(shot.at, shot.state) != Some(true) => {
            Choice::Skip
        }
        Some(true) => Choice::Shoot((before, other_before)),
    }
}

fn may_displace_cell(world: World<'_>, at: Pos) -> bool {
    world.block_entity(at).is_none() && world.destroy_speed(at).is_some_and(|speed| speed >= 0.0)
}

fn replacement_allowed(world: World<'_>, shot: &plan::Shot, mode: plan::Replace) -> Option<bool> {
    use plan::Replace::{NoSolids, NoSolidsExceptForSolids};
    if shot.air || !matches!(mode, NoSolids | NoSolidsExceptForSolids) {
        return Some(mode.allows(shot.air, false, false));
    }
    // Schematicannon checks both displaced cells together and the proposed
    // primary's redstone conduction, not its collision support faces.
    let old_primary = world.redstone_conductor(shot.at)?;
    let old_secondary = match shot.other {
        Some((other, _)) => world.redstone_conductor(other)?,
        None => false,
    };
    let solid_before = old_primary || old_secondary;
    let solid_after = if solid_before && mode == NoSolidsExceptForSolids {
        moddedmc_api::content::state_properties::redstone_conductor(shot.state)?
    } else {
        false
    };
    Some(mode.allows(false, solid_after, solid_before))
}

enum Supplies {
    Ready,
    Missing,
    More,
}

fn pay_supplies(
    world: World<'_>,
    pos: Pos,
    shot: &plan::Shot,
    machine: &Machine,
    saved: &mut SavedFeed,
    feed: &mut Feed,
) -> Option<Supplies> {
    let mut first = None;
    let mut more = false;
    for (item, amount) in &shot.items {
        let need = amount.checked_sub(feed.reserved(item)?)?;
        if need == 0 {
            continue;
        }
        let Some(payment) = attached(world, pos, item, need) else {
            return Some(Supplies::Missing);
        };
        more |= first.is_some() || payment.len() > 1;
        if first.is_none() {
            first = payment.into_iter().next();
        }
    }
    if let Some(part) = first {
        // Check every distinct requirement first, then settle from one current
        // native slot. A second slot must be read again on the next visit.
        feed.reserve(&part.moved);
        feed.aim_at(shot.at);
        if !part.compare(world, pos, machine, saved, feed.clone())? {
            return None;
        }
    }
    Some(if more {
        Supplies::More
    } else {
        Supplies::Ready
    })
}

#[allow(clippy::too_many_arguments)]
fn run_glue(
    world: World<'_>,
    pos: Pos,
    now: i64,
    machine: &Machine,
    saved: &mut SavedFeed,
    mut feed: Feed,
    glue: crate::glue::GlueBox,
    creative: bool,
) -> Option<()> {
    let flight = Flight::entity(pos, glue, now)?;
    let at = flight.position();
    feed.aim_at(at);
    if !feed.pending.is_empty() {
        refund(world, pos, machine, saved, feed)?;
        return Some(());
    }
    // No charge before a loaded target and the paid publication capability.
    block_output::require_archive_marker().ok()?;
    if world.block_state(at).is_none() {
        commit_progress(world, pos, machine, saved, feed)?;
        return Some(());
    }
    let debit = if creative {
        None
    } else {
        containers::require_guarded_archive_wear().ok()?;
        let Some(tool) = glue_tool(world, pos) else {
            if machine.data.skip_missing {
                let index = usize::try_from(feed.index).ok()?;
                next_cell(&mut feed, index)?;
            }
            commit_progress(world, pos, machine, saved, feed)?;
            return Some(());
        };
        Some(tool)
    };
    let index = usize::try_from(feed.index).ok()?;
    next_cell(&mut feed, index)?;
    feed.flights.push(flight);
    feed.fuel = if creative {
        0
    } else {
        feed.fuel.checked_sub(1)?
    };
    let committed = if let Some(debit) = debit {
        debit.wear(world, pos, machine, saved, feed)?
    } else {
        commit_progress(world, pos, machine, saved, feed)?
    };
    if committed {
        super::watch_flight(world, pos, true);
        super::visual::draw(world, pos, now, &saved.feed());
        sound(world, pos, "minecraft:entity.generic.explode", 0.1, 1.1);
    }
    Some(())
}

fn run(world: World<'_>, pos: Pos, now: i64) -> Option<()> {
    let mut machine = Machine::read(world, pos)?;
    if !machine.data.running && machine.data.powder.is_none() {
        return None;
    }
    let mut saved = SavedFeed::read(world, pos)?;
    let mut feed = saved.feed();
    let creative = creative(world, pos);
    if feed.flights.len() >= MAX_IN_FLIGHT || (feed.finishing && !feed.flights.is_empty()) {
        // The deferred phase checks attachment support, so the ordinary
        // flights must actually arrive before starting it.
        return None;
    }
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
    // A stale imported Running bit must never give an empty export a shot.
    if plan.world_empty() || !plan.near(pos) {
        return None;
    }
    let content = *crate::CONTENT.get()?;
    let tags = moddedmc_api::tags::require().ok()?;
    let start = usize::try_from(feed.index).ok()?;
    if feed.printing_entities {
        if start < plan.template.glue.len() {
            return run_glue(
                world,
                pos,
                now,
                &machine,
                &mut saved,
                feed,
                plan.glue(start)?,
                creative,
            );
        }
        if start != plan.template.glue.len() {
            return None;
        }
    }
    let end = if feed.printing_entities {
        start
    } else {
        plan.size().min(start.saturating_add(SEARCH_LIMIT))
    };
    for index in start..end {
        let shot = plan.shot_in_phase(content, index, tags, feed.finishing);
        let choice = shot.as_ref().map_or(Choice::Skip, |shot| {
            target(world, pos, shot, machine.data.replace)
        });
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
                feed.aim_at(shot?.at);
                if commit_progress(world, pos, &machine, &mut saved, feed)? {
                    super::visual::draw(world, pos, now, &saved.feed());
                }
                return None;
            }
            Choice::Shoot(before) => before,
        };
        let shot = shot?;
        if creative && !feed.pending.is_empty() {
            refund(world, pos, &machine, &mut saved, feed)?;
            return None;
        }
        if !creative {
            match pay_supplies(world, pos, &shot, &machine, &mut saved, &mut feed)? {
                Supplies::Ready => (),
                Supplies::More => {
                    super::visual::draw(world, pos, now, &feed);
                    return None;
                }
                Supplies::Missing => {
                    if machine.data.skip_missing {
                        next_cell(&mut feed, index)?;
                        if !feed.pending.is_empty() {
                            refund(world, pos, &machine, &mut saved, feed)?;
                            return None;
                        }
                        continue;
                    }
                    feed.aim_at(shot.at);
                    if !feed.pending.is_empty() {
                        refund(world, pos, &machine, &mut saved, feed)?;
                    } else if commit_progress(world, pos, &machine, &mut saved, feed)? {
                        super::visual::draw(world, pos, now, &saved.feed());
                    }
                    return None;
                }
            }
        }
        let materials = std::mem::take(&mut feed.pending);
        let flight = Flight::new(pos, &shot, before, now, materials)?;
        feed.aim_at(shot.at);
        feed.flights.push(flight);
        next_cell(&mut feed, index)?;
        feed.fuel = if creative {
            0
        } else {
            feed.fuel.checked_sub(1)?
        };
        if commit_progress(world, pos, &machine, &mut saved, feed)? {
            super::watch_flight(world, pos, true);
            super::visual::draw(world, pos, now, &saved.feed());
            sound(world, pos, "minecraft:entity.generic.explode", 0.1, 1.1);
        }
        return None;
    }
    if !feed.printing_entities && end != plan.size() {
        commit_progress(world, pos, &machine, &mut saved, feed)?;
    } else if !feed.printing_entities && !feed.finishing && plan.has_finishing_blocks(tags) {
        feed.start_finishing();
        commit_progress(world, pos, &machine, &mut saved, feed)?;
    } else if !feed.printing_entities && !plan.template.glue.is_empty() {
        if feed.flights.is_empty() {
            feed.start_entities();
            commit_progress(world, pos, &machine, &mut saved, feed)?;
        }
    } else if feed.flights.is_empty() && machine.data.empty_schematics < 64 {
        feed.finish();
        machine.data.empty_schematics += 1;
        machine.data.schematic = None;
        machine.data.checklist_due = 0;
        machine.data.running = false;
        machine.data.finished = true;
        saved.set(feed);
        if machine.with_feed(world, pos, &saved)? {
            if machine.data.replace == plan::Replace::IncludeAir {
                plan.wake_boundary_water(world);
            }
            super::watch_checklist(world, pos, 0);
            super::visual::draw(world, pos, now, &saved.feed());
            sound(world, pos, "minecraft:block.note_block.bell", 1.0, 0.7);
        }
    }
    Some(())
}
