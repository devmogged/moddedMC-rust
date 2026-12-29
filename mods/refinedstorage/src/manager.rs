//! Manage the real pattern slots of an Autocrafter on the Manager's network.

use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    inventory_menu::{Access, Action, Control, ManagedChange, MenuKind},
    multi_entity_cas::Participant,
    native_screen::{self, Layout, Slot, State},
};

use crate::{
    MENU_SLOTS, OPERATIONS, Opened, RUNTIME, Runtime, SESSION_TTL, SESSIONS, Session, Stack,
    ViewMode, autocrafter_name,
    autocrafting::{self, Autocrafter, Installed, MAX_PATTERNS, MappedCard},
    blocks, decorated, graph, indicator, loaded_node,
    network::{self, Role},
    pattern_layout, release_catalog, security_manager,
    settings::{self, Compound},
    show_view,
    storage_policy::Redstone,
    task,
};

const REDSTONE: u64 = 9400;
const VIEW: u64 = 9401;
const PREVIOUS: u64 = 9402;
const NEXT: u64 = 9403;
const SEARCH_MODE: u64 = 9404;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i8)]
pub(crate) enum SearchMode {
    #[default]
    All,
    PatternInputs,
    PatternOutputs,
    AutocrafterNames,
}

// Java String.trim removes only characters at or below U+0020. In
// particular NBSP and wider spaces are actual nonempty search characters.
fn normalize_query(query: &str) -> String {
    query.trim_matches(|c: char| c <= '\u{20}').to_lowercase()
}

impl SearchMode {
    pub(crate) fn decode(value: Option<&Value>) -> Option<Self> {
        match value {
            None | Some(Value::Byte(0)) => Some(Self::All),
            Some(Value::Byte(1)) => Some(Self::PatternInputs),
            Some(Value::Byte(2)) => Some(Self::PatternOutputs),
            Some(Value::Byte(3)) => Some(Self::AutocrafterNames),
            _ => None,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::All => Self::PatternInputs,
            Self::PatternInputs => Self::PatternOutputs,
            Self::PatternOutputs => Self::AutocrafterNames,
            Self::AutocrafterNames => Self::All,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "Search All",
            Self::PatternInputs => "Search Pattern Inputs",
            Self::PatternOutputs => "Search Pattern Outputs",
            Self::AutocrafterNames => "Search Autocrafter Names",
        }
    }

    fn matches_all_slots(self, query: &str, name: &str) -> bool {
        query.is_empty()
            || (matches!(self, Self::All | Self::AutocrafterNames)
                && name.to_lowercase().contains(query))
    }

    fn matches_resource(self, query: &str, layout: &task::Layout<autocrafting::Resource>) -> bool {
        let named = |item: &autocrafting::Resource| item.label().to_lowercase().contains(query);
        (matches!(self, Self::All | Self::PatternInputs)
            && layout.ingredients.iter().flat_map(|i| &i.inputs).any(named))
            || (matches!(self, Self::All | Self::PatternOutputs)
                && layout.outputs.iter().any(|(item, _)| named(item)))
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Settings {
    pub(crate) redstone: Redstone,
}

impl settings::Settings for Settings {
    fn decode(root: &Compound) -> Option<Self> {
        let redstone = match root.get("rm") {
            None => Redstone::Ignore,
            Some(Value::Int(value)) => Redstone::from_id(i8::try_from(*value).ok()?)?,
            _ => return None,
        };
        Some(Self { redstone })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        root.insert("rm".into(), Value::Int(self.redstone.id().into()));
        Some(())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(i8)]
pub(crate) enum View {
    #[default]
    Visible,
    NotFull,
    All,
}

impl View {
    pub(crate) fn decode(value: Option<&Value>) -> Option<Self> {
        match value {
            None | Some(Value::Byte(0)) => Some(Self::Visible),
            Some(Value::Byte(1)) => Some(Self::NotFull),
            Some(Value::Byte(2)) => Some(Self::All),
            _ => None,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Visible => Self::NotFull,
            Self::NotFull => Self::All,
            Self::All => Self::Visible,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Visible => "Visible Autocrafters",
            Self::NotFull => "Autocrafters with Free Slots",
            Self::All => "All Autocrafters",
        }
    }

    fn includes(self, crafter: &Autocrafter) -> bool {
        match self {
            Self::Visible => !crafter.hidden_from_manager,
            Self::NotFull => crafter.patterns.len() < MAX_PATTERNS,
            Self::All => true,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Page {
    site: Pos,
    incarnation: u64,
    slots: [Option<MappedCard>; MAX_PATTERNS],
    visible: [bool; MAX_PATTERNS],
}

fn pattern_slots(state: &Autocrafter) -> [Option<MappedCard>; MAX_PATTERNS] {
    let mut slots = std::array::from_fn(|_| None);
    for (&index, pattern) in state.pattern_slots.iter().zip(&state.patterns) {
        slots[usize::from(index)] = Some(pattern.clone());
    }
    slots
}

fn equal_slot(a: Option<&MappedCard>, b: Option<&MappedCard>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same(b),
        _ => false,
    }
}

fn live_network(api: Runtime, world: World<'_>, site: Pos) -> Option<network::Network> {
    let config = settings::load::<Settings>(world, site)?;
    config
        .redstone
        .active(world.has_neighbor_signal(site))
        .then(|| graph(api, world, site).ok())?
}

fn button(
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
    slot: u8,
    tag: u64,
    id: &str,
    title: &str,
) {
    slots[usize::from(slot)] =
        Stack::of(id).and_then(|stack| decorated(&stack, Some(title), &[], false));
    controls.push(Control { slot, tag });
}

pub(crate) struct Projection {
    pub(crate) number: usize,
    pub(crate) title: String,
    pub(crate) target: Option<Page>,
}

pub(crate) fn render(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    selection: (usize, &str),
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<Projection> {
    let config = settings::load::<Settings>(world, site)?;
    let preferences = crate::grid_preferences::get(world, player);
    let view = preferences.manager_view;
    let search = preferences.manager_search;
    let (page, query) = selection;
    let query = normalize_query(query);
    button(
        slots,
        controls,
        52,
        REDSTONE,
        config.redstone.icon(),
        config.redstone.name(),
    );
    button(
        slots,
        controls,
        51,
        VIEW,
        "minecraft:comparator",
        view.name(),
    );
    button(
        slots,
        controls,
        50,
        SEARCH_MODE,
        "minecraft:spyglass",
        search.label(),
    );
    let inactive = |title: &str| Projection {
        number: 0,
        title: format!("Autocrafter Manager - {title}"),
        target: None,
    };
    let Some(net) = live_network(api, world, site) else {
        slots[22] = indicator("minecraft:barrier");
        return Some(inactive("Offline"));
    };
    let mut crafters = Vec::new();
    for (&position, node) in &net.nodes {
        if node.role != Role::Autocrafter {
            continue;
        }
        let Some(before) = world.entity_snapshot(position) else {
            continue;
        };
        let Some(state) = autocrafting::from_nbt(&before.nbt) else {
            continue;
        };
        if view.includes(&state) {
            let (root, chain) = network::chain_status(|at| loaded_node(api, world, at), position);
            let name = autocrafter_name(api, world, root, chain);
            let all = search.matches_all_slots(&query, &name);
            let mut visible = [all; MAX_PATTERNS];
            if !all && search != SearchMode::AutocrafterNames {
                for (&index, pattern) in state.pattern_slots.iter().zip(&state.patterns) {
                    visible[usize::from(index)] = pattern_layout(api, world, pattern)
                        .is_some_and(|layout| search.matches_resource(&query, &layout));
                }
            }
            if visible.contains(&true) {
                crafters.push((name, position, before.incarnation, visible));
            }
        }
    }
    crafters.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| (a.1.y, a.1.z, a.1.x).cmp(&(b.1.y, b.1.z, b.1.x)))
    });
    if crafters.is_empty() {
        return Some(inactive("No matching Autocrafters"));
    }
    let total = crafters.len();
    let page = page.min(total - 1);
    let (name, site, incarnation, visible) = crafters.swap_remove(page);
    let saved = world.entity_snapshot(site)?;
    if saved.incarnation != incarnation {
        return None;
    }
    let target = Page {
        site,
        incarnation,
        visible,
        slots: pattern_slots(&autocrafting::from_nbt(&saved.nbt)?),
    };
    for (index, slot) in slots.iter_mut().take(MAX_PATTERNS).enumerate() {
        if target.visible[index] {
            *slot = target.slots[index]
                .as_ref()
                .map(|card| card.bytes().to_vec());
        }
    }
    if page > 0 {
        button(
            slots,
            controls,
            45,
            PREVIOUS,
            "minecraft:arrow",
            "Previous Autocrafter",
        );
    }
    if page + 1 < total {
        button(
            slots,
            controls,
            53,
            NEXT,
            "minecraft:arrow",
            "Next Autocrafter",
        );
    }
    Some(Projection {
        number: page,
        title: format!("Autocrafter Manager - {name} ({}/{total})", page + 1),
        target: Some(target),
    })
}

pub(crate) fn select(session: &Session, ctx: &Action<'_>) {
    let page = match ctx.tag {
        PREVIOUS => session.page.saturating_sub(1),
        NEXT => session.page.saturating_add(1),
        VIEW => {
            crate::grid_preferences::update(ctx.world, &ctx.player, |prefs| {
                prefs.manager_view = prefs.manager_view.next();
            });
            0
        }
        SEARCH_MODE => {
            crate::grid_preferences::update(ctx.world, &ctx.player, |prefs| {
                prefs.manager_search = prefs.manager_search.next();
            });
            0
        }
        REDSTONE => {
            settings::update::<Settings>(ctx.world, session.site, |settings| {
                settings.redstone = settings.redstone.next();
                true
            });
            session.page
        }
        _ => return,
    };
    show_view(
        &ctx.player,
        ctx.world,
        session.site,
        page,
        Opened::AtBlock,
        ViewMode::ManagerSearch(&session.manager_search),
    );
}

pub(crate) fn access(target: Option<&Page>) -> Vec<Access> {
    (0..MENU_SLOTS)
        .map(|slot| {
            let visible = target
                .and_then(|p| p.visible.get(slot))
                .copied()
                .unwrap_or(false);
            Access {
                take: visible,
                insert: visible,
            }
        })
        .collect()
}

pub(crate) fn present(
    player: &Player<'_>,
    kind: MenuKind,
    id: u64,
    query: &str,
    access: &[Access],
    controls: &[Control],
) {
    let Ok(screens) = native_screen::require() else {
        return;
    };
    let mut slots = Vec::new();
    let columns = 9;
    for (index, rule) in (0u8..).zip(access).take(MAX_PATTERNS) {
        if rule.take {
            slots.push(Slot {
                index,
                role: native_screen::Role::Storage,
                x: 8 + 18 * u16::from(index),
                y: 40,
            });
        }
    }
    slots.extend(controls.iter().map(|control| Slot {
        index: control.slot,
        role: native_screen::Role::Control,
        x: 8 + 18 * u16::from(control.slot % columns),
        y: 66,
    }));
    if let Some(view) = screens.show_view(
        player,
        kind,
        id,
        Layout {
            width: 176,
            height: 174,
            inventory: [8, 91, 149],
            slots: &slots,
        },
        State::default(),
    ) {
        native_screen::text_input(player, view, query, submit_text);
    }
}

pub(super) fn submit_text(world: World<'_>, context: &[u8], query: &str) {
    let Ok(context) = context.try_into() else {
        return;
    };
    let id = u64::from_le_bytes(context);
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Some(session) = SESSIONS.lock().ok().and_then(|all| all.get(&id).cloned()) else {
        return;
    };
    let Some(player_id) = session.text_player else {
        return;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    if let Some(edit) = session.priority_edit {
        api.entities.with_entity(world, player_id, |entity| {
            if let (Some(player), Ok(value)) = (entity.as_player(), query.parse::<i32>()) {
                edit.commit(api, world, &player, &session, value);
            }
        });
        return;
    }
    if let Some(slot) = session.processing_amount {
        api.entities.with_entity(world, player_id, |entity| {
            if let Some(player) = entity.as_player() {
                slot.submit(api, world, &player, &session, query);
            }
        });
        return;
    }
    if session.request.is_some() {
        api.entities.with_entity(world, player_id, |entity| {
            if let Some(player) = entity.as_player() {
                super::request::submit_amount(api, world, &player, &session, query);
            }
        });
        return;
    }
    if session.role != Role::AutocrafterManager
        || moddedmc_api::tick_count().saturating_sub(session.created) > SESSION_TTL
        || world.dimension_id() != Some(session.dimension.as_str())
        || manager_snapshot(api, world, &session).is_none()
    {
        return;
    }
    api.entities.with_entity(world, player_id, |entity| {
        let Some(player) = entity.as_player() else {
            return;
        };
        if player.name() == session.owner
            && security_manager::player_uuid(&player) == session.owner_uuid
        {
            show_view(
                &player,
                world,
                session.site,
                0,
                Opened::AtBlock,
                ViewMode::ManagerSearch(query),
            );
        }
    });
}

pub(crate) fn read_pattern(bytes: &[u8]) -> Option<Installed> {
    Some(MappedCard::parse(bytes)?.recipe)
}

pub(crate) fn accepts(slot: u8, bytes: &[u8]) -> bool {
    usize::from(slot) < MAX_PATTERNS && read_pattern(bytes).is_some()
}

pub(crate) fn route(bytes: &[u8]) -> u64 {
    if accepts(0, bytes) {
        (1 << MAX_PATTERNS) - 1
    } else {
        0
    }
}

fn manager_snapshot(api: Runtime, world: World<'_>, session: &Session) -> Option<EntitySnapshot> {
    let saved = world.entity_snapshot(session.site)?;
    (saved.incarnation == session.incarnation
        && blocks::same_view_state(api.content, session.state, saved.state))
    .then_some(saved)
}

pub(crate) fn changed(
    mut event: ManagedChange<'_>,
    id: u64,
    api: Runtime,
    session: &Session,
    page: &Page,
) -> Option<()> {
    let world = event.change.world;
    let _guard = OPERATIONS.try_lock().ok()?;
    let manager = manager_snapshot(api, world, session)?;
    let net = live_network(api, world, session.site)?;
    if net.nodes.get(&page.site)?.role != Role::Autocrafter {
        return None;
    }
    let uuid = format!("{:032x}", u128::from_be_bytes(event.change.player_uuid));
    if !security_manager::allowed_uuid(
        api,
        world,
        session.site,
        Some(&uuid),
        security_manager::Permission::Open,
    ) || !security_manager::allowed_uuid(
        api,
        world,
        session.site,
        Some(&uuid),
        security_manager::Permission::Autocrafting,
    ) {
        return None;
    }
    let mut proposed = page.slots.clone();
    for (index, new) in event.change.slots().take(MAX_PATTERNS).enumerate() {
        if !page.visible[index] {
            continue;
        }
        proposed[index] = None;
        if let Some(bytes) = new {
            let pattern = MappedCard::parse(bytes)?;
            if !equal_slot(Some(&pattern), page.slots[index].as_ref()) {
                pattern_layout(api, world, &pattern)?;
            }
            proposed[index] = Some(pattern);
        }
    }
    let (before, replacement, ()) = autocrafting::prepare_update(world, page.site, |state| {
        let current = pattern_slots(state);
        if !current
            .iter()
            .zip(&page.slots)
            .all(|(a, b)| equal_slot(a.as_ref(), b.as_ref()))
        {
            return None;
        }
        state.replace_patterns(proposed.clone());
        Some(())
    })?;
    if before.incarnation != page.incarnation
        || !blocks::kind(api.content, before.state)
            .is_some_and(|(definition, _)| definition.role == Role::Autocrafter)
    {
        return None;
    }
    if event.commit_external(|| {
        api.multi_entity_cas.compare(
            world,
            &[
                Participant {
                    position: session.site,
                    expected: &manager,
                    replacement: &manager.nbt,
                },
                Participant {
                    position: page.site,
                    expected: &before,
                    replacement: &replacement,
                },
            ],
        )
    }) && let Ok(mut sessions) = SESSIONS.lock()
        && let Some(current) = sessions
            .get_mut(&id)
            .and_then(|session| session.manager.as_mut())
    {
        current.slots = proposed;
    }
    Some(())
}

pub(crate) fn refresh_active_cached(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    state: u32,
    networks: &mut Vec<network::Network>,
) {
    let active = settings::load::<Settings>(world, site).is_some_and(|config| {
        (config.redstone == Redstone::Ignore
            || config.redstone.active(world.has_neighbor_signal(site)))
            && (networks.iter().any(|net| net.nodes.contains_key(&site))
                || match graph(api, world, site) {
                    Ok(net) => {
                        networks.push(net);
                        true
                    }
                    Err(_) => false,
                })
    });
    if let Some(next) = release_catalog::active_state(api.content, state, active)
        && state != next
    {
        world.compare_state(site, state, next);
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn manager_query_preserves_non_ascii_spaces_instead_of_showing_all_slots() {
        for blank in ["", " ", "\t \r\n"] {
            let query = normalize_query(blank);
            assert!(query.is_empty());
            for mode in [
                SearchMode::All,
                SearchMode::PatternInputs,
                SearchMode::PatternOutputs,
                SearchMode::AutocrafterNames,
            ] {
                assert!(mode.matches_all_slots(&query, "Ordinary Press"));
            }
        }
        assert_eq!(normalize_query("  Ore PRESS  "), "ore press");
        assert_eq!(normalize_query(" \u{a0}Ore\u{2003} "), "\u{a0}ore\u{2003}");
        for (space, matching, nonmatching) in [
            ("\u{a0}", "Ore\u{a0}Press", "Ore\u{2003}Press"),
            ("\u{2003}", "Ore\u{2003}Press", "Ore\u{a0}Press"),
        ] {
            let query = normalize_query(&format!(" {space} "));
            assert_eq!(query, space);
            for mode in [SearchMode::All, SearchMode::AutocrafterNames] {
                assert!(!mode.matches_all_slots(&query, "Ordinary Press"));
                assert!(!mode.matches_all_slots(&query, nonmatching));
                assert!(mode.matches_all_slots(&query, matching));
            }
            for mode in [SearchMode::PatternInputs, SearchMode::PatternOutputs] {
                assert!(!mode.matches_all_slots(&query, matching));
            }
        }
    }

    fn named_item(id: &str, name: &str) -> autocrafting::Resource {
        let raw = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": id, "count": 1, "components": {"minecraft:custom_name": name}
        }))
        .unwrap();
        autocrafting::Resource::Item(Stack::parse(&raw).unwrap())
    }

    #[test]
    fn manager_pattern_inputs_and_outputs_keep_distinct_non_ascii_space_searches() {
        let layout = task::Layout {
            ingredients: vec![task::Ingredient {
                amount: 1,
                inputs: vec![named_item("minecraft:iron_ingot", "Crushed\u{a0}Ore")],
            }],
            outputs: vec![(
                named_item("minecraft:iron_block", "Pressed\u{2003}Plate"),
                1,
            )],
            byproducts: Vec::new(),
            external: false,
        };
        for (query, matched, unmatched) in [
            (
                " \u{a0} ",
                SearchMode::PatternInputs,
                SearchMode::PatternOutputs,
            ),
            (
                " \u{2003} ",
                SearchMode::PatternOutputs,
                SearchMode::PatternInputs,
            ),
        ] {
            let query = normalize_query(query);
            assert!(matched.matches_resource(&query, &layout));
            assert!(!unmatched.matches_resource(&query, &layout));
            assert!(SearchMode::All.matches_resource(&query, &layout));
            assert!(!SearchMode::AutocrafterNames.matches_resource(&query, &layout));
        }
        let ore = normalize_query("  ORE  ");
        assert!(SearchMode::PatternInputs.matches_resource(&ore, &layout));
        assert!(!SearchMode::PatternOutputs.matches_resource(&ore, &layout));
        assert!(!SearchMode::All.matches_resource("missing", &layout));
    }
}
