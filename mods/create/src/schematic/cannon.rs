//! Material-fed printing from the unturned ordinary Survival Schematic.
mod checklist;
mod execution;
mod menu;
mod placement;
mod plan;
mod storage;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_output::{self, BreakDecision, NonPlayerBreak, PlayerBreak},
    content::{self, ContentEvent, World, WorldExtension},
    interaction::{BlockUseResult, UseBlock},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};
use storage::{Machine, SavedFeed};

pub(crate) const ID: &str = "create:schematicannon";
const FUEL: &str = "minecraft:gunpowder";
const BLANK: &str = "create:empty_schematic";

static WATCHED: LazyLock<Mutex<HashMap<usize, HashMap<Pos, i64>>>> = LazyLock::new(Mutex::default);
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

pub(super) fn watch_checklist(world: World<'_>, position: Pos, deadline: i64) {
    let mut all = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
    all.entry(world.id())
        .or_default()
        .insert(position, deadline);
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
            let paper = (event.reason != content::UNLOADED && is_cannon(event.state))
                .then(|| Machine::read(world, event.position).map_or(0, |m| m.data.checklist_due));
            (event.position, paper)
        })
        .collect::<Vec<_>>();
    let due = {
        let mut all = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
        let live = all.entry(world.id()).or_default();
        for (position, paper) in updates {
            if let Some(deadline) = paper {
                live.insert(position, deadline);
            } else {
                live.remove(&position);
            }
        }
        let ready = live
            .iter()
            .filter_map(|(&pos, &deadline)| {
                let paper = deadline > 0 && deadline <= now;
                (printer_step || paper).then_some((pos, paper))
            })
            .collect::<Vec<_>>();
        if live.is_empty() {
            all.remove(&world.id());
        }
        ACTIVE.store(!all.is_empty(), Ordering::Relaxed);
        ready
    };
    for (position, paper) in due {
        if world.entity_ticking(position) != Some(true) {
            continue;
        }
        if paper && let Some(mut machine) = Machine::read(world, position) {
            let next = if checklist::finish(world, position, &mut machine) == Some(true) {
                machine.data.checklist_due
            } else {
                now.saturating_add(5)
            };
            watch_checklist(world, position, next);
        }
        if printer_step {
            execution::tick(world, position);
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
