//! The v3.2.1 autocrafting request screen (`AutocraftingPreviewScreen`): the
//! amount with its increments, the calculated preview, Max and Start.

use super::{Digital, Runtime, Stack, autocrafting, decorated, graph, patterns, task};
use moddedmc_api::{Player, Pos, content::World, inventory_menu::Control};

/// The paid Receiver belongs to the viewer, but its preview and order belong
/// to the currently serving Controller. Keep one admission rule for both
/// initial previews and edits, Max, and Start on an already open screen.
pub(super) fn with_owner<R>(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    player: &Player<'_>,
    wired: Option<super::bridge::WiredGrid>,
    opened: super::Opened,
    visit: impl FnOnce(World<'_>, Pos, Option<&super::bridge::WirelessOrders>) -> Option<R>,
) -> Option<R> {
    let Some(link) = wired else {
        return visit(local, site, None);
    };
    if link.wireless() {
        // The real paid device and exact source route are re-admitted on
        // every preview, edit, Max and Start; do not lend another graph.
        if !wireless_session_current(api, local, site, player, link, opened) {
            return None;
        }
        return super::bridge::with_receiver_device(
            api,
            local,
            site,
            super::Role::Wireless,
            Some(link),
            |source, net, current| {
                let orders = current.ordinary_wireless_orders(api, local, source, net)?;
                if !order_permissions(api, source, net.controller, player) {
                    return None;
                }
                visit(source, net.controller, Some(&orders))
            },
        );
    }
    super::bridge::with_wired_grid(api, local, site, Some(link), |source, net, _| {
        if !order_permissions(api, source, net.controller, player) {
            return None;
        }
        visit(source, net.controller, None)
    })
}

pub(super) fn wireless_session_current(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    player: &Player<'_>,
    link: super::bridge::WiredGrid,
    opened: super::Opened,
) -> bool {
    let super::Opened::WirelessGrid(remote) = opened else {
        return false;
    };
    let Some(dimension) = local.dimension_id() else {
        return false;
    };
    !remote.is_opening()
        && !link.secured()
        && opened.valid(player, dimension, site)
        && super::current_wireless_site(api, local, player, opened)
            .is_some_and(|access| access.site == site && access.wired == Some(link))
}

pub(super) fn order_permissions(
    api: Runtime,
    source: World<'_>,
    root: Pos,
    player: &Player<'_>,
) -> bool {
    use super::security_manager::{self, Permission};
    [Permission::Open, Permission::Autocrafting]
        .into_iter()
        .all(|permission| security_manager::allowed(api, source, root, player, permission))
}

/// `withIncrementsBottom(-1, -10, -64)` and `withIncrementsTop(1, 10, 64)`.
const INCREMENTS: [(usize, i64); 6] = [(0, -64), (1, -10), (2, -1), (6, 1), (7, 10), (8, 64)];
pub const AMOUNT: u64 = 1100;
pub const MAX: u64 = 1110;
pub const START: u64 = 1111;
const RESOURCE_SLOT: usize = 4;
const PREVIEW_SLOTS: std::ops::Range<usize> = 9..45;
const MAX_SLOT: usize = 45;
const START_SLOT: usize = 49;

pub(super) const fn start_control() -> Control {
    Control {
        slot: START_SLOT as u8,
        tag: START,
    }
}

/// Quantity in the released item's whole units or Fabric's 81,000 droplets per bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Quantity(pub(super) u64);

impl Quantity {
    const MAX: u64 = i64::MAX as u64;

    fn units_per_mb(fluid: bool) -> u64 {
        if fluid {
            super::processing::DROPLETS_PER_MB
        } else {
            1
        }
    }

    fn display_unit(fluid: bool) -> u64 {
        if fluid {
            super::processing::DROPLETS_PER_MB * super::fluid_storage::BUCKET
        } else {
            1
        }
    }

    pub(crate) fn from_storage(value: u64, fluid: bool) -> Option<Self> {
        value
            .checked_mul(Self::units_per_mb(fluid))
            .filter(|n| (1..=Self::MAX).contains(n))
            .map(Self)
    }

    // The pinned ResourceType casts display * bucketAmount to a positive Java long.
    pub(super) fn parse(text: &str, fluid: bool) -> Option<Self> {
        let display = text.trim_matches(|ch| ch <= '\u{20}').parse::<f64>().ok()?;
        let scaled = display * Self::display_unit(fluid) as f64;
        (1.0..9_223_372_036_854_775_808.0)
            .contains(&scaled)
            .then_some(Self(scaled as u64))
    }

    /// All admitted physical patterns output whole mB. Their whole iteration count is
    /// ceil(droplets / (81 * output_mB)), exactly ceil(ceil(droplets / 81) / output_mB).
    /// The scheduler records full pattern outputs, not this UI demand or part of a bucket.
    pub(crate) fn planning_units(self, fluid: bool) -> u64 {
        self.0.div_ceil(Self::units_per_mb(fluid))
    }

    pub(crate) fn input(self, fluid: bool) -> String {
        if !fluid {
            return self.0.to_string();
        }
        // Nine decimal places are finer than 0.0001 of one Fabric droplet.
        // Round towards this droplet, not into the previous one, while keeping a
        // minimum request legible in the field (0.000012346, not a clipped float).
        let scale = 1_000_000_000_u128;
        let fixed = (u128::from(self.0) * scale).div_ceil(u128::from(Self::display_unit(true)));
        let decimal = |n: u128| {
            let fraction = n % scale;
            if fraction == 0 {
                return (n / scale).to_string();
            }
            format!("{}.{fraction:09}", n / scale)
                .trim_end_matches('0')
                .to_owned()
        };
        let text = decimal(fixed);
        if Self::parse(&text, true).is_some_and(|actual| actual.0 >= self.0) {
            text
        } else {
            decimal(fixed + 1)
        }
    }

    fn label(self, fluid: bool) -> String {
        if !fluid {
            return self.0.to_string();
        }
        if self.0.is_multiple_of(Self::units_per_mb(true)) {
            return format!("{} mB", self.planning_units(true));
        }
        format!(
            "{} {}",
            self.0,
            if self.0 == 1 { "droplet" } else { "droplets" }
        )
    }

    pub(super) fn step(self, step: i64, fluid: bool) -> Self {
        let value = i128::from(self.0) + i128::from(step) * i128::from(Self::display_unit(fluid));
        Self(value.clamp(1, i128::from(Self::MAX)) as u64)
    }
}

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

pub(super) type OwnerScope<'a> = (Pos, Option<&'a super::bridge::WirelessOrders>);

fn scoped_network<'w>(
    api: Runtime,
    world: World<'w>,
    (site, admitted): OwnerScope<'_>,
) -> Option<(super::Patterns<'w>, task::List<autocrafting::Resource>)> {
    let Some(orders) = admitted else {
        return network(api, world, site);
    };
    let repository = super::patterns_admitted(api, world, orders, true);
    let stored = Digital {
        api,
        world,
        net: &orders.net,
    }
    .stored()?;
    Some((repository, stored))
}

fn supports_wireless_task(created: &task::Task<autocrafting::Resource>) -> bool {
    if !crate::fluid_processing::uses_fluid(created) {
        return true;
    }
    matches!(created.patterns.as_slice(), [only] if only.root && only.layout.external)
        && crate::fluid_processing::supports(created)
}

fn supports_wireless_plan(
    repository: &super::Patterns<'_>,
    stored: &task::List<autocrafting::Resource>,
    resource: &autocrafting::Resource,
    units: u64,
) -> bool {
    task::calculate_plan(repository, stored, resource, units)
        .is_some_and(|plan| supports_wireless_task(&task::Task::new(repository, plan)))
}

fn shown(
    resource: &autocrafting::Resource,
    count: u64,
    lore: &[String],
    glint: bool,
) -> Option<Vec<u8>> {
    let mut item = resource.icon(count)?;
    // A single bucket depicts the fluid key, not a stack of one bucket per mB.
    item.count = if resource.item().is_some() {
        u32::try_from(count.clamp(1, 64)).ok()?
    } else {
        1
    };
    decorated(&item, None, lore, glint)
}

/// Both original amount screens use the same six controls in displayed resource units.
pub(super) fn increment_controls(
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
    base: u64,
) {
    for (n, (slot, step)) in INCREMENTS.iter().enumerate() {
        let (pane, name) = if *step < 0 {
            ("minecraft:red_stained_glass_pane", step.to_string())
        } else {
            ("minecraft:lime_stained_glass_pane", format!("+{step}"))
        };
        slots[*slot] = Stack::of(pane).and_then(|pane| decorated(&pane, Some(&name), &[], false));
        controls.push(Control {
            slot: *slot as u8,
            tag: base + n as u64,
        });
    }
}

pub(super) fn increment(tag: u64, base: u64) -> Option<i64> {
    INCREMENTS
        .get(usize::try_from(tag.checked_sub(base)?).ok()?)
        .map(|(_, step)| *step)
}

/// Browser state belongs to the open preview, not its parent Grid's catalogue page.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Browser {
    pub tree: bool,
    page: usize,
    pages: usize,
    max_at: Option<std::time::Instant>,
}

const TOGGLE: u64 = 1112;
const PREV: u64 = 1113;
const NEXT: u64 = 1114;

impl Browser {
    /// Per open request, just like the 0.2/s limiter on the released preview screen.
    /// Switching list/tree, paging or editing the quoted amount keeps the same limiter.
    pub(super) fn admit_max(&mut self, now: std::time::Instant) -> bool {
        if self
            .max_at
            .is_some_and(|last| now.duration_since(last) < std::time::Duration::from_secs(5))
        {
            return false;
        }
        self.max_at = Some(now);
        true
    }

    pub(super) fn navigate(mut self, tag: u64) -> Option<Self> {
        match tag {
            TOGGLE => {
                self.tree = !self.tree;
                self.page = 0;
            }
            PREV if self.page > 0 => self.page -= 1,
            NEXT if self.page + 1 < self.pages => self.page += 1,
            _ => return None,
        }
        Some(self)
    }
}

fn preview_lines(item: &task::PreviewItem<autocrafting::Resource>) -> Vec<String> {
    [
        ("Available", item.available),
        ("To craft", item.to_craft),
        ("Missing", item.missing),
    ]
    .into_iter()
    .filter(|(_, amount)| *amount > 0)
    .map(|(label, amount)| format!("{label}: {amount}"))
    .collect()
}

type Node = task::PreviewNode<autocrafting::Resource>;

fn tree_rows<'a>(
    node: &'a Node,
    parent: Option<&'a Node>,
    depth: usize,
    rows: &mut Vec<(&'a Node, Option<&'a Node>, usize)>,
) {
    rows.push((node, parent, depth));
    for child in &node.children {
        tree_rows(child, Some(node), depth + 1, rows);
    }
}

impl Browser {
    fn window(&mut self, count: usize, size: usize) -> std::ops::Range<usize> {
        self.pages = count.div_ceil(size).max(1);
        self.page = self.page.min(self.pages - 1);
        let first = self.page * size;
        first..first.saturating_add(size).min(count)
    }

    fn draw(
        &mut self,
        preview: &task::Preview<autocrafting::Resource>,
        tree: Option<&Node>,
        slots: &mut [Option<Vec<u8>>],
    ) {
        if let Some(root) = tree {
            let mut rows = Vec::new();
            tree_rows(root, None, 0, &mut rows);
            for (row, index) in self.window(rows.len(), PREVIEW_SLOTS.len() / 9).enumerate() {
                let (node, parent, depth) = rows[index];
                let column = depth.min(8);
                let first = PREVIEW_SLOTS.start + 9 * row;
                let mut lines = vec![
                    parent.map_or_else(
                        || "Requested resource".into(),
                        |node| format!("For: {}", node.item.resource.label()),
                    ),
                    format!("Needed: {}", node.needed),
                ];
                lines.extend(preview_lines(&node.item));
                slots[first + column] = shown(
                    &node.item.resource,
                    node.needed,
                    &lines,
                    node.item.missing > 0,
                );
                if let Some(parent) = parent {
                    slots[first + column - 1] =
                        Stack::of("minecraft:light_gray_stained_glass_pane").and_then(|pane| {
                            decorated(
                                &pane,
                                Some(&format!("From {}", parent.item.resource.label())),
                                &[],
                                false,
                            )
                        });
                }
            }
        } else if preview.kind == task::PreviewType::CycleDetected {
            for (slot, index) in PREVIEW_SLOTS.zip(self.window(
                preview.outputs_of_pattern_with_cycle.len(),
                PREVIEW_SLOTS.len(),
            )) {
                let (key, count) = &preview.outputs_of_pattern_with_cycle[index];
                slots[slot] = shown(key, *count, &[], false);
            }
        } else {
            for (slot, index) in
                PREVIEW_SLOTS.zip(self.window(preview.items.len(), PREVIEW_SLOTS.len()))
            {
                let item = &preview.items[index];
                let count = item.to_craft.max(item.available).max(item.missing);
                slots[slot] = shown(
                    &item.resource,
                    count,
                    &preview_lines(item),
                    item.missing > 0,
                );
            }
        }
    }

    fn controls(self, slots: &mut [Option<Vec<u8>>], controls: &mut Vec<Control>) {
        for (slot, tag, name, icon, visible) in [
            (
                46,
                TOGGLE,
                if self.tree {
                    "Show resource list"
                } else {
                    "Show dependency tree"
                },
                if self.tree {
                    "minecraft:paper"
                } else {
                    "minecraft:oak_sapling"
                },
                true,
            ),
            (
                52,
                PREV,
                "Previous preview page",
                "minecraft:arrow",
                self.page > 0,
            ),
            (
                53,
                NEXT,
                "Next preview page",
                "minecraft:arrow",
                self.page + 1 < self.pages,
            ),
        ] {
            // Register the page controls even if empty: an in-place live quote can change the page count.
            controls.push(Control {
                slot: slot as u8,
                tag,
            });
            if visible {
                let kind = if self.tree {
                    "Dependency tree"
                } else {
                    "Resource list"
                };
                let page = format!("{kind} - page {} / {}", self.page + 1, self.pages);
                slots[slot] =
                    Stack::of(icon).and_then(|icon| decorated(&icon, Some(name), &[page], false));
            }
        }
    }
}

pub(super) struct BuiltPreview {
    pub(super) title: String,
    pub(super) graph: Option<Node>,
}

fn graph_nodes(root: &Node) -> Option<Vec<moddedmc_api::native_screen::TreeNode>> {
    let mut nodes = Vec::new();
    let mut pending = vec![(0, root)];
    let mut payload = 0usize;
    while let Some((parent, node)) = pending.pop() {
        if nodes.len() + pending.len() + node.children.len()
            >= moddedmc_api::abi::MAX_SCREEN_TREE_NODES
        {
            return None;
        }
        let index = u16::try_from(nodes.len() + 1).ok()?;
        let mut lines = vec![format!("Needed: {}", node.needed)];
        lines.extend(preview_lines(&node.item));
        let stack = shown(&node.item.resource, 1, &lines, false)?;
        payload = payload.checked_add(stack.len() + 38)?;
        if payload > 512 * 1024 {
            return None;
        }
        nodes.push(moddedmc_api::native_screen::TreeNode {
            parent,
            stack,
            needed: node.needed,
            available: node.item.available,
            to_craft: node.item.to_craft,
            missing: node.item.missing,
        });
        pending.extend(node.children.iter().rev().map(|child| (index, child)));
    }
    Some(nodes)
}

/// Fills the menu; the title is the screen's.
pub(super) fn build(
    api: Runtime,
    world: World<'_>,
    scope: OwnerScope<'_>,
    request: (&autocrafting::Resource, Quantity),
    browser: &mut Browser,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<BuiltPreview> {
    let (resource, amount) = request;
    let (repository, stored) = scoped_network(api, world, scope)?;
    let fluid = resource.item().is_none();
    let units = amount.planning_units(fluid);
    let (preview, tree) = if browser.tree {
        task::preview_with_tree(&repository, &stored, resource, units, true)
    } else {
        (
            task::calculate_preview(&repository, &stored, resource, units),
            None,
        )
    };
    increment_controls(slots, controls, AMOUNT);
    slots[RESOURCE_SLOT] = shown(resource, amount.planning_units(fluid), &[], false);
    browser.draw(&preview, tree.as_ref(), slots);
    browser.controls(slots, controls);
    slots[MAX_SLOT] =
        Stack::of("minecraft:hopper").and_then(|max| decorated(&max, Some("Max"), &[], false));
    controls.push(Control {
        slot: MAX_SLOT as u8,
        tag: MAX,
    });
    let start = match preview.kind {
        task::PreviewType::Success
            if scope.1.is_some()
                && !supports_wireless_plan(&repository, &stored, resource, units) =>
        {
            Some("This wireless fluid order needs one direct ordinary machine pattern.")
        }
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
        controls.push(start_control());
    }
    Some(BuiltPreview {
        title: format!("Autocrafting - {}", amount.label(fluid)),
        graph: tree,
    })
}

/// The amount an increment or Max sets; `None` for other tags.
pub(super) fn amount(
    api: Runtime,
    world: World<'_>,
    scope: OwnerScope<'_>,
    resource: &autocrafting::Resource,
    amount: Quantity,
    tag: u64,
) -> Option<Quantity> {
    if tag == MAX {
        let (repository, stored) = scoped_network(api, world, scope)?;
        let max = task::max_amount(&repository, &stored, resource);
        return if max == 0
            || (scope.1.is_some() && !supports_wireless_plan(&repository, &stored, resource, max))
        {
            Some(Quantity(1))
        } else {
            Quantity::from_storage(max, resource.item().is_none())
        };
    }
    let step = increment(tag, AMOUNT)?;
    // Buttons count whole displayed units: items or buckets, never single droplets.
    Some(amount.step(step, resource.item().is_none()))
}

/// Reuse the existing managed controls and numeric entry attachment. A client that does
/// not negotiate native presentation still sees the same chest with increments, Max and Start.
pub(super) fn present(
    player: &moddedmc_api::Player<'_>,
    kind: moddedmc_api::inventory_menu::MenuKind,
    id: u64,
    initial: &str,
    controls: &[Control],
    live_start: Option<bool>,
    graph: Option<&Node>,
) {
    use moddedmc_api::native_screen::{self, Layout, Role, Slot, State};
    let Ok(screens) = native_screen::require() else {
        return;
    };
    let slots: Vec<_> = (0..54u8)
        .map(|index| Slot {
            index,
            role: if controls.iter().any(|c| c.slot == index) {
                Role::Control
            } else {
                Role::Display
            },
            x: 8 + u16::from(index % 9) * 18,
            y: 38 + u16::from(index / 9) * 18,
        })
        .collect();
    if let Some(view) = screens.show_view(
        player,
        kind,
        id,
        Layout {
            width: 176,
            height: 236,
            inventory: [8, 151, 209],
            slots: &slots,
        },
        State {
            disabled_controls: if live_start == Some(false) {
                1 << START_SLOT
            } else {
                0
            },
            ..State::default()
        },
    ) {
        send_tree(player, view, graph);
        if live_start.is_some()
            && native_screen::live_preview_input::<LiveQuote>(
                player,
                view,
                initial,
                START_SLOT as u8,
            )
        {
            return;
        }
        native_screen::text_input(player, view, initial, super::manager::submit_text);
    }
}

fn send_tree(
    player: &moddedmc_api::Player<'_>,
    view: moddedmc_api::native_screen::View,
    graph: Option<&Node>,
) {
    if moddedmc_api::native_screen::tree_available(player) {
        let nodes = graph.and_then(graph_nodes).unwrap_or_default();
        moddedmc_api::native_screen::tree(player, view, &nodes);
    }
}

/// Changing a live field updates its quoted cost in place. The tick that actually starts
/// a job still rebuilds the live plan; this callback never submits work or withdraws items.
struct LiveQuote;
impl moddedmc_api::native_screen::PreviewText for LiveQuote {
    fn quote(world: World<'_>, context: &[u8], input: &str) -> bool {
        let Some(result) = (|| {
            let id = u64::from_le_bytes(context.try_into().ok()?);
            let api = super::RUNTIME.get().copied()?;
            let session = super::SESSIONS.lock().ok()?.get(&id)?.clone();
            let actor = session.text_player?;
            let _guard = super::OPERATIONS.try_lock().ok()?;
            api.entities.with_entity(world, actor, |entity| {
                entity
                    .as_player()
                    .is_some_and(|player| quote(api, world, &player, id, &session, input).is_some())
            })
        })() else {
            return false;
        };
        result
    }
}

fn quote(
    api: Runtime,
    world: World<'_>,
    player: &moddedmc_api::Player<'_>,
    id: u64,
    session: &super::Session,
    input: &str,
) -> Option<()> {
    use moddedmc_api::native_screen::{self, State};
    let (key, old) = session.request.as_ref()?;
    super::grid_search::current(api, world, player, session)?;
    if session.role == super::Role::StorageMonitor
        && !super::storage_monitor::request_enabled(world, session.site, key)
    {
        return None;
    }
    let fluid = key.item().is_none();
    let amount = if input == old.input(fluid) {
        *old
    } else {
        Quantity::parse(input, fluid)?
    };
    let screens = native_screen::require().ok()?;
    let (view, context) = screens.context(player, api.matrix_kind, id)?;
    if context != id.to_le_bytes() {
        return None;
    }
    let mut slots = vec![None; super::MENU_SLOTS];
    let mut controls = Vec::new();
    let mut browser = session.preview_browser;
    let built = with_owner(
        api,
        world,
        session.site,
        player,
        session.wired_grid,
        session.opened,
        |source, owner, admitted| {
            build(
                api,
                source,
                (owner, admitted),
                (key, amount),
                &mut browser,
                &mut slots,
                &mut controls,
            )
        },
    )?;
    let disabled = if controls.iter().any(|c| c.tag == START) {
        0
    } else {
        1 << START_SLOT
    };
    let access = super::monitor::access();
    if !api
        .managed
        .mutate(world, api.matrix_kind, id, &access, &slots, || true)
    {
        return None;
    }
    let mut sessions = super::SESSIONS.lock().ok()?;
    let current = sessions.get_mut(&id)?;
    current.request = Some((key.clone(), amount));
    current.preview_browser = browser;
    drop(sessions);
    screens
        .update(
            player,
            view,
            State {
                text: &built.title,
                progress: None,
                disabled_controls: disabled,
            },
        )
        .then_some(())?;
    send_tree(player, view, built.graph.as_ref());
    Some(())
}

/// Editing changes only the preview. Start independently validates the actual current network.
pub(super) fn submit_amount(
    api: Runtime,
    world: World<'_>,
    player: &moddedmc_api::Player<'_>,
    session: &super::Session,
    input: &str,
) {
    let Some((key, original)) = &session.request else {
        return;
    };
    if super::grid_search::current(api, world, player, session).is_none()
        || (session.role == super::Role::StorageMonitor
            && !super::storage_monitor::request_enabled(world, session.site, key))
    {
        return;
    }
    let fluid = key.item().is_none();
    if input == original.input(fluid) {
        return;
    }
    let Some(amount) = Quantity::parse(input, fluid) else {
        return;
    };
    super::show_view_scoped(
        player,
        world,
        session.site,
        session.page,
        session.opened,
        super::ViewMode::ExactRequest(key.clone(), amount, session.preview_browser),
        session.wired_grid,
    );
}

pub(crate) fn start_resource(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    resource: autocrafting::Resource,
    amount: u64,
) -> Result<(), &'static str> {
    let (repository, stored) = network(api, world, site).ok_or("Autocrafter unavailable")?;
    let plan = task::calculate_plan(&repository, &stored, &resource, amount).ok_or_else(|| {
        if super::fluid_processing::pending_quote(api, world, site) {
            "Updating external inventory; try again after the next tick"
        } else {
            "Missing resources for this craft"
        }
    })?;
    let provider = repository.providers[plan.root_pattern];
    let mut created = task::Task::new(&repository, plan);
    if !crate::fluid_processing::supports(&created) {
        return Err(
            "This fluid request needs a connected set of exact, unambiguous pattern intermediates",
        );
    }
    created.id = autocrafting::new_task_id();
    created.started = autocrafting::now_millis();
    autocrafting::update(world, provider, |state| {
        state.add_task(created).then_some(())
    })
    .ok_or("Autocrafter task list is full")
}

/// Publish only the direct ordinary task from the admitted source graph and
/// exact cards. No second network discovery can introduce a different planner.
pub(super) fn start_wireless(
    api: Runtime,
    world: World<'_>,
    orders: &super::bridge::WirelessOrders,
    resource: autocrafting::Resource,
    amount: u64,
    verify: impl FnOnce() -> bool,
) -> Result<(), &'static str> {
    let (repository, stored) = scoped_network(api, world, (orders.net.controller, Some(orders)))
        .ok_or("Autocrafter unavailable")?;
    let plan = task::calculate_plan(&repository, &stored, &resource, amount)
        .ok_or("Missing resources for this craft")?;
    let provider = repository.providers[plan.root_pattern];
    let mut created = task::Task::new(&repository, plan);
    if !supports_wireless_task(&created) {
        return Err("This wireless fluid order needs one direct ordinary machine pattern.");
    }
    created.id = autocrafting::new_task_id();
    created.started = autocrafting::now_millis();
    orders
        .publish(world, provider, created, verify)
        .ok_or("Autocrafter or its network changed; try again.")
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
) -> EnsureResult {
    ensure_resource(
        api,
        world,
        site,
        net,
        &autocrafting::Resource::Item(resource.clone()),
        amount,
    )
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

#[cfg(test)]
mod quantity_tests {
    use super::Quantity;

    #[test]
    fn wireless_fluid_order_only_admits_one_direct_root_pattern() -> Result<(), &'static str> {
        use crate::{
            autocrafting::Resource,
            fluid_storage,
            task::{self, Ingredient, Layout, List, Repository},
        };
        struct Graph(Vec<Layout<Resource>>);
        impl Repository<Resource> for Graph {
            fn layout(&self, index: usize) -> &Layout<Resource> {
                &self.0[index]
            }

            fn by_output(&self, resource: &Resource) -> Vec<usize> {
                self.0
                    .iter()
                    .enumerate()
                    .filter_map(|(index, layout)| {
                        layout
                            .outputs
                            .iter()
                            .any(|(key, _)| key == resource)
                            .then_some(index)
                    })
                    .collect()
            }
        }
        let fluid = |id| Resource::Fluid(fluid_storage::Resource::vanilla(id));
        let stage = |input, output| Layout {
            ingredients: vec![Ingredient {
                inputs: vec![input],
                amount: 1000,
            }],
            outputs: vec![(output, 1000)],
            byproducts: vec![],
            external: true,
        };
        let water = fluid("minecraft:water");
        let lava = fluid("minecraft:lava");
        let honey = fluid("create:honey");
        let root = stage(lava.clone(), water.clone());
        let direct = Graph(vec![root.clone()]);
        let mut stored = List::default();
        stored.add(&lava, 1000);
        let direct_plan =
            task::calculate_plan(&direct, &stored, &water, 1000).ok_or("direct plan missing")?;
        let direct_task = task::Task::new(&direct, direct_plan);
        assert!(super::supports_wireless_task(&direct_task));

        let chain = Graph(vec![root, stage(honey.clone(), lava)]);
        let mut stored = List::default();
        stored.add(&honey, 1000);
        let chained_plan =
            task::calculate_plan(&chain, &stored, &water, 1000).ok_or("chained plan missing")?;
        let chained_task = task::Task::new(&chain, chained_plan);
        assert!(crate::fluid_processing::supports(&chained_task));
        assert!(!super::supports_wireless_task(&chained_task));
        Ok(())
    }

    #[test]
    fn published_pages_and_max_are_independent_of_amount_edits() -> Result<(), &'static str> {
        use super::{Browser, NEXT, TOGGLE};
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut list = Browser::default();
        assert_eq!(list.window(40, 36), 0..36);
        assert!(list.admit_max(now));
        let mut second = list.navigate(NEXT).ok_or("lost second page")?;
        assert_eq!(second.window(40, 36), 36..40);
        let mut tree = second.navigate(TOGGLE).ok_or("lost tree")?;
        assert!(tree.tree);
        assert_eq!(tree.window(5, 4), 0..4);
        assert!(!tree.admit_max(now + Duration::from_millis(4999)));
        assert!(tree.admit_max(now + Duration::from_secs(5)));
        Ok(())
    }

    #[test]
    fn quantities_do_not_trim_non_ascii_spaces() {
        for (fluid, text, expected) in [
            (false, "4.75", Quantity(4)),
            (true, "1.00001235", Quantity(81001)),
        ] {
            assert_eq!(Quantity::parse(text, fluid), Some(expected));
            assert_eq!(
                Quantity::parse(&format!(" \t{text}\r\n "), fluid),
                Some(expected)
            );
            for space in ['\u{a0}', '\u{2003}', '\u{202f}', '\u{3000}'] {
                for input in [
                    format!("{space}{text}"),
                    format!("{text}{space}"),
                    format!(" {space}{text}{space} "),
                ] {
                    assert_eq!(Quantity::parse(&input, fluid), None);
                }
            }
            for invalid in ["", " ", "0", "-1", "NaN", "inf", "1e99"] {
                assert_eq!(Quantity::parse(invalid, fluid), None);
            }
        }
    }

    #[test]
    fn exact_fabric_demand_preserves_recipe_boundaries() {
        assert_eq!(Quantity::parse("0.00001235", true), Some(Quantity(1)));
        assert_eq!(Quantity::parse("0.000012", true), None);
        assert_eq!(Quantity::parse("1.00001235", true), Some(Quantity(81001)));
        assert_eq!(Quantity(1).step(1, true), Quantity(81001));
        assert_eq!(Quantity(81001).step(-1, true), Quantity(1));
        assert_eq!(Quantity::parse("4.75", false), Some(Quantity(4)));
        for text in ["", "0", "-1", "NaN", "inf", "1e99"] {
            assert_eq!(Quantity::parse(text, true), None);
        }
        assert_eq!(Quantity(1).input(true), "0.000012346");
        assert_eq!(Quantity(81000).input(true), "1");
        for n in 1..=81001 {
            assert_eq!(
                Quantity::parse(&Quantity(n).input(true), true),
                Some(Quantity(n))
            );
        }
        for units in [1, 80, 81, 82, 80999, 81000, 81001, 970003] {
            for output_mb in [1, 125, 250, 1000] {
                assert_eq!(
                    Quantity(units).planning_units(true).div_ceil(output_mb),
                    units.div_ceil(81 * output_mb)
                );
            }
        }
    }
}
