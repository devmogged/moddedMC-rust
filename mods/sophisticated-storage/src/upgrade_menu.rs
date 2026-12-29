//! Shared live editor for installed upgrades with real menu slots.
//! One session, reachability, stale-view, commit and refresh policy for all panels.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    Player, Pos,
    content::World,
    crafting::{self, CookingKind},
    interaction,
    inventory_menu::{self, Access, Control, ManagedChange, ManagedSlots, Validity},
};

use crate::{
    API, MENU, STORAGE_ACCESS, View,
    cooking::{self, State},
    double_chests::Container,
    filter_menu, filters,
    inventory::{Compound, Inventory, decode_stack},
    jukebox, open_view,
    pages::{self, control_stack},
    stack_upgrades,
};

const FLAG: u64 = 3 << 62;
const SLOTS: usize = 27;
const INPUT: usize = 10;
const FUEL: usize = 19;
const OUTPUT: usize = 14;
const REAL: [usize; 3] = [INPUT, FUEL, OUTPUT];
const BACK: usize = 0;
const PREVIOUS: usize = 7;
const NEXT: usize = 8;
const ENABLED: usize = 18;
const XP: usize = 23;
const INPUT_FILTER: usize = 24;
const FUEL_FILTER: usize = 25;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> = LazyLock::new(Mutex::default);
static HAS_SESSIONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Cooking(CookingKind),
    Jukebox(jukebox::Tier),
}

impl Kind {
    pub(crate) fn of(upgrade: &Compound) -> Option<Self> {
        cooking::kind_for_upgrade(upgrade)
            .map(Self::Cooking)
            .or_else(|| jukebox::Tier::of(filters::item_id(upgrade)?).map(Self::Jukebox))
    }
}

pub(crate) struct Panel {
    pub(crate) title: &'static str,
    pub(crate) slots: Vec<Option<Vec<u8>>>,
    pub(crate) access: Vec<Access>,
    pub(crate) buttons: &'static [usize],
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Editor {
    view: View,
    index: u8,
    kind: Kind,
    id: u64,
}

impl Editor {
    fn anchor(self, tier: jukebox::Tier) -> jukebox::Anchor {
        jukebox::Anchor {
            view: self.view,
            index: self.index,
            tier,
        }
    }

    fn encode(self) -> [u8; View::CONTEXT_LEN + 10] {
        let mut bytes = [0; View::CONTEXT_LEN + 10];
        bytes[..View::CONTEXT_LEN].copy_from_slice(&self.view.encode());
        bytes[View::CONTEXT_LEN] = self.index;
        bytes[View::CONTEXT_LEN + 1] = match self.kind {
            Kind::Cooking(kind) => kind as u8,
            Kind::Jukebox(jukebox::Tier::Basic) => 3,
            Kind::Jukebox(jukebox::Tier::Advanced) => 4,
        };
        bytes[View::CONTEXT_LEN + 2..].copy_from_slice(&self.id.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (view, tail) = bytes.split_at_checked(View::CONTEXT_LEN)?;
        let &[index, kind, ref id @ ..] = tail else {
            return None;
        };
        let kind = match kind {
            0 => Kind::Cooking(CookingKind::Smelting),
            1 => Kind::Cooking(CookingKind::Smoking),
            2 => Kind::Cooking(CookingKind::Blasting),
            3 => Kind::Jukebox(jukebox::Tier::Basic),
            4 => Kind::Jukebox(jukebox::Tier::Advanced),
            _ => return None,
        };
        let id = u64::from_le_bytes(id.try_into().ok()?);
        is_editor(id).then_some(Self {
            view: View::decode(view)?,
            index,
            kind,
            id,
        })
    }
}

#[derive(Clone)]
struct Session {
    editor: Editor,
    bank: Option<u64>,
    world: usize,
    dimension: String,
    owner: String,
}

fn session(id: u64) -> Option<Session> {
    SESSIONS.lock().ok()?.get(&id).cloned()
}

pub(crate) fn is_editor(id: u64) -> bool {
    id & FLAG == FLAG
}

fn load(world: World<'_>, editor: Editor) -> Option<(Container, Inventory, Vec<Option<Compound>>)> {
    let container = Container::load(world, editor.view.position)?;
    if container.view(container.page(editor.view.page)?) != editor.view {
        return None;
    }
    let inventory = container.inventory()?;
    let upgrades = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    )?;
    let upgrade = upgrades.get(usize::from(editor.index))?.as_ref()?;
    if Kind::of(upgrade) != Some(editor.kind) {
        return None;
    }
    Some((container, inventory, upgrades))
}

fn access() -> [Access; SLOTS] {
    let mut access = [Access {
        take: false,
        insert: false,
    }; SLOTS];
    access[INPUT] = STORAGE_ACCESS;
    access[FUEL] = STORAGE_ACCESS;
    access[OUTPUT] = Access {
        take: true,
        insert: false,
    };
    access
}

fn panel(world: World<'_>, editor: Editor, upgrades: &[Option<Compound>]) -> Option<Panel> {
    let upgrade = upgrades.get(usize::from(editor.index))?.as_ref()?;
    let mut panel = match editor.kind {
        Kind::Jukebox(tier) => editor.anchor(tier).panel(world, upgrade)?,
        Kind::Cooking(kind) => {
            let automatic = cooking::automatic(upgrade);
            let xp_button = manual_experience(upgrade).is_none();
            Panel {
                title: cooking::title(kind, automatic),
                slots: render(&State::read(upgrade)?, automatic, xp_button)?,
                access: access().to_vec(),
                buttons: if xp_button {
                    &[ENABLED, XP, INPUT_FILTER, FUEL_FILTER]
                } else {
                    &[ENABLED]
                },
            }
        }
    };
    let slots = &mut panel.slots;
    slots[BACK] = Some(control_stack("minecraft:barrel", "Back to Storage")?);
    if upgrades
        .iter()
        .filter(|upgrade| filter_menu::editable(upgrade.as_ref()))
        .count()
        > 1
    {
        slots[PREVIOUS] = Some(control_stack("minecraft:arrow", "Previous Upgrade")?);
        slots[NEXT] = Some(control_stack("minecraft:arrow", "Next Upgrade")?);
    }
    Some(panel)
}

fn manual_experience(upgrade: &Compound) -> Option<inventory_menu::ManagedContentExperience> {
    if cooking::automatic(upgrade) {
        return None;
    }
    inventory_menu::require_managed_content_experience().ok()
}

fn render(state: &State, automatic: bool, xp_button: bool) -> Option<Vec<Option<Vec<u8>>>> {
    let mut slots = vec![None; SLOTS];
    for (index, stack) in REAL.into_iter().zip(&state.slots) {
        if let Some(stack) = stack {
            slots[index] = Some(fastnbt::to_bytes(stack).ok()?);
        }
    }
    slots[1] = Some(control_stack("minecraft:raw_iron", "Cooking Input")?);
    slots[2] = Some(control_stack("minecraft:coal", "Fuel")?);
    slots[5] = Some(control_stack("minecraft:iron_ingot", "Output (Take Only)")?);
    slots[11] = Some(control_stack(
        "minecraft:arrow",
        &format!("Cooking: {} ticks", state.progress),
    )?);
    slots[20] = Some(control_stack(
        if state.burn == 0 {
            "minecraft:charcoal"
        } else {
            "minecraft:blaze_powder"
        },
        &format!("Fuel: {} ticks left", state.burn),
    )?);
    slots[ENABLED] = Some(control_stack(
        if state.disabled {
            "minecraft:red_dye"
        } else {
            "minecraft:lime_dye"
        },
        if state.disabled {
            "Disabled"
        } else {
            "Enabled"
        },
    )?);
    if xp_button {
        slots[XP] = Some(control_stack(
            "minecraft:experience_bottle",
            &format!("Collect Stored XP ({:.2})", state.xp),
        )?);
    }
    if automatic {
        slots[INPUT_FILTER] = Some(control_stack("minecraft:hopper", "Ingredient Filter")?);
        slots[FUEL_FILTER] = Some(control_stack("minecraft:coal", "Fuel Filter")?);
    }
    Some(slots)
}

pub(crate) fn open(
    world: World<'_>,
    player: &Player<'_>,
    view: View,
    index: u8,
    kind: Kind,
) -> bool {
    let open = || {
        let (api, &menu) = (API.get()?, MENU.get()?);
        let editor = Editor {
            view,
            index,
            kind,
            id: FLAG | NEXT_ID.fetch_add(1, Ordering::Relaxed),
        };
        if !view.reachable(player) {
            return None;
        }
        let (container, _, upgrades) = load(world, editor)?;
        let panel = panel(world, editor, &upgrades)?;
        let controls: Vec<_> = [BACK, PREVIOUS, NEXT]
            .into_iter()
            .chain(panel.buttons.iter().copied())
            .map(|slot| Control {
                slot: slot as u8,
                tag: slot as u64,
            })
            .collect();
        HAS_SESSIONS.store(true, std::sync::atomic::Ordering::Relaxed);
        SESSIONS.lock().ok()?.insert(
            editor.id,
            Session {
                editor,
                bank: container.shared_bank_id(),
                world: world.id(),
                dimension: world.dimension_id()?.to_owned(),
                owner: player.name().to_owned(),
            },
        );
        let opened = api.menus.open(
            player,
            menu,
            editor.id,
            panel.title,
            ManagedSlots {
                world,
                access: &panel.access,
                controls: &controls,
                context: &editor.encode(),
            },
            || Some(panel.slots),
        );
        if !opened {
            SESSIONS.lock().ok()?.remove(&editor.id);
        }
        Some(opened)
    };
    open() == Some(true)
}

pub(crate) fn valid(event: &Validity<'_>) -> bool {
    let Some(editor) = Editor::decode(event.context) else {
        return false;
    };
    editor.id == event.inventory
        && editor.view.reachable(&event.player)
        && session(editor.id).is_some_and(|s| {
            s.editor == editor && s.world == event.world.id() && s.owner == event.player.name()
        })
        && load(event.world, editor).is_some()
}

pub(crate) fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> Option<bool> {
    let editor = Editor::decode(context)?;
    let slot = usize::from(slot);
    let kind = match editor.kind {
        Kind::Cooking(kind) => kind,
        Kind::Jukebox(tier) => return Some(tier.accepts(slot, stack)),
    };
    Some(match slot {
        INPUT => true, // The actual world recipe is checked in the commit.
        FUEL => crafting::require()
            .ok()?
            .cooking_fuel(kind, stack)
            .is_some(),
        _ => false,
    })
}

pub(crate) fn route(context: &[u8], stack: &[u8]) -> Option<u64> {
    let editor = Editor::decode(context)?;
    let kind = match editor.kind {
        Kind::Cooking(kind) => kind,
        Kind::Jukebox(tier) => return Some(tier.route(stack)),
    };
    let fuel = crafting::require()
        .ok()?
        .cooking_fuel(kind, stack)
        .is_some();
    Some(if fuel { 1 << FUEL } else { 1 << INPUT })
}

pub(crate) fn change(mut event: ManagedChange<'_>) {
    let Some(editor) = Editor::decode(event.context) else {
        return;
    };
    if editor.id != event.change.inventory
        || session(editor.id)
            .is_none_or(|s| s.editor != editor || s.world != event.change.world.id())
    {
        return;
    }
    let world = event.change.world;
    let Some((container, mut inventory, mut upgrades)) = load(world, editor) else {
        return;
    };
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let before: Vec<_> = before.collect();
    let after: Vec<_> = event.change.slots().collect();
    if event.change.overflow().len() != 0 {
        return;
    }
    let Some(upgrade) = upgrades[usize::from(editor.index)].as_mut() else {
        return;
    };
    let xp_on_take = matches!(editor.kind, Kind::Cooking(_))
        .then(|| manual_experience(upgrade))
        .flatten();
    let payment = match editor.kind {
        Kind::Cooking(kind) => replace_cooking(
            world,
            kind,
            upgrade,
            &inventory,
            &before,
            &after,
            xp_on_take.is_some(),
        ),
        Kind::Jukebox(tier) => editor
            .anchor(tier)
            .replace(upgrade, &before, &after)
            .map(|()| CookingPayment::default()),
    };
    let Some(payment) = payment else {
        return;
    };
    let points = payment.points;
    stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
    if let Some(recipes) = payment.recipes {
        let ids: Vec<_> = recipes.iter().map(String::as_str).collect();
        // V2 verifies the actual immutable managed trial and stages its
        // notification before either the physical result or claims can pay.
        // The Host only publishes it after the existing commit succeeds.
        if !event.prepare_cooking_result(&[OUTPUT as u8], &ids) {
            return;
        }
    }
    let committed = if let Some(capability) = xp_on_take.filter(|_| points != 0) {
        if let Some(bank) = container.shared_bank() {
            bank.commit_workshop_experience(
                world, &container, inventory, capability, &mut event, points,
            )
        } else {
            container.commit_with(inventory, |cells| {
                capability.commit(&mut event, cells, None, points)
            })
        }
    } else {
        event.commit_external(|| container.commit(world, inventory))
    };
    if committed {
        if matches!(editor.kind, Kind::Cooking(_)) {
            cooking::changed(world, container.position);
        }
        pages::schedule_refresh(world, container.position);
        // The current menu click publishes its own trial slots. Refresh all
        // other views and status markers on the next world tick.
        schedule_refresh(world, container.position);
    }
}

#[derive(Default)]
struct CookingPayment {
    points: u32,
    // Some(empty) still records the actually taken item count; it never
    // reconstructs recipe IDs from an older save's current input or XP.
    recipes: Option<Vec<String>>,
}

fn replace_cooking(
    world: World<'_>,
    kind: CookingKind,
    upgrade: &mut Compound,
    inventory: &Inventory,
    before: &[Option<&[u8]>],
    after: &[Option<&[u8]>],
    xp_on_take: bool,
) -> Option<CookingPayment> {
    if before.len() != SLOTS || after.len() != SLOTS {
        return None;
    }
    let mut state = State::read(upgrade)?;
    let decode = |raw: Option<&[u8]>| match raw {
        Some(raw) => decode_stack(raw).map(Some),
        None => Some(None),
    };
    let mut payment = CookingPayment::default();
    let manual = !cooking::automatic(upgrade);
    for (index, slot) in REAL.into_iter().enumerate() {
        let (Some(old), Some(next)) = (decode(before[slot]), decode(after[slot])) else {
            return None;
        };
        if state.slots[index] != old || !cooking::valid_replacement(world, kind, index, &old, &next)
        {
            return None;
        }
        if index < 2
            && cooking::automatic(upgrade)
            && let Some(next) = &next
        {
            let adding = cooking::different_input(&old, &Some(next.clone()))
                || old.as_ref().and_then(cooking::count) < cooking::count(next);
            if adding && !crate::auto_cooking::matches(upgrade, index == 1, inventory, next) {
                return None;
            }
        }
        if index == 0 && cooking::different_input(&old, &next) {
            state.reset_input();
        }
        if index == 2
            && old.as_ref().and_then(cooking::count) > next.as_ref().and_then(cooking::count)
        {
            if manual {
                // Existing atomic XP capability also has to be present for
                // the new paid history. Legacy empty-history behavior is unchanged.
                let available = cooking::recipe_awards_enabled() && xp_on_take;
                payment.recipes = state.prepare_used_recipes(available)?;
            }
            if xp_on_take {
                payment.points = crafting::take_cooking_experience(&mut state.xp);
            }
        }
        state.slots[index] = next;
    }
    state.write(upgrade)?;
    Some(payment)
}

pub(crate) fn action(world: World<'_>, player: &Player<'_>, tag: u64, id: u64) -> Option<()> {
    let session = session(id)?;
    let editor = session.editor;
    let &menu = MENU.get()?;
    if session.world != world.id()
        || session.owner != player.name()
        || !editor.view.reachable(player)
        || !inventory_menu::require_cursor()
            .ok()?
            .get(player, menu, id)?
            .is_empty()
    {
        return None;
    }
    let (container, mut inventory, mut upgrades) = load(world, editor)?;
    let slot = usize::try_from(tag).ok()?;
    match slot {
        BACK => {
            open_view(world, player, container.page(editor.view.page)?, &container);
            return Some(());
        }
        slot @ (PREVIOUS | NEXT) => {
            filter_menu::open_adjacent(
                world,
                player,
                editor.view,
                editor.index,
                slot == NEXT,
                &upgrades,
            );
            return Some(());
        }
        _ => {}
    }
    let upgrade = upgrades[usize::from(editor.index)].as_mut()?;
    if let Kind::Jukebox(tier) = editor.kind {
        if editor.anchor(tier).action(world, upgrade, slot)? {
            stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
            if !container.commit(world, inventory) {
                return None;
            }
            pages::schedule_refresh(world, container.position);
        }
        refresh_transport(world, container.position, container.shared_bank_id());
        return Some(());
    }
    let mut state = State::read(upgrade)?;
    match slot {
        slot @ (INPUT_FILTER | FUEL_FILTER) => {
            return filter_menu::open_cooking_filter(
                world,
                player,
                editor.view,
                editor.index,
                slot == FUEL_FILTER,
                &upgrades,
            )
            .then_some(());
        }
        ENABLED => state.disabled = !state.disabled,
        XP if manual_experience(upgrade).is_none() => {
            let points = state.xp.floor().min(i32::MAX as f32) as i32;
            if points == 0 {
                return None;
            }
            state.xp -= points as f32;
            state.write(upgrades[usize::from(editor.index)].as_mut()?)?;
            stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
            let balance = interaction::require_player_experience()
                .ok()?
                .balance(player)?;
            // Same live compare contract used by Storage's XP Pump. A
            // durable menu+cell+XP payout is a separate host prerequisite.
            if !interaction::require_player_experience_transaction()
                .ok()?
                .compare_with(player, balance, points, || {
                    container.commit(world, inventory)
                })
            {
                return None;
            }
            pages::schedule_refresh(world, container.position);
            refresh(world, container.position);
            return Some(());
        }
        _ => return None,
    }
    state.write(upgrades[usize::from(editor.index)].as_mut()?)?;
    stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
    if !container.commit(world, inventory) {
        return None;
    }
    cooking::changed(world, container.position);
    pages::schedule_refresh(world, container.position);
    refresh(world, container.position);
    Some(())
}

type Pending = HashMap<usize, std::collections::HashSet<Pos>>;
static REFRESH: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);
static HAS_REFRESH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn schedule_refresh(world: World<'_>, pos: Pos) {
    if let Ok(mut pending) = REFRESH.lock() {
        pending.entry(world.id()).or_default().insert(pos);
        HAS_REFRESH.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn tick(world: World<'_>, now: u64) {
    if HAS_REFRESH.load(std::sync::atomic::Ordering::Relaxed) {
        let pending = REFRESH.lock().ok().and_then(|mut queue| {
            let removed = queue.remove(&world.id());
            if queue.is_empty() {
                HAS_REFRESH.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            removed
        });
        for pos in pending.into_iter().flatten() {
            refresh(world, pos);
        }
    }
    if now.is_multiple_of(20) && HAS_SESSIONS.load(std::sync::atomic::Ordering::Relaxed) {
        let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
            return;
        };
        let sessions = SESSIONS
            .lock()
            .map(|sessions| {
                if sessions.is_empty() {
                    HAS_SESSIONS.store(false, std::sync::atomic::Ordering::Relaxed);
                    return Vec::new();
                }
                sessions
                    .values()
                    .filter(|s| s.world == world.id())
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for s in sessions {
            if !api.menus.is_open(world, menu, s.editor.id)
                && let Ok(mut sessions) = SESSIONS.lock()
            {
                sessions.remove(&s.editor.id);
            }
        }
    }
}

pub(crate) fn refresh(world: World<'_>, pos: Pos) {
    refresh_transport(world, pos, None);
}

/// Refresh already-open record panels on peer endpoints without scanning chunks.
pub(crate) fn refresh_transport(world: World<'_>, pos: Pos, bank: Option<u64>) {
    refresh_matching(world, pos, bank, |kind| matches!(kind, Kind::Jukebox(_)));
}

pub(crate) fn refresh_cooking(world: World<'_>, pos: Pos, bank: Option<u64>) {
    refresh_matching(world, pos, bank, |kind| matches!(kind, Kind::Cooking(_)));
}

fn refresh_matching(
    world: World<'_>,
    pos: Pos,
    bank: Option<u64>,
    peer_panel: impl Fn(Kind) -> bool,
) {
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return;
    };
    let sessions = SESSIONS
        .lock()
        .map(|sessions| {
            sessions
                .values()
                .filter(|s| {
                    (s.world == world.id() && s.editor.view.position == pos)
                        || (bank.is_some() && s.bank == bank && peer_panel(s.editor.kind))
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for s in sessions {
        let refresh = |view_world: World<'_>| {
            if view_world.id() != s.world || !api.menus.is_open(view_world, menu, s.editor.id) {
                return;
            }
            let Some((container, _, upgrades)) = load(view_world, s.editor) else {
                return;
            };
            let Some(panel) = panel(view_world, s.editor, &upgrades) else {
                return;
            };
            if !api.menus.mutate(
                view_world,
                menu,
                s.editor.id,
                &panel.access,
                &panel.slots,
                || container.unchanged(view_world),
            ) {
                schedule_refresh(view_world, s.editor.view.position);
            }
        };
        if s.world == world.id() {
            refresh(world);
        } else if let Ok(worlds) = moddedmc_api::content::loaded_worlds::require() {
            worlds.with_world(&s.dimension, refresh);
        }
    }
}
