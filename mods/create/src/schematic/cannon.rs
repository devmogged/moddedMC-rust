//! Material-fed printing from an ordinary deployed Survival Schematic.
mod checklist;
mod evaporation;
mod execution;
mod flight;
mod menu;
mod placement;
mod plan;
mod storage;
mod visual;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_output::{self, BreakDecision, NonPlayerBreak, PlayerBreak},
    content::{self, ContentEvent, World, WorldExtension},
    entities::{ENTITY_SNEAKING, Entity},
    interaction::{BlockUseResult, UseBlock},
};
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};
use storage::{Machine, SavedFeed};

pub(crate) const ID: &str = "create:schematicannon";
const FUEL: &str = "minecraft:gunpowder";
const BLANK: &str = "create:empty_schematic";

#[derive(Default)]
struct Watched {
    checklist: i64,
    paper_series: Option<Arc<checklist::PaperSeries>>,
    flying: bool,
}

static WATCHED: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Watched>>>> =
    LazyLock::new(Mutex::default);
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::containers::require_guarded_archive_transfer()?;
    block_output::require_archive_drops()?;
    moddedmc_api::saved_data::require()?;
    content::require()?.require_extension(WorldExtension::ContentEntityArchiveTransaction)?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    storage::register(registry)
}

pub(crate) fn is_cannon(state: u32) -> bool {
    static STATE: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *STATE.get_or_init(|| crate::CONTENT.get().and_then(|content| content.state(ID))) == Some(state)
}

pub(crate) fn click(player: &moddedmc_api::Player<'_>, action: &str) {
    menu::click(player, action);
}

pub(crate) fn use_block(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    menu::open(context)
}

pub(crate) fn player_placed(world: World<'_>, player: Entity<'_>, position: Pos, state: u32) {
    if !is_cannon(state) {
        return;
    }
    if let (Some(view), Some(mut machine)) = (player.view(), Machine::read(world, position)) {
        machine.data.default_yaw =
            visual::placement_yaw(view.yaw, player.flags() & ENTITY_SNEAKING != 0);
        let _ = machine.write(world, position);
    }
}

pub(super) fn watch_checklist(world: World<'_>, position: Pos, deadline: i64) {
    let mut all = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
    let watched = all
        .entry(world.id())
        .or_default()
        .entry(position)
        .or_default();
    watched.checklist = deadline;
    if deadline == 0 {
        watched.paper_series = None;
    }
    ACTIVE.store(true, Ordering::Relaxed);
}

pub(super) fn watch_flight(world: World<'_>, position: Pos, flying: bool) {
    let mut all = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
    all.entry(world.id())
        .or_default()
        .entry(position)
        .or_default()
        .flying = flying;
    ACTIVE.store(true, Ordering::Relaxed);
}

pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    if !ACTIVE.load(Ordering::Relaxed) && !events.iter().any(|event| is_cannon(event.state)) {
        return;
    }
    let printer_step = time.is_multiple_of(u64::from(storage::settings().delay) + 1);
    let now = world.game_time().unwrap_or_default();
    let updates = events
        .iter()
        .map(|event| {
            let watched = if event.reason == content::UNLOADED || !is_cannon(event.state) {
                None
            } else {
                let machine = Machine::read(world, event.position);
                let checklist = machine.as_ref().map_or(0, |m| m.data.checklist_due);
                let yaw = machine.map_or(0.0, |m| m.data.default_yaw);
                let saved = SavedFeed::read(world, event.position);
                let feed = saved.as_ref().map(SavedFeed::feed).unwrap_or_default();
                let flying = !feed.flights.is_empty();
                visual::loaded(world, event.position, yaw, now, &feed);
                Some(Watched {
                    checklist,
                    paper_series: None,
                    flying,
                })
            };
            (event.position, watched)
        })
        .collect::<Vec<_>>();
    let (due, hidden) = {
        let mut all = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
        let live = all.entry(world.id()).or_default();
        let mut hidden = Vec::new();
        for (position, watched) in updates {
            if let Some(mut watched) = watched {
                if watched.checklist > 0 {
                    watched.paper_series = live
                        .get_mut(&position)
                        .and_then(|old| old.paper_series.take());
                }
                live.insert(position, watched);
            } else if let Some(watched) = live.remove(&position) {
                hidden.push((position, watched.flying));
            }
        }
        let ready = live
            .iter()
            .filter_map(|(&pos, watched)| {
                let paper = watched.checklist > 0 && watched.checklist <= now;
                (printer_step || paper || watched.flying).then(|| {
                    let series = if paper {
                        watched.paper_series.clone()
                    } else {
                        None
                    };
                    (pos, paper, watched.flying, series)
                })
            })
            .collect::<Vec<_>>();
        if live.is_empty() {
            all.remove(&world.id());
        }
        ACTIVE.store(!all.is_empty(), Ordering::Relaxed);
        (ready, hidden)
    };
    for (position, flying) in hidden {
        visual::clear(world, position);
        if flying {
            flight::draw(world, position, now, &[]);
        }
    }
    for (position, paper, flying, series) in due {
        if world.entity_ticking(position) != Some(true) {
            continue;
        }
        if paper && let Some(mut machine) = Machine::read(world, position) {
            if let Some(result) = checklist::finish(world, position, &mut machine, series) {
                let mut all = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(watched) = all
                    .get_mut(&world.id())
                    .and_then(|live| live.get_mut(&position))
                {
                    watched.checklist = machine.data.checklist_due;
                    watched.paper_series = match result {
                        checklist::PaperResult::Closed => None,
                        checklist::PaperResult::Continuing(next) => Some(next),
                    };
                }
            } else {
                watch_checklist(world, position, now.saturating_add(5));
            }
        }
        if flying && execution::tick_flights(world, position, now) == Some(false) {
            watch_flight(world, position, false);
        }
        if printer_step {
            execution::tick(world, position, now);
        }
    }
}

fn remove(
    world: World<'_>,
    pos: Pos,
    machine: Machine,
    mut drops: Vec<Vec<u8>>,
    contents: bool,
) -> Option<BreakDecision> {
    let mut save = SavedFeed::read(world, pos)?;
    let archived = save.contains();
    if contents {
        drops.extend(machine.data.contents()?);
        drops.extend(save.parts());
        for shot in save.feed().flights {
            drops.extend(shot.stacks());
        }
    }
    save.erase();
    let bytes = save.bytes()?;
    let air = crate::CONTENT.get()?.state("minecraft:air")?;
    let stacks = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let result = block_output::require().ok()?.break_cells(
        world,
        &[block_output::CellEdit {
            position: pos,
            state: machine.before.state,
            incarnation: machine.before.incarnation,
            expected: Some(&machine.before.nbt),
            replacement_state: air,
            replacement: None,
        }],
        0,
        &stacks,
        archived.then(|| save.edit(&bytes)),
    );
    Some(if result {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    })
}

pub(crate) fn player_break(event: &PlayerBreak<'_>) -> Option<BreakDecision> {
    if !is_cannon(event.state) {
        return None;
    }
    let action = || {
        if !event.allowed {
            return Some(BreakDecision::Denied);
        }
        let world = event.world;
        let pos = event.position;
        let machine = Machine::read(world, pos)?;
        let creative = moddedmc_api::mobs::require()
            .ok()?
            .game_mode(event.player)?
            == 1;
        let drops = if event.drop_block && !creative {
            let tool = event
                .player
                .player_inventory_stack(event.player.player_selected_slot()?);
            world.block_drops(pos, tool.as_deref())?
        } else {
            vec![]
        };
        remove(world, pos, machine, drops, true)
    };
    Some(action().unwrap_or(BreakDecision::Denied))
}

pub(crate) fn non_player_break(event: &NonPlayerBreak<'_>) -> Option<BreakDecision> {
    if !is_cannon(event.state) {
        return None;
    }
    let action = || {
        let machine = Machine::read(event.world, event.position)?;
        let drops = if event.drop_items {
            event.drops_at(event.position, event.state)?
        } else {
            vec![]
        };
        remove(
            event.world,
            event.position,
            machine,
            drops,
            event.drop_items,
        )
    };
    Some(action().unwrap_or(BreakDecision::Denied))
}
