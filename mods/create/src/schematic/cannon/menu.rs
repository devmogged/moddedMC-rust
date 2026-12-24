use super::{
    FUEL, checklist, execution, is_cannon,
    plan::{Plan, Replace},
    storage::{self, Machine, SavedFeed},
    watch_checklist,
};
use crate::{
    belt_inventory::{count, with_count},
    processing_recipes::item_id,
};
use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    content::World,
    entities::Entity,
    interaction::{BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

const PREFIX: &str = "create:schematicannon/";
static NEXT: AtomicU64 = AtomicU64::new(1);
static OPEN: LazyLock<Mutex<HashMap<[u8; 16], Window>>> = LazyLock::new(Mutex::default);

struct Window {
    nonce: u64,
    position: Pos,
    world: usize,
    incarnation: u64,
    expiry: u64,
}

fn accessible(world: World<'_>, player: Entity<'_>, pos: Pos) -> bool {
    player.may_build()
        && crate::CONTAINERS
            .get()
            .is_some_and(|api| api.player_may_access(world, player, pos))
}

pub(super) fn open(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !is_cannon(ctx.state) || ctx.sneaking {
        return None;
    }
    if !ctx.main_hand {
        return Some(BlockUseResult::Consume);
    }
    let entity = ctx.player?;
    let player = entity.as_player()?;
    let machine = Machine::read(ctx.world, ctx.position)?;
    show(&player, entity, ctx.world, ctx.position, &machine);
    Some(BlockUseResult::Consume)
}

fn replace_label(replace: Replace) -> &'static str {
    match replace {
        Replace::NoSolids => "Do not replace solids",
        Replace::NoSolidsExceptForSolids => "Replace solids with solids",
        Replace::AnyBlock => "Replace any with blocks",
        Replace::IncludeAir => "Replace with air too",
    }
}

fn show(player: &Player<'_>, entity: Entity<'_>, world: World<'_>, pos: Pos, machine: &Machine) {
    if !accessible(world, entity, pos) {
        return;
    }
    let Some(owner) = moddedmc_api::mobs::require()
        .ok()
        .and_then(|api| api.uuid(entity))
    else {
        return;
    };
    let Some(saved) = SavedFeed::read(world, pos) else {
        return;
    };
    let feed = saved.feed();
    let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    {
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, window| window.expiry > now);
        open.insert(
            owner,
            Window {
                nonce,
                position: pos,
                world: world.id(),
                incarnation: machine.before.incarnation,
                expiry: now.saturating_add(1_200),
            },
        );
    }

    let plan = machine.data.schematic.as_ref().and_then(Plan::read);
    let mut buttons = Vec::new();
    let mut button = |label: &str, op: &str| {
        buttons.push(MenuButton {
            label: label.into(),
            action: format!("{PREFIX}{nonce}/{op}"),
            tooltip: String::new(),
        })
    };
    if machine.data.schematic.is_some() {
        if machine.data.running {
            button("Pause", "pause");
        } else {
            button("Play", "play");
        }
        if machine.data.running || feed.in_progress() || !feed.pending.is_empty() {
            button("Stop", "stop");
        } else {
            button("Take Schematic", "take");
        }
    } else {
        button("Load Held Schematic", "load");
    }
    if machine.data.empty_schematics > 0 {
        button("Take Empty Schematic", "output");
    }
    if let Some(powder) = machine.data.powder.as_ref() {
        button(&format!("Take Gunpowder ({})", count(powder)), "take-fuel");
    }
    if entity
        .player_selected_slot()
        .and_then(|slot| entity.player_inventory_item(slot))
        .as_deref()
        == Some(FUEL)
    {
        button("Load Held Gunpowder", "fuel");
    }
    let held = entity
        .player_selected_slot()
        .and_then(|slot| entity.player_inventory_item(slot));
    if matches!(
        held.as_deref(),
        Some(checklist::BOOK | checklist::WRITTEN | checklist::CLIPBOARD)
    ) {
        button("Load Held Book or Clipboard", "paper");
    }
    if machine.data.checklist_in.is_some() {
        button("Take Unprinted Book or Clipboard", "take-paper");
    }
    if machine.data.checklist_out.is_some() {
        button("Take Material Checklist", "take-checklist");
    }
    let replace = machine.data.replace;
    button(&format!("Mode: {}", replace_label(replace)), "mode");
    button(
        if machine.data.skip_missing {
            "Skip Missing: On"
        } else {
            "Skip Missing: Off"
        },
        "skip",
    );

    let status: &str = if machine.data.expired {
        "Schematic expired"
    } else if machine.data.finished {
        "Finished"
    } else if machine.data.running && feed.fuel == 0 {
        "Waiting for Gunpowder"
    } else if machine.data.running {
        "Printing or waiting for materials"
    } else if machine.data.schematic.is_some() {
        "Ready or paused"
    } else {
        "Idle"
    };
    let body = match plan {
        Some(plan) => format!(
            "{} · {status}\nPosition: {}/{} · Shots: {}",
            plan.name,
            feed.index,
            plan.size(),
            feed.fuel
        ),
        None => format!("{status}\nShots: {}", feed.fuel),
    };
    player.show_menu(&Menu {
        title: "Schematicannon".into(),
        body,
        buttons,
    });
}

pub(super) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op)) = action.strip_prefix(PREFIX).and_then(|s| s.split_once('/')) else {
        return;
    };
    let Ok(nonce) = nonce.parse::<u64>() else {
        return;
    };
    let _ = player.with_entity_context(|world, entity| {
        let Some(owner) = moddedmc_api::mobs::require()
            .ok()
            .and_then(|api| api.uuid(entity))
        else {
            return;
        };
        let window = {
            let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
            if !open.get(&owner).is_some_and(|w| {
                w.nonce == nonce && w.world == world.id() && w.expiry > moddedmc_api::tick_count()
            }) {
                return;
            }
            open.remove(&owner)
        };
        let Some(win) = window else { return };
        let pos = win.position;
        if !accessible(world, entity, pos) {
            return;
        }
        let Some(machine) =
            Machine::read(world, pos).filter(|m| m.before.incarnation == win.incarnation)
        else {
            return;
        };
        let _ = apply(world, entity, pos, machine, op);
        if let Some(fresh) =
            Machine::read(world, pos).filter(|m| m.before.incarnation == win.incarnation)
        {
            watch_checklist(world, pos, fresh.data.checklist_due);
            show(player, entity, world, pos, &fresh);
        }
    });
}

fn apply(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    mut machine: Machine,
    op: &str,
) -> Option<()> {
    match op {
        "load" | "fuel" | "paper" => insert(world, player, pos, &mut machine, op),
        "take" | "take-fuel" | "output" | "take-paper" | "take-checklist" => {
            take(world, player, pos, &mut machine, op)
        }
        "play" => {
            let plan = Plan::read(machine.data.schematic.as_ref()?)?;
            if machine.data.running {
                return None;
            }
            if plan.world_empty() {
                return expire_empty(world, pos, &mut machine);
            }
            if !plan.near(pos) {
                return None;
            }
            machine.data.running = true;
            machine.data.finished = false;
            machine.write(world, pos)?.then_some(())
        }
        "pause" => {
            machine.data.running = false;
            machine.write(world, pos)?.then_some(())
        }
        "stop" => {
            let mut saved = SavedFeed::read(world, pos)?;
            let mut next = saved.feed();
            if !next.pending.is_empty()
                && !execution::refund(world, pos, &machine, &mut saved, next.clone())?
            {
                return None;
            }
            next.finish();
            next.pending.clear();
            saved.set(next);
            machine.data.running = false;
            if !machine.with_feed(world, pos, &saved)? {
                return None;
            }
            super::visual::draw(
                world,
                pos,
                world.game_time().unwrap_or_default(),
                &saved.feed(),
            );
            Some(())
        }
        "mode" => {
            machine.data.replace = match machine.data.replace {
                Replace::NoSolids => Replace::NoSolidsExceptForSolids,
                Replace::NoSolidsExceptForSolids => Replace::AnyBlock,
                Replace::AnyBlock => Replace::IncludeAir,
                Replace::IncludeAir => Replace::NoSolids,
            };
            machine.write(world, pos)?.then_some(())
        }
        "skip" => {
            machine.data.skip_missing = !machine.data.skip_missing;
            machine.write(world, pos)?.then_some(())
        }
        _ => None,
    }
}

fn stage_empty_expiry(world: World<'_>, pos: Pos, machine: &mut Machine) -> Option<()> {
    let feed = SavedFeed::read(world, pos)?.feed();
    if feed.in_progress()
        || !feed.pending.is_empty()
        || !feed.flights.is_empty()
        || machine.data.empty_schematics >= 64
    {
        return None;
    }
    // The release initializes even before Play and expires a truly empty
    // input before any target, fuel, book, or flight decision. The caller
    // publishes this with the exact paid inventory/Block Entity compare.
    machine.data.schematic = None;
    machine.data.running = false;
    machine.data.finished = false;
    machine.data.expired = true;
    machine.data.empty_schematics += 1;
    machine.data.checklist_due = 0;
    Some(())
}

fn expire_empty(world: World<'_>, pos: Pos, machine: &mut Machine) -> Option<()> {
    stage_empty_expiry(world, pos, machine)?;
    machine.write(world, pos)?.then_some(())
}

fn insert(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    machine: &mut Machine,
    op: &str,
) -> Option<()> {
    if op == "load" {
        super::super::archive::locked(|| insert_inner(world, player, pos, machine, op))
    } else {
        insert_inner(world, player, pos, machine, op)
    }
}

fn insert_inner(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    machine: &mut Machine,
    op: &str,
) -> Option<()> {
    let slot = player.player_selected_slot()?;
    let bytes = player.player_inventory_stack(slot)?;
    let held = fastnbt::from_bytes::<Value>(&bytes).ok()?;
    let n = count(&held);
    if n <= 0 {
        return None;
    }
    let leaving = if op == "fuel" {
        if item_id(&held) != Some(FUEL) {
            return None;
        }
        let existing = machine.data.powder.as_ref();
        if existing.is_some_and(|powder| with_count(powder, 1) != with_count(&held, 1)) {
            return None;
        }
        let current = existing.map_or(0, count);
        let moved = n.min(64 - current);
        if moved <= 0 {
            return None;
        }
        machine.data.powder = Some(with_count(&held, current + moved));
        n - moved
    } else if op == "paper" {
        if !checklist::medium(&held) {
            return None;
        }
        let existing = machine.data.checklist_in.as_ref();
        if existing.is_some_and(|old| with_count(old, 1) != with_count(&held, 1)) {
            return None;
        }
        let current = existing.map_or(0, count);
        let moved = n.min(checklist::stack_capacity(&held) - current);
        if moved <= 0 {
            return None;
        }
        machine.data.checklist_in = Some(with_count(&held, current + moved));
        n - moved
    } else {
        if machine.data.schematic.is_some() || n != 1 {
            return None;
        }
        // Validate the actual carried item before resolving a named source.
        // During this paid initial load no same-owner upload can replace the
        // resolved source before the player/cell exchange commits.
        Plan::read(&held)?;
        let mut loaded = held.clone();
        let present = super::super::archive::refresh(world, &mut loaded)?;
        let plan = Plan::read(&loaded)?;
        if !present || plan.world_empty() {
            stage_empty_expiry(world, pos, machine)?;
        } else {
            machine.data.schematic = Some(loaded);
            machine.data.finished = false;
            machine.data.expired = false;
        }
        0
    };
    let replacement = if leaving == 0 {
        vec![]
    } else {
        fastnbt::to_bytes(&with_count(&held, leaving)).ok()?
    };
    transfer(
        world,
        player,
        pos,
        machine,
        SlotEdit {
            slot,
            expected: &bytes,
            replacement: &replacement,
        },
    )
}

/// One paid output gesture withdraws a legal native prefix and retains the
/// exact aggregate remainder in the same block/slot compare.
fn take_checklist(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    machine: &mut Machine,
) -> Option<()> {
    let output = checklist::canonical_output(machine.data.checklist_out.as_ref()?);
    let available = checklist::output_count(&output)?;
    let maximum = checklist::stack_capacity(&output);
    let unit = with_count(&output, 1);
    let mut vacant = None;
    let mut chosen = None;
    for slot in 0..36 {
        let Some(raw) = player
            .player_inventory_stack(slot)
            .filter(|b| !b.is_empty())
        else {
            vacant = vacant.or(Some(slot));
            continue;
        };
        let Ok(held) = fastnbt::from_bytes::<Value>(&raw) else {
            continue;
        };
        let n = count(&held);
        if (1..maximum).contains(&n) && with_count(&held, 1) == unit {
            chosen = Some((slot, raw, n));
            break;
        }
    }
    let (slot, expected, current) = chosen.or_else(|| vacant.map(|slot| (slot, Vec::new(), 0)))?;
    let paid = available.min(maximum - current);
    if paid <= 0 {
        return None;
    }
    let remaining = available - paid;
    let replacement = fastnbt::to_bytes(&with_count(&output, current + paid)).ok()?;
    machine.data.checklist_out = (remaining > 0).then(|| with_count(&output, remaining));
    transfer(
        world,
        player,
        pos,
        machine,
        SlotEdit {
            slot,
            expected: &expected,
            replacement: &replacement,
        },
    )
}

fn take(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    machine: &mut Machine,
    op: &str,
) -> Option<()> {
    if op == "take-checklist" {
        return take_checklist(world, player, pos, machine);
    }
    let stack = match op {
        "take" => {
            let feed = SavedFeed::read(world, pos)?.feed();
            if machine.data.running || feed.in_progress() || !feed.pending.is_empty() {
                return None;
            }
            machine.data.schematic.take()?
        }
        "take-fuel" => machine.data.powder.take()?,
        "take-paper" => machine.data.checklist_in.take()?,
        "output" => {
            let n = machine.data.empty_schematics;
            if n == 0 {
                return None;
            }
            machine.data.empty_schematics = 0;
            machine.data.expired = false;
            fastnbt::from_bytes::<Value>(&storage::blank(n)?).ok()?
        }
        _ => return None,
    };
    let n = count(&stack);
    let nbt = fastnbt::to_bytes(&stack).ok()?;
    // Check existing compatible slots first; if they cannot hold the whole
    // result, use the first empty slot. A full inventory leaves it in the Cannon.
    let mut empty = None;
    for slot in 0..36 {
        let Some(raw) = player
            .player_inventory_stack(slot)
            .filter(|b| !b.is_empty())
        else {
            empty = empty.or(Some(slot));
            continue;
        };
        if op == "take" {
            continue;
        }
        let Ok(item) = fastnbt::from_bytes::<Value>(&raw) else {
            continue;
        };
        if with_count(&item, 1) != with_count(&stack, 1)
            || count(&item) + n > checklist::stack_capacity(&item)
        {
            continue;
        }
        let replacement = fastnbt::to_bytes(&with_count(&item, count(&item) + n)).ok()?;
        return transfer(
            world,
            player,
            pos,
            machine,
            SlotEdit {
                slot,
                expected: &raw,
                replacement: &replacement,
            },
        );
    }
    transfer(
        world,
        player,
        pos,
        machine,
        SlotEdit {
            slot: empty?,
            expected: &[],
            replacement: &nbt,
        },
    )
}

fn transfer(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    machine: &mut Machine,
    slot: SlotEdit<'_>,
) -> Option<()> {
    if machine.data.checklist_in.is_none() || machine.data.schematic.is_none() {
        machine.data.checklist_due = 0;
    } else if machine.data.checklist_due == 0 {
        machine.data.checklist_due = checklist::deadline(world)?;
    }
    let replacement = machine.bytes()?;
    player_transactions::require()
        .ok()?
        .compare(
            world,
            player,
            &[slot],
            Some(BlockEntityEdit {
                position: pos,
                expected: &machine.before,
                replacement: &replacement,
            }),
        )
        .then_some(())
}
