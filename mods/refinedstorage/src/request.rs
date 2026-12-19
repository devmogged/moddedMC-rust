//! The v3.2.1 autocrafting request screen (`AutocraftingPreviewScreen`): the
//! amount with its increments, the calculated preview, Max and Start.

use super::{Digital, Runtime, Stack, autocrafting, decorated, graph, patterns, task};
use moddedmc_api::{Pos, content::World, inventory_menu::Control};

/// `withIncrementsBottom(-1, -10, -64)` and `withIncrementsTop(1, 10, 64)`.
const INCREMENTS: [(usize, i64); 6] = [(0, -64), (1, -10), (2, -1), (6, 1), (7, 10), (8, 64)];
pub const AMOUNT: u64 = 1100;
pub const MAX: u64 = 1110;
pub const START: u64 = 1111;
const RESOURCE_SLOT: usize = 4;
const PREVIEW_SLOTS: std::ops::Range<usize> = 9..45;
const MAX_SLOT: usize = 45;
const START_SLOT: usize = 49;

/// The network's view of a request: its patterns and what it stores.
fn network<'w>(
    api: Runtime,
    world: World<'w>,
    site: Pos,
) -> Option<(super::Patterns<'w>, task::List<autocrafting::Resource>)> {
    let net = graph(api, world, site).ok()?;
    let repository = patterns(api, world, &net, true);
    let stored = Digital {
        api,
        world,
        net: &net,
    }
    .stored()?;
    Some((repository, stored))
}

fn shown(item: &Stack, count: u64, lore: &[String], glint: bool) -> Option<Vec<u8>> {
    let mut item = item.clone();
    item.count = u32::try_from(count.clamp(1, 64)).ok()?;
    decorated(&item, None, lore, glint)
}

/// Fills the menu; the title is the screen's.
pub fn build(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    resource: &Stack,
    amount: u64,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let (repository, stored) = network(api, world, site)?;
    let preview = task::calculate_preview(
        &repository,
        &stored,
        &autocrafting::Resource::Item(resource.clone()),
        amount,
    );
    for (n, (slot, step)) in INCREMENTS.iter().enumerate() {
        let (pane, name) = if *step < 0 {
            ("minecraft:red_stained_glass_pane", step.to_string())
        } else {
            ("minecraft:lime_stained_glass_pane", format!("+{step}"))
        };
        slots[*slot] = Stack::of(pane).and_then(|pane| decorated(&pane, Some(&name), &[], false));
        controls.push(Control {
            slot: *slot as u8,
            tag: AMOUNT + n as u64,
        });
    }
    slots[RESOURCE_SLOT] = shown(resource, amount, &[], false);
    let listed: Vec<_> = match preview.kind {
        task::PreviewType::CycleDetected => preview
            .outputs_of_pattern_with_cycle
            .iter()
            .filter_map(|(item, count)| shown(&item.icon(*count)?, *count, &[], false))
            .collect(),
        _ => preview
            .items
            .iter()
            .filter_map(|item| {
                let lines: Vec<String> = [
                    ("Available", item.available),
                    ("To craft", item.to_craft),
                    ("Missing", item.missing),
                ]
                .into_iter()
                .filter(|(_, count)| *count > 0)
                .map(|(label, count)| format!("{label}: {count}"))
                .collect();
                let count = item.to_craft.max(item.available).max(item.missing);
                shown(&item.resource.icon(count)?, count, &lines, item.missing > 0)
            })
            .collect(),
    };
    for (slot, item) in PREVIEW_SLOTS.zip(listed) {
        slots[slot] = Some(item);
    }
    slots[MAX_SLOT] =
        Stack::of("minecraft:hopper").and_then(|max| decorated(&max, Some("Max"), &[], false));
    controls.push(Control {
        slot: MAX_SLOT as u8,
        tag: MAX,
    });
    let start = match preview.kind {
        task::PreviewType::Success => None,
        task::PreviewType::MissingResources => Some("There are missing resources."),
        task::PreviewType::CycleDetected => Some("A pattern cycle was detected!"),
        task::PreviewType::Overflow => Some("The request is too large to handle!"),
        task::PreviewType::NotAvailable => {
            Some("Autocrafting is currently handling other tasks. Please try again in a moment.")
        }
    };
    slots[START_SLOT] =
        match start {
            None => Stack::of("minecraft:lime_dye")
                .and_then(|go| decorated(&go, Some("Start"), &[], false)),
            Some(reason) => Stack::of("minecraft:barrier")
                .and_then(|no| decorated(&no, Some(reason), &[], false)),
        };
    if start.is_none() {
        controls.push(Control {
            slot: START_SLOT as u8,
            tag: START,
        });
    }
    Some(format!("Autocrafting - {amount}"))
}

/// The amount an increment or Max sets; `None` for other tags.
pub fn amount(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    resource: &Stack,
    amount: u64,
    tag: u64,
) -> Option<u64> {
    if tag == MAX {
        let (repository, stored) = network(api, world, site)?;
        let max = task::max_amount(
            &repository,
            &stored,
            &autocrafting::Resource::Item(resource.clone()),
        );
        return Some(max.max(1));
    }
    let (_, step) = INCREMENTS.get(usize::try_from(tag.checked_sub(AMOUNT)?).ok()?)?;
    // `getMinAmount` is one item; going below it stays at one.
    Some(amount.saturating_add_signed(*step).max(1))
}

/// Starts the request as a task on the Autocrafter providing its root pattern.
pub fn start(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    resource: &Stack,
    amount: u64,
) -> Result<(), &'static str> {
    start_resource(
        api,
        world,
        site,
        autocrafting::Resource::Item(resource.clone()),
        amount,
    )
}

pub(crate) fn start_resource(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    resource: autocrafting::Resource,
    amount: u64,
) -> Result<(), &'static str> {
    let (repository, stored) = network(api, world, site).ok_or("Autocrafter unavailable")?;
    let plan = task::calculate_plan(&repository, &stored, &resource, amount)
        .ok_or("Missing resources for this craft")?;
    let provider = repository.providers[plan.root_pattern];
    let mut created = task::Task::new(&repository, plan);
    if !crate::fluid_processing::supports(&created) {
        return Err(
            "This fluid request needs one external pattern or a linear chain of exact item or fluid intermediates",
        );
    }
    created.id = autocrafting::new_task_id();
    created.started = autocrafting::now_millis();
    autocrafting::update(world, provider, |state| {
        state.add_task(created).then_some(())
    })
    .ok_or("Autocrafter task list is full")
}

/// Result of a typed automation request. An existing quantity sufficient for
/// this request is equivalent to making a new task for the status indicator.
#[derive(Clone, Copy)]
pub(crate) enum EnsureResult {
    Unavailable,
    Active,
    MissingResources,
}

/// Released ensureTask: subtract work already scheduled for the exact
/// resource, then attempt the deficit (or the largest craftable amount).
pub fn ensure(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &super::Network,
    resource: &Stack,
    amount: u64,
) {
    ensure_resource(
        api,
        world,
        site,
        net,
        &autocrafting::Resource::Item(resource.clone()),
        amount,
    );
}

pub(crate) fn ensure_resource(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &super::Network,
    key: &autocrafting::Resource,
    amount: u64,
) -> EnsureResult {
    let mut running = 0u64;
    for provider in super::autocrafters(net) {
        let Some(state) = autocrafting::load(world, provider) else {
            return EnsureResult::Unavailable;
        };
        for task in state.tasks {
            if !task.cancelled && task.state != task::TaskState::Completed && &task.resource == key
            {
                running = running.saturating_add(task.amount);
            }
        }
    }
    let deficit = amount.saturating_sub(running);
    if deficit == 0 {
        return EnsureResult::Active;
    }
    let Some((repository, stored)) = network(api, world, site) else {
        return EnsureResult::Unavailable;
    };
    if task::Repository::by_output(&repository, key).is_empty() {
        return EnsureResult::Unavailable;
    }
    let plan = task::calculate_plan(&repository, &stored, key, deficit).or_else(|| {
        let partial = task::max_amount(&repository, &stored, key).min(deficit);
        (partial > 0)
            .then(|| task::calculate_plan(&repository, &stored, key, partial))
            .flatten()
    });
    let Some(plan) = plan else {
        return EnsureResult::MissingResources;
    };
    let provider = repository.providers[plan.root_pattern];
    let mut created = task::Task::new(&repository, plan);
    if !crate::fluid_processing::supports(&created) {
        return EnsureResult::MissingResources;
    }
    created.id = autocrafting::new_task_id();
    created.started = autocrafting::now_millis();
    if autocrafting::update(world, provider, |state| {
        state.add_task(created).then_some(())
    })
    .is_some()
    {
        EnsureResult::Active
    } else {
        EnsureResult::MissingResources
    }
}
