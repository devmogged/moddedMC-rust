//! Partial native ports of Nature's Compass 3.3.1 and Explorer's Compass 3.3.2.
//! The original releases are CC BY-NC-SA 4.0; authorized art is staged at pack time.
mod biome_search;
mod biome_spiral;
mod biome_tags;
mod config;
mod global_catalog;
mod group_search;
mod hud;
mod state;
mod structure_search;
mod teleport;

use moddedmc_api::{
    Command, InterfaceUnavailable, Menu, MenuButton, Mod, Player, Pos, RegistrationError, Registry,
    chunks::{self, ChunkTickets},
    commands::{self, Argument, Branch, Commands, Node},
    content::{self, Content, World, WorldExtension},
    entities::{self, Entities, EntitiesExtension},
    interaction::{
        self, Interaction, InteractionExtension, PlayerStackData, PlayerStackDataDebit, UseItem,
        UseResult,
    },
    items::{self, Item, ItemDefaults, ItemWearGauge},
    lifecycle::{self, Lifecycle},
    mobs::{self, Mobs, MobsExtension},
    tags::{self, Tags},
    worldgen_environment::{self, BiomeWeather, Environment},
    worldgen_lookup::{self, Lookup, RegistryLookup, StructureGroups, Structures, WorldgenLookup},
};
use state::{EXPLORER, NATURE, State, Status};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock},
};

struct Host {
    commands: Commands,
    items: ItemDefaults,
    content: Content,
    entities: Entities,
    interaction: Interaction,
    stacks: PlayerStackData,
    debit: Option<PlayerStackDataDebit>,
    biomes: WorldgenLookup,
    environment: Environment,
    registry: RegistryLookup,
    structures: Structures,
    groups: Option<StructureGroups>,
    tags: Tags,
    modes: Option<Mobs>,
    travel: Option<ChunkTickets>,
    lifecycle: Option<Lifecycle>,
}
static HOST: OnceLock<Host> = OnceLock::new();
static CONFIG: OnceLock<(config::Options, config::Options)> = OnceLock::new();

fn options(item: &str) -> Option<&'static config::Options> {
    CONFIG
        .get()
        .map(|(nature, explorer)| if item == NATURE { nature } else { explorer })
}

fn structure_groups(host: &Host, world: World<'_>) -> Vec<group_search::Group> {
    host.groups
        .and_then(|api| api.groups(world))
        .unwrap_or_default()
        .into_iter()
        .map(|g| group_search::Group {
            id: g.id,
            members: g.members,
        })
        .collect()
}

/// The exact catalog presented by a dialog. A successful world lookup with
/// zero entries is distinct from an unavailable world lookup. Group order and
/// member order are part of the snapshot: both affect the selected structure.
#[derive(Clone, Debug, PartialEq)]
struct Catalog {
    targets: Vec<String>,
    dimensions: HashMap<String, Vec<String>>,
    tags: HashMap<String, Vec<String>>,
    weather: HashMap<String, BiomeWeather>,
    unavailable: HashSet<String>,
    groups: Vec<group_search::Group>,
    offered_groups: Vec<usize>,
}

impl Catalog {
    fn current(
        host: &Host,
        world: World<'_>,
        item: &str,
        options: &config::Options,
    ) -> Option<Self> {
        let snapshot = host.registry.snapshot()?;
        let (entries, registry, local) = if item == NATURE {
            (
                snapshot.biomes,
                "worldgen/biome",
                host.biomes.biomes(world)?,
            )
        } else {
            (
                snapshot.structures,
                "worldgen/structure",
                host.structures.structures(world)?,
            )
        };
        let global = global_catalog::GlobalCatalog::from_complete(Some(
            entries
                .into_iter()
                .map(|entry| global_catalog::Entry {
                    id: entry.id,
                    generating_dimensions: entry.generating_dimensions,
                })
                .collect(),
        ))
        .ok()?;
        let hidden: HashSet<_> = host
            .tags
            .values(registry, "c:hidden_from_locator_selection")
            .unwrap_or_default()
            .into_iter()
            .collect();
        let dimension = world.dimension_id()?;
        let local: HashSet<_> = local.into_iter().collect();
        let mut targets = Vec::new();
        let mut dimensions = HashMap::new();
        let mut tags = HashMap::new();
        let mut weather = HashMap::new();
        let mut unavailable = HashSet::new();
        for entry in global.visible(&hidden, |id| options.blocked(id)) {
            if !entry.may_generate_in(dimension) || !local.contains(&entry.id) {
                unavailable.insert(entry.id.clone());
            }
            if item == NATURE {
                let mut memberships = host
                    .tags
                    .memberships(registry, &entry.id)
                    .unwrap_or_default();
                memberships.sort_unstable();
                memberships.dedup();
                tags.insert(entry.id.clone(), memberships);
                if let Some(settings) = host.environment.weather(&entry.id) {
                    weather.insert(entry.id.clone(), settings);
                }
            }
            targets.push(entry.id.clone());
            dimensions.insert(entry.id.clone(), entry.generating_dimensions.clone());
        }
        let groups = if item == EXPLORER {
            structure_groups(host, world)
        } else {
            Vec::new()
        };
        let searchable: Vec<_> = targets
            .iter()
            .filter(|id| !unavailable.contains(*id))
            .cloned()
            .collect();
        let offered_groups = group_search::offered_groups(&groups, &searchable);
        Some(Self {
            targets,
            dimensions,
            tags,
            weather,
            unavailable,
            groups,
            offered_groups,
        })
    }
}

const MAX_JOBS: usize = 32;
const MENU_TTL: u64 = 1200;
const PAGE: usize = 18;
const WIDE_ROW_WIDTH: u16 = 280;
const FILTER: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuPage {
    Targets(usize),
    Groups(usize),
}

impl MenuPage {
    fn contains(page: usize, index: usize, count: usize) -> bool {
        index < count && index / PAGE == page
    }

    fn adjacent(page: usize, index: usize, count: usize) -> bool {
        index < count.div_ceil(PAGE) && page.abs_diff(index) == 1
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TargetSort {
    #[default]
    Name,
    Source,
    Tags,
    Dimension,
    Cost,
    Rainfall,
    Temperature,
    Group,
}

impl TargetSort {
    fn next(self, item: &str) -> Self {
        match self {
            Self::Name => Self::Source,
            Self::Source if item == NATURE => Self::Tags,
            Self::Source | Self::Tags => Self::Dimension,
            Self::Dimension => Self::Cost,
            Self::Cost if item == EXPLORER => Self::Group,
            Self::Cost => Self::Rainfall,
            Self::Rainfall => Self::Temperature,
            Self::Temperature | Self::Group => Self::Name,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Source => "Source",
            Self::Tags => "Tags",
            Self::Dimension => "Dimension",
            Self::Cost => "XP cost",
            Self::Rainfall => "Rainfall",
            Self::Temperature => "Temperature",
            Self::Group => "Group",
        }
    }
}

#[derive(Clone)]
struct Selection {
    item: &'static str,
    entity: i32,
    // Stack nonce identifies the inventory CAS; page token identifies the
    // exact displayed dialog. Navigating must not rewrite the inventory.
    token: u128,
    page: MenuPage,
    sort: TargetSort,
    filter: String,
    state: State,
    expected: Vec<u8>,
    // Compute display labels once per dialog, not on each comparison or
    // revalidation. Keep raw tag IDs for exact filters and stale-menu checks.
    category_labels: HashMap<String, String>,
    targets: Vec<String>,
    dimensions: HashMap<String, Vec<String>>,
    tags: HashMap<String, Vec<String>>,
    weather: HashMap<String, BiomeWeather>,
    unavailable: HashSet<String>,
    groups: Vec<group_search::Group>,
    offered_groups: Vec<usize>,
    dimension: String,
    expires: u64,
}

impl Selection {
    fn climate_value(&self, id: &str) -> f32 {
        // The release uses zero for biomes absent from the synced registry.
        self.weather.get(id).map_or(0.0, |weather| match self.sort {
            TargetSort::Rainfall => weather.downfall,
            TargetSort::Temperature => weather.temperature,
            _ => 0.0,
        })
    }

    fn displayed_targets(&self) -> Vec<&String> {
        // The release reserves $ for displayed categories, never raw tag IDs.
        let category = self.filter.strip_prefix('$');
        let matches =
            |value: &str| category.is_none() && value.to_ascii_lowercase().contains(&self.filter);
        let group_id = |id: &str| group_search::group_for(&self.groups, id).map(|g| g.id.as_str());
        let mut targets: Vec<_> = self
            .targets
            .iter()
            .filter(|id| {
                // Both releases reserve @ for the source alone. Native registries
                // expose the namespace, not the NeoForge client mod display name.
                if let Some(source) = self.filter.strip_prefix('@') {
                    return id
                        .split_once(':')
                        .is_some_and(|(ns, _)| ns.contains(source));
                }
                matches(id)
                    || matches(&id.replace('_', " "))
                    || self
                        .dimensions
                        .get(*id)
                        .is_some_and(|dims| dims.iter().any(|dim| matches(dim)))
                    || self
                        .tags
                        .get(*id)
                        .is_some_and(|tags| tags.iter().any(|tag| matches(tag)))
                    || self.category_labels.get(*id).is_some_and(|name| {
                        name.to_ascii_lowercase()
                            .contains(category.unwrap_or(&self.filter))
                    })
                    || group_id(id).is_some_and(matches)
            })
            .collect();
        // Canonical catalog order remains unchanged for stale-catalog checks.
        match self.sort {
            TargetSort::Name => {}
            TargetSort::Source => targets.sort_by(|a, b| {
                let source = |id: &str| id.find(':').unwrap_or(0);
                a[..source(a)].cmp(&b[..source(b)])
            }),
            TargetSort::Tags => targets.sort_by_key(|id| self.category_labels.get(*id)),
            TargetSort::Dimension => targets.sort_by_key(|id| self.dimensions.get(*id)),
            TargetSort::Rainfall | TargetSort::Temperature => {
                targets.sort_by(|a, b| self.climate_value(a).total_cmp(&self.climate_value(b)))
            }
            TargetSort::Cost => targets.sort_by_key(|id| {
                options(self.item).map_or(0, |opts| {
                    opts.costs.quote(config::SearchIntent::Target(id)).levels
                })
            }),
            TargetSort::Group => {
                targets.sort_by_cached_key(|id| group_search::sort_key(&self.groups, id));
            }
        }
        targets
    }

    fn group_for_action<'a>(
        &self,
        groups: &'a [group_search::Group],
        target: &str,
        next: bool,
    ) -> Option<&'a group_search::Group> {
        fn resolve<'a>(
            groups: &'a [group_search::Group],
            target: &str,
            next: bool,
        ) -> Option<&'a group_search::Group> {
            if next {
                group_search::group_for(groups, target)
            } else {
                groups.iter().find(|group| group.id == target)
            }
        }
        let shown = resolve(&self.groups, target, next)?;
        let live = resolve(groups, target, next)?;
        // Member order affects placement planning and first-match results.
        // A stale dialog must never authorize a changed set or a different
        // first-registered group for the same found member.
        (shown == live).then_some(live)
    }

    fn catalog_matches(&self, catalog: &Catalog) -> bool {
        self.targets == catalog.targets
            && self.dimensions == catalog.dimensions
            && self.tags == catalog.tags
            && self.weather == catalog.weather
            && self.unavailable == catalog.unavailable
            && self.groups == catalog.groups
            && self.offered_groups == catalog.offered_groups
    }

    fn can_next(&self) -> bool {
        let Some(options) = options(self.item) else {
            return false;
        };
        self.can_next_with_limit(options.max_next)
    }

    fn can_next_with_limit(&self, max_next: usize) -> bool {
        self.state.status == Status::Found
            && self.state.dimension == self.dimension
            && self.targets.contains(&self.state.target)
            && !self.unavailable.contains(&self.state.target)
            && max_next > 0
            && self.state.previous.len() <= max_next
            && if self.state.is_group {
                group_search::group_for(&self.groups, &self.state.target).is_some_and(|group| {
                    self.offered_groups
                        .iter()
                        .any(|&i| self.groups.get(i) == Some(group))
                })
            } else {
                true
            }
    }

    fn allows(&self, kind: &str, index: usize) -> bool {
        match (self.page, kind) {
            (MenuPage::Targets(page), "pick") => {
                MenuPage::contains(page, index, self.displayed_targets().len())
            }
            (MenuPage::Targets(page), "page") => {
                MenuPage::adjacent(page, index, self.displayed_targets().len())
            }
            (MenuPage::Targets(_), "sort" | "filter") => index == 0,
            (MenuPage::Targets(_), "groups") => index == 0 && !self.offered_groups.is_empty(),
            (MenuPage::Targets(_), "next") => index == 0 && self.can_next(),
            (_, "teleport") => index == 0 && self.state.tracker().is_some(),
            (MenuPage::Groups(page), "gpick") => {
                MenuPage::contains(page, index, self.offered_groups.len())
            }
            (MenuPage::Groups(page), "groups") => {
                MenuPage::adjacent(page, index, self.offered_groups.len())
            }
            (MenuPage::Groups(_), "page") => index == 0 && !self.targets.is_empty(),
            _ => false,
        }
    }
}

enum Search {
    Disabled,
    Biome(biome_search::Search),
    Structure(structure_search::Search),
    Group(group_search::Search),
}

impl Search {
    fn progress(&self) -> (u32, Option<i32>) {
        match self {
            Self::Disabled => (0, Some(0)),
            Self::Biome(search) => (search.samples(), Some(search.radius())),
            Self::Structure(search) => search.progress(),
            Self::Group(search) => search.progress(),
        }
    }

    fn failure_progress(&self) -> (u32, Option<i32>) {
        match self {
            Self::Structure(search) => search.failure_progress(),
            Self::Group(search) => search.failure_progress(),
            _ => self.progress(),
        }
    }
}

fn progress_message(item: &str, target: &str, progress: Option<(u32, Option<i32>)>) -> String {
    let mut message = format!("Compass search in progress. {target}");
    if let Some((samples, radius)) = progress {
        message.push_str(&format!("; {samples} samples"));
        if let Some(radius) = radius {
            let quantum = if item == NATURE { 500 } else { 250 };
            let rounded = (radius / quantum) * quantum;
            message.push_str(&format!("; radius {rounded} blocks"));
        }
    }
    message.push('.');
    message
}

struct Job {
    owner: String,
    entity: i32,
    item: &'static str,
    state: State,
    // Upstream find-next workers report the previous actual structure ID on
    // exhaustion, even while the searching stack identifies its group.
    failure_target: String,
    expected: Vec<u8>,
    search: Search,
}

impl Job {
    fn key(&self) -> (i32, u128) {
        (self.entity, self.state.nonce)
    }
}

#[derive(Default)]
struct Runtime {
    menus: HashMap<String, Selection>,
    // A page click consumes its displayed menu before inventory validation.
    // Retain a lease so a concurrent new use/reset can invalidate the page
    // even when it intentionally does not open a replacement dialog.
    navigation: HashMap<String, (u128, u64)>,
    jobs: Vec<Job>,
    teleports: HashMap<String, teleport::Pending>,
    in_flight: HashSet<(i32, u128)>,
}

impl Runtime {
    /// The same player can own multiple jobs with identical registry IDs
    /// and targets. Only the durable nonce of the used stack identifies
    /// the active worker. An in-flight worker may not have a readable
    /// progress snapshot, but must still be treated as active.
    fn active_progress(&self, key: (i32, u128)) -> Option<Option<(u32, Option<i32>)>> {
        self.jobs
            .iter()
            .find(|job| job.key() == key)
            .map(|job| Some(job.search.progress()))
            .or_else(|| self.in_flight.contains(&key).then_some(None))
    }

    /// Reserve one exact stack while the caller performs the host's atomic
    /// inventory transaction outside the runtime lock. Repeated/stale actions
    /// cannot admit two workers for the same nonce, even during an in-flight
    /// world tick or while a prior worker still owns that stack.
    fn reserve_search(&mut self, key: (i32, u128)) -> bool {
        if self.jobs.len() + self.in_flight.len() >= MAX_JOBS
            || self.jobs.iter().any(|job| job.key() == key)
        {
            return false;
        }
        self.in_flight.insert(key)
    }

    fn settle_search(&mut self, key: (i32, u128), job: Option<Job>) {
        if self.in_flight.remove(&key)
            && let Some(job) = job
        {
            self.jobs.push(job);
        }
    }

    fn clear_dialog(&mut self, owner: &str) {
        self.menus.remove(owner);
        self.navigation.remove(owner);
    }

    fn take_action(
        &mut self,
        owner: &str,
        token: u128,
        time: u64,
        kind: &str,
        index: usize,
    ) -> Option<Selection> {
        if !self
            .menus
            .get(owner)
            .is_some_and(|m| m.token == token && m.expires >= time && m.allows(kind, index))
        {
            return None;
        }
        let selection = self.menus.remove(owner)?;
        if matches!(kind, "page" | "groups" | "sort" | "filter") {
            self.navigation
                .insert(owner.into(), (token, selection.expires));
        }
        Some(selection)
    }

    fn publish_navigation(
        &mut self,
        owner: &str,
        old_token: u128,
        time: u64,
        selection: Selection,
    ) -> bool {
        if self.menus.contains_key(owner)
            || !self
                .navigation
                .get(owner)
                .is_some_and(|&(token, expires)| token == old_token && expires >= time)
        {
            return false;
        }
        self.navigation.remove(owner);
        self.menus.insert(owner.into(), selection);
        true
    }

    fn abandon_navigation(&mut self, owner: &str, old_token: u128) {
        if self
            .navigation
            .get(owner)
            .is_some_and(|&(token, _)| token == old_token)
        {
            self.navigation.remove(owner);
        }
    }
}

/// Only invoke the inventory/XP transaction after a successful reservation.
/// The operation must be a single host call that either debits and changes
/// the exact stack together or does neither. The search worker never charges
/// on finding/exhausting a result, preventing duplicate debits on tick retries.
fn execute_reserved_search(reserved: bool, transact: impl FnOnce() -> bool) -> bool {
    reserved && transact()
}
static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
static HAS_TELEPORTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HAS_RUNTIME_WORK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn has_teleports() -> bool {
    HAS_TELEPORTS.load(std::sync::atomic::Ordering::Relaxed)
}

fn with_runtime<T>(f: impl FnOnce(&mut Runtime) -> T) -> T {
    let mut state = RUNTIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let rt = state.get_or_insert_with(Runtime::default);
    let out = f(rt);
    HAS_TELEPORTS.store(
        !rt.teleports.is_empty(),
        std::sync::atomic::Ordering::Relaxed,
    );
    HAS_RUNTIME_WORK.store(
        !rt.jobs.is_empty() || !rt.menus.is_empty() || !rt.navigation.is_empty(),
        std::sync::atomic::Ordering::Relaxed,
    );
    out
}

fn horizontal_distance(player: moddedmc_api::Position, target: Pos) -> i32 {
    let dx = f64::from(target.x) - player.x.floor();
    let dz = f64::from(target.z) - player.z.floor();
    ((dx * dx + dz * dz) as f32).sqrt() as i32
}

fn search_tooltip(item: &str, intent: config::SearchIntent<'_>, description: &str) -> String {
    let levels = options(item).map_or(0, |opts| opts.costs.quote(intent).levels);
    if levels == 0 {
        description.into()
    } else {
        format!("{description} (cost: {levels} XP level(s))")
    }
}

fn wear_message(item: &str, state: &State) -> Option<String> {
    let durability = options(item)?.costs.durability;
    if durability == 0 {
        return None;
    }
    let remaining = durability.saturating_sub(state.wear);
    Some(format!("Compass uses remaining: {remaining}/{durability}."))
}

fn open_menu(player: &Player<'_>, selection: &Selection, page: usize) {
    let nonce = selection.token;
    let start = page.saturating_mul(PAGE);
    let targets = selection.displayed_targets();
    let mut buttons: Vec<_> = targets
        .iter()
        .copied()
        .enumerate()
        .skip(start)
        .take(PAGE)
        .map(|(index, id)| MenuButton {
            label: match selection.sort {
                TargetSort::Rainfall | TargetSort::Temperature => {
                    format!("{id} ({:?})", selection.climate_value(id))
                }
                _ => id.clone(),
            },
            tooltip: {
                let dimensions = selection
                    .dimensions
                    .get(id)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let generation = if dimensions.is_empty() {
                    "No generating dimensions".into()
                } else {
                    format!("Generates in: {}", dimensions.join(", "))
                };
                let generation = match selection.weather.get(id) {
                    Some(weather) => format!(
                        "{generation}. Temperature: {:?}. Rainfall: {:?}",
                        weather.temperature, weather.downfall
                    ),
                    None => generation,
                };
                let generation = match selection.category_labels.get(id) {
                    Some(label) => format!("{generation}. Tags: {label}"),
                    None => generation,
                };
                if selection.unavailable.contains(id) {
                    format!("{generation}. Target is not available in this dimension.")
                } else {
                    search_tooltip(
                        selection.item,
                        config::SearchIntent::Target(id),
                        &format!("{generation}. Search from your current position"),
                    )
                }
            },
            action: format!("compasses:pick/{nonce:x}/{index}"),
        })
        .collect();
    if page > 0 {
        buttons.push(MenuButton {
            label: "Previous page".into(),
            tooltip: String::new(),
            action: format!("compasses:page/{nonce:x}/{}", page - 1),
        });
    }
    if start + PAGE < targets.len() {
        buttons.push(MenuButton {
            label: "Next page".into(),
            tooltip: String::new(),
            action: format!("compasses:page/{nonce:x}/{}", page + 1),
        });
    }
    if !selection.offered_groups.is_empty() {
        buttons.push(MenuButton {
            label: "Search groups".into(),
            tooltip: "Search all structures in a structure set".into(),
            action: format!("compasses:groups/{nonce:x}/0"),
        });
    }
    if selection.can_next() {
        buttons.push(MenuButton {
            label: "Find next / retry".into(),
            tooltip: search_tooltip(
                selection.item,
                config::SearchIntent::FindNext(&selection.state.target),
                &selection.state.target,
            ),
            action: format!("compasses:next/{nonce:x}/0"),
        });
    }
    if teleport::offered(player, selection) {
        buttons.push(teleport::button(nonce));
    }
    buttons.push(MenuButton {
        label: format!("Sort: {}", selection.sort.label()),
        tooltip: "Cycle target sort order".into(),
        action: format!("compasses:sort/{nonce:x}/0"),
    });
    let mut body = match selection.state.status {
        Status::Found => selection
            .state
            .previous
            .last()
            .map_or_else(String::new, |p| {
                let target = format!(
                    "{} in {}",
                    selection.state.target, selection.state.dimension
                );
                let suffix = if selection.state.dimension != selection.dimension {
                    "Return to the target dimension to follow the needle. Or select a new target here."
                } else if selection.can_next() {
                    "Select a target or find next."
                } else {
                    "Select a target."
                };
                if options(selection.item).is_some_and(|options| options.display_coordinates) {
                    let coordinates = format!("{target}: X {}, Z {}.", p.x, p.z);
                    if selection.state.dimension == selection.dimension {
                        format!("{coordinates} Distance: {} blocks. {suffix}", horizontal_distance(player.position(), *p))
                    } else {
                        format!("{coordinates} {suffix}")
                    }
                } else {
                    format!("{target}. {suffix}")
                }
            }),
        Status::Failed => {
            let target = &selection.state.target;
            match selection.state.failure_stats {
                Some(stats) => {
                    let details = stats.details(selection.item).replace('\n', ". ");
                    let details = if details.is_empty() { String::new() } else { format!(" {details}.") };
                    format!("Previous search for {target} failed.{details} Select a target to retry.")
                }
                None => format!("Previous search for {target} failed or was interrupted. Select a target to retry."),
            }
        }
        _ => "Select a target in this dimension.".into(),
    };
    if let Some(wear) = wear_message(selection.item, &selection.state) {
        body.push(' ');
        body.push_str(&wear);
    }
    if !selection.filter.is_empty() {
        body.push_str(&format!(" Filter: {}.", selection.filter));
    }
    body.push_str(" Close the dialog and use /compasses filter <text> to search; /compasses filter clears the filter.");
    let menu = Menu {
        title: if selection.item == NATURE {
            "Nature's Compass"
        } else {
            "Explorer's Compass"
        }
        .into(),
        body,
        buttons,
    };
    if selection.item == EXPLORER
        || matches!(
            selection.sort,
            TargetSort::Rainfall | TargetSort::Temperature
        )
    {
        player.show_menu_with_layout(&menu, 1, WIDE_ROW_WIDTH);
    } else {
        player.show_menu(&menu);
    }
}

fn open_group_menu(player: &Player<'_>, selection: &Selection, page: usize) {
    let nonce = selection.token;
    let start = page.saturating_mul(PAGE);
    let mut buttons: Vec<_> = selection
        .offered_groups
        .iter()
        .enumerate()
        .skip(start)
        .take(PAGE)
        .filter_map(|(index, &group)| {
            let group = selection.groups.get(group)?;
            Some(MenuButton {
                label: group.id.clone(),
                tooltip: search_tooltip(
                    selection.item,
                    config::SearchIntent::Group(&group.id),
                    &format!("Search {} member structures", group.members.len()),
                ),
                action: format!("compasses:gpick/{nonce:x}/{index}"),
            })
        })
        .collect();
    if page > 0 {
        buttons.push(MenuButton {
            label: "Previous page".into(),
            tooltip: String::new(),
            action: format!("compasses:groups/{nonce:x}/{}", page - 1),
        });
    }
    if start + PAGE < selection.offered_groups.len() {
        buttons.push(MenuButton {
            label: "Next page".into(),
            tooltip: String::new(),
            action: format!("compasses:groups/{nonce:x}/{}", page + 1),
        });
    }
    buttons.push(MenuButton {
        label: "Search individual structures".into(),
        tooltip: String::new(),
        action: format!("compasses:page/{nonce:x}/0"),
    });
    if teleport::offered(player, selection) {
        buttons.push(teleport::button(nonce));
    }
    let mut body = "Select a structure set to search all its members.".to_owned();
    if let Some(wear) = wear_message(selection.item, &selection.state) {
        body.push(' ');
        body.push_str(&wear);
    }
    player.show_menu_with_layout(
        &Menu {
            title: "Explorer's Compass: Groups".into(),
            body,
            buttons,
        },
        1,
        WIDE_ROW_WIDTH,
    );
}

fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    let Some(host) = HOST.get() else {
        return UseResult::Fail;
    };
    let item = match ctx.item {
        NATURE => NATURE,
        EXPLORER => EXPLORER,
        _ => return UseResult::Pass,
    };
    let Some(options) = options(item) else {
        return UseResult::Fail;
    };
    let Some(entity) = ctx.player else {
        return UseResult::Fail;
    };
    let Some(player) = entity.as_player() else {
        return UseResult::Fail;
    };
    // Every new use supersedes the previous dialog, even when the new
    // compass is already searching or has no targets in this dimension.
    // It must not cancel another stack's active worker.
    with_runtime(|rt| {
        rt.clear_dialog(player.name());
    });
    if ctx.stack.count() != 1 {
        player.send_message("Separate stacked compasses before use.");
        return UseResult::Fail;
    }
    let Some(dimension) = ctx.world.dimension_id() else {
        return UseResult::Fail;
    };
    let mut state = ctx
        .stack
        .data()
        .and_then(|bytes| State::decode(item, &bytes))
        .unwrap_or_else(State::blank);
    // Sneak-use clears the selected target without opening a dialog.
    // The new nonce also invalidates stale clicks and in-flight search results.
    if ctx.sneaking() {
        let old_nonce = state.nonce;
        state.reset_search();
        let Some(blank) = state.encode(item) else {
            return UseResult::Fail;
        };
        if !ctx.stack.set_lodestone(&blank, None) {
            return UseResult::Fail;
        }
        with_runtime(|rt| {
            rt.jobs.retain(|job| job.key() != (entity.id(), old_nonce));
        });
        return UseResult::Success;
    }
    if state.broken(options.costs.durability) {
        player.send_message("Compass is broken. Repair it with a vanilla compass.");
        return UseResult::Success;
    }
    if state.status == Status::Searching {
        let active = with_runtime(|rt| {
            let key = (entity.id(), state.nonce);
            if state.dimension != dimension {
                // A cross-dimension use explicitly retires the old worker.
                // An already-running probe cannot publish over the new nonce.
                rt.jobs.retain(|job| job.key() != key);
                None
            } else {
                rt.active_progress(key)
            }
        });
        if let Some(progress) = active {
            player.action_bar(&progress_message(item, &state.target, progress));
            return UseResult::Success;
        }
        state.interrupt();
    } else {
        state.nonce = state::nonce();
    }
    let Some(expected) = state.encode(item) else {
        return UseResult::Fail;
    };
    // Keep the vanilla compass component consistent with the saved state, even
    // for a malformed, interrupted or migrated stack or an empty catalog.
    if !ctx.stack.set_lodestone(&expected, state.tracker()) {
        return UseResult::Fail;
    }
    let Some(catalog) = Catalog::current(host, ctx.world, item, options) else {
        player.send_message("Compass lookup is unavailable in this world.");
        return UseResult::Fail;
    };
    if catalog.targets.is_empty() {
        player.send_message("No selectable targets in the registry.");
        return UseResult::Success;
    }
    let selection = Selection {
        item,
        entity: entity.id(),
        token: state::nonce(),
        page: MenuPage::Targets(0),
        sort: TargetSort::default(),
        filter: String::new(),
        state,
        expected,
        targets: catalog.targets,
        dimensions: catalog.dimensions,
        category_labels: catalog
            .tags
            .iter()
            .map(|(id, tags)| (id.clone(), biome_tags::label(tags)))
            .collect(),
        tags: catalog.tags,
        weather: catalog.weather,
        unavailable: catalog.unavailable,
        groups: catalog.groups,
        offered_groups: catalog.offered_groups,
        dimension: dimension.into(),
        expires: moddedmc_api::tick_count().saturating_add(MENU_TTL),
    };
    with_runtime(|rt| {
        rt.menus.insert(player.name().to_owned(), selection.clone());
    });
    open_menu(&player, &selection, 0);
    UseResult::Success
}

fn start_search(
    player: &Player<'_>,
    selection: Selection,
    target: String,
    next: bool,
    is_group: bool,
) {
    let Some(host) = HOST.get() else {
        return;
    };
    let Some(options) = options(selection.item) else {
        return;
    };
    let _ = player.with_entity_context(|world, entity| {
        if entity.id() != selection.entity
            || world.dimension_id() != Some(selection.dimension.as_str())
            || !host
                .stacks
                .contains(player, selection.item, &selection.expected)
        {
            player.send_message("Compass or dimension changed. Open the compass again.");
            return;
        }
        // A datapack reload may have changed visibility or group membership
        // since this dialog was sent. Authorize against the live registry.
        let Some(catalog) = Catalog::current(host, world, selection.item, options) else {
            player.send_message("Compass lookup is unavailable in this world.");
            return;
        };
        // A search click must authorize the same snapshot as page navigation.
        // Merely finding the selected ID again misses changed registry/group
        // order and hidden-tag reloads that leave that particular ID present.
        if !selection.catalog_matches(&catalog) {
            player.send_message("Compass catalog changed. Open the compass again.");
            return;
        }
        let group = if is_group && selection.item == EXPLORER {
            let Some(group) = selection.group_for_action(&catalog.groups, &target, next) else {
                player.send_message("Compass group changed. Open the compass again.");
                return;
            };
            Some(group)
        } else {
            None
        };
        if (is_group
            && !group.is_some_and(|g| {
                catalog
                    .offered_groups
                    .iter()
                    .any(|&i| catalog.groups.get(i) == Some(g))
            }))
            || ((!is_group || next)
                && (!catalog.targets.contains(&target) || catalog.unavailable.contains(&target)))
        {
            player.send_message("Target is not available in this dimension.");
            return;
        }
        let intent = if next {
            config::SearchIntent::FindNext(&target)
        } else if is_group {
            config::SearchIntent::Group(&target)
        } else {
            config::SearchIntent::Target(&target)
        };
        let charge = options.costs.quote(intent);
        // Never charge separately from the stack CAS. Older hosts can still
        // execute free searches, but positive-cost searches require v2.
        if charge.levels != 0 && host.debit.is_none() {
            player.send_message("Compass search requires atomic XP charging.");
            return;
        }
        let mut state = selection.state;
        if state.broken(options.costs.durability) {
            player.send_message("Compass is broken. Repair it with a vanilla compass.");
            return;
        }
        let same = state.target == target
            && state.is_group == is_group
            && state.dimension == selection.dimension;
        if !next || !same || state.status != Status::Found {
            state.previous.clear();
        }
        if state.previous.len() > options.max_next {
            player.send_message("Find-next limit reached. Select the target again to reset.");
            return;
        }
        let failure_target = target.clone();
        state.target = group.map_or(target, |g| g.id.clone());
        state.is_group = is_group;
        state.dimension = selection.dimension;
        state.status = Status::Searching;
        state.failure_stats = None;
        let p = player.position();
        let origin = Pos {
            x: p.x.floor() as i32,
            y: p.y.floor() as i32,
            z: p.z.floor() as i32,
        };
        let mut longest_member = None;
        let search = if options.radius == 0 || (selection.item == NATURE && options.step == 0) {
            Some(Search::Disabled)
        } else if let Some(group) = group {
            group_search::plan(group, |member| host.structures.placements(world, member))
                .filter(|plan| !plan.is_empty())
                .map(|plan| {
                    longest_member = plan
                        .iter()
                        .flat_map(|p| &p.members)
                        .max_by_key(|id| id.len())
                        .cloned();
                    Search::Group(group_search::Search::with_limits(
                        origin,
                        state.previous.clone(),
                        plan,
                        options.radius,
                        options.max_samples,
                    ))
                })
        } else if selection.item == NATURE {
            host.biomes
                .height_bounds(world)
                .and_then(|(min, max)| {
                    biome_search::Search::new(
                        (origin.x, origin.y, origin.z),
                        min,
                        max.saturating_sub(1),
                        options.step,
                        options.radius,
                        options.max_samples,
                        state.previous.iter().map(|p| (p.x, p.y, p.z)).collect(),
                    )
                })
                .map(Search::Biome)
        } else {
            host.structures
                .placements(world, &state.target)
                // Registered but unplaced structure IDs remain visible in a
                // global catalog. They cannot start a paid search when
                // the active dimension has no actual placement set.
                .filter(|placements| !placements.is_empty())
                .map(|placements| {
                    Search::Structure(structure_search::Search::with_limits(
                        origin,
                        state.previous.clone(),
                        placements,
                        options.radius,
                        options.max_samples,
                    ))
                })
        };
        let Some(search) = search else {
            player.send_message("Search unavailable.");
            return;
        };
        let Some(expected) = state.encode(selection.item) else {
            player.send_message("Compass history is too large.");
            return;
        };
        // Reserve room for a discovery including a nonzero vertical locate
        // offset. This also reserves the extended history encoding when the
        // first nonzero offset arrives after a sequence of zero offsets.
        state.previous.push(Pos {
            y: if selection.item == EXPLORER { 16 } else { 0 },
            ..Pos::default()
        });
        // A successful non-creative search may introduce the MCc3 wear
        // field. Include those bytes in the worst-case size reservation.
        let previous_wear = state.wear;
        state.wear = state.successful_wear(options.costs.durability, false);
        let fits = state.encode(selection.item).is_some()
            && longest_member.is_none_or(|member| {
                let original = std::mem::replace(&mut state.target, member);
                let fits = state.encode(selection.item).is_some();
                state.target = original;
                fits
            });
        state.previous.pop();
        state.wear = previous_wear;
        if !fits {
            player.send_message("Compass history is too large.");
            return;
        }
        // Immediate item use holds the player's inventory while touching
        // Runtime. Never acquire inventory locks while holding Runtime.
        let key = (entity.id(), state.nonce);
        let reserved = with_runtime(|rt| rt.reserve_search(key));
        let accepted = execute_reserved_search(reserved, || {
            if let Some(debit) = host.debit {
                debit.replace_lodestone_debit(
                    player,
                    selection.item,
                    &selection.expected,
                    &expected,
                    None,
                    charge.levels,
                )
            } else {
                host.stacks.replace_lodestone(
                    player,
                    selection.item,
                    &selection.expected,
                    &expected,
                    None,
                )
            }
        });
        if reserved {
            with_runtime(|rt| {
                rt.settle_search(
                    key,
                    accepted.then(|| Job {
                        owner: player.name().into(),
                        entity: entity.id(),
                        item: selection.item,
                        state,
                        failure_target,
                        expected,
                        search,
                    }),
                );
            });
        }
        let message = if accepted {
            "Compass search started."
        } else if reserved
            && charge.levels != 0
            && host
                .stacks
                .contains(player, selection.item, &selection.expected)
        {
            // With the exact original stack still present, the atomic debit
            // most likely failed for insufficient levels. A concurrent change
            // remains possible; the host transaction is the authority.
            "Not enough XP levels or compass changed; retry."
        } else {
            "Compass search could not start; retry."
        };
        player.send_message(message);
    });
}

struct StructureResolver<'a> {
    host: Structures,
    world: World<'a>,
    target: &'a str,
}
impl structure_search::Resolver for StructureResolver<'_> {
    fn candidate(&mut self, placement: u32, x: i32, z: i32) -> Option<Pos> {
        self.host.spread_candidate(self.world, placement, x, z)
    }
    fn rings(&mut self, placement: u32) -> Lookup<Vec<Pos>> {
        self.host.ring_chunks(self.world, placement)
    }
    fn start(&mut self, placement: u32, x: i32, z: i32) -> Lookup<Pos> {
        self.host
            .structure_start(self.world, placement, self.target, x, z)
    }
}

impl group_search::Resolver for StructureResolver<'_> {
    fn candidate(&mut self, placement: u32, x: i32, z: i32) -> Option<Pos> {
        self.host.spread_candidate(self.world, placement, x, z)
    }
    fn rings(&mut self, placement: u32) -> Lookup<Vec<Pos>> {
        self.host.ring_chunks(self.world, placement)
    }
    fn start(&mut self, placement: u32, member: &str, x: i32, z: i32) -> Lookup<Pos> {
        self.host
            .structure_start(self.world, placement, member, x, z)
    }
}

fn tick(world: World<'_>, time: u64, _: &[content::ContentEvent]) {
    let Some(host) = HOST.get() else {
        return;
    };
    let run_hud = time.is_multiple_of(hud::HUD_INTERVAL);
    let run_teleports = has_teleports();
    let run_work = HAS_RUNTIME_WORK.load(std::sync::atomic::Ordering::Relaxed);
    if !run_hud && !run_teleports && !run_work {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    if run_hud {
        hud::tick(host, world, dimension, time);
    }
    if run_teleports {
        teleport::tick(host, world, dimension);
    }
    if !run_work {
        return;
    }
    // Cap total work per world tick, not per player; rotate pending jobs for fairness.
    let jobs = with_runtime(|rt| {
        rt.menus.retain(|_, menu| menu.expires >= time);
        rt.navigation.retain(|_, (_, expires)| *expires >= time);
        let mut selected = Vec::new();
        let mut i = 0;
        while i < rt.jobs.len() && selected.len() < 4 {
            if rt.jobs[i].state.dimension == dimension {
                let job = rt.jobs.remove(i);
                rt.in_flight.insert(job.key());
                selected.push(job);
            } else {
                i += 1;
            }
        }
        selected
    });
    for mut job in jobs {
        let keep = host
            .entities
            .with_entity(world, job.entity, |entity| {
                let Some(player) = entity.as_player() else {
                    return false;
                };
                if player.name() != job.owner
                    || player.dimension() != job.state.dimension
                    || !host.stacks.contains(&player, job.item, &job.expected)
                {
                    return false;
                }
                let result = match &mut job.search {
                    Search::Disabled => Lookup::Absent,
                    Search::Biome(search) => match search.advance(16, |x, y, z| {
                        host.biomes
                            .noise_biomes(world, &[Pos { x, y, z }])
                            .and_then(|ids| ids.first().map(|id| id == &job.state.target))
                    }) {
                        biome_search::SearchResult::Pending => Lookup::Pending,
                        biome_search::SearchResult::Found {
                            position: (x, y, z),
                            ..
                        } => Lookup::Found(Pos { x, y, z }),
                        biome_search::SearchResult::NotFound { .. } => Lookup::Absent,
                        biome_search::SearchResult::Unavailable => Lookup::Unavailable,
                    },
                    Search::Structure(search) => search.advance(&mut StructureResolver {
                        host: host.structures,
                        world,
                        target: &job.state.target,
                    }),
                    Search::Group(search) => {
                        match search.advance(&mut StructureResolver {
                            host: host.structures,
                            world,
                            target: "",
                        }) {
                            Lookup::Found(found) => {
                                job.state.target = found.structure;
                                Lookup::Found(found.position)
                            }
                            Lookup::Absent => Lookup::Absent,
                            Lookup::Pending => Lookup::Pending,
                            Lookup::Unavailable => Lookup::Unavailable,
                        }
                    }
                };
                let old_wear = job.state.wear;
                // The state and tracker are written together by the existing
                // exact-stack CAS. A failed/cancelled search never changes wear.
                let durability = options(job.item).map_or(0, |opts| opts.costs.durability);
                let result = if matches!(result, Lookup::Found(_)) && durability != 0 {
                    match host.modes.and_then(|m| m.game_mode(entity)) {
                        Some(mode) if (0..=3).contains(&mode) => {
                            job.state.wear = job.state.successful_wear(durability, mode == 1);
                            result
                        }
                        // Never grant an uncharged success when the host cannot
                        // establish whether the player has infinite materials.
                        _ => Lookup::Unavailable,
                    }
                } else {
                    result
                };
                let mut message = match result {
                    Lookup::Pending => return true,
                    Lookup::Found(pos) => {
                        job.state.previous.push(pos);
                        job.state.status = Status::Found;
                        if options(job.item).is_some_and(|options| options.display_coordinates) {
                            format!(
                                "Found {} at X {}, Z {} in {}.",
                                job.state.target, pos.x, pos.z, job.state.dimension
                            )
                        } else {
                            format!("Found {} in {}.", job.state.target, job.state.dimension)
                        }
                    }
                    Lookup::Absent => {
                        job.state.target.clone_from(&job.failure_target);
                        job.state.fail();
                        let (samples, radius) = job.search.failure_progress();
                        job.state.failure_stats =
                            Some(state::FailureStats::new(job.item, samples, radius));
                        format!("No {} found within the search limits.", job.state.target)
                    }
                    Lookup::Unavailable => {
                        job.state.target.clone_from(&job.failure_target);
                        job.state.fail();
                        format!("Search for {} unavailable.", job.state.target)
                    }
                };
                // A custom generator may return an unrepresentable result
                // (invalid resource ID, outside host tracker bounds, etc.).
                // Never leave the durable stack Searching or announce a
                // result whose tracker cannot be stored.
                let bytes = job.state.encode(job.item).or_else(|| {
                    job.state.wear = old_wear;
                    job.state.target.clone_from(&job.failure_target);
                    job.state.fail();
                    message = format!("Search for {} unavailable.", job.state.target);
                    job.state.encode(job.item)
                });
                if let Some(bytes) = bytes
                    && host.stacks.replace_lodestone(
                        &player,
                        job.item,
                        &job.expected,
                        &bytes,
                        job.state.tracker(),
                    )
                {
                    player.send_message(&message);
                    if job.state.status == Status::Found
                        && let Some(wear) = wear_message(job.item, &job.state)
                    {
                        player.send_message(&wear);
                    }
                }
                false
            })
            .unwrap_or(false);
        with_runtime(|rt| {
            rt.in_flight.remove(&job.key());
            if keep {
                rt.jobs.push(job);
            }
        });
    }
}

fn navigate(player: &Player<'_>, mut selection: Selection, token: u128) -> bool {
    let valid = HOST
        .get()
        .and_then(|host| {
            if !host
                .stacks
                .contains(player, selection.item, &selection.expected)
            {
                return Some(Err("Compass or dimension changed. Open the compass again."));
            }
            player.with_entity_context(|world, entity| {
                if entity.id() != selection.entity
                    || world.dimension_id() != Some(selection.dimension.as_str())
                {
                    return Err("Compass or dimension changed. Open the compass again.");
                }
                let catalog = options(selection.item)
                    .and_then(|opts| Catalog::current(host, world, selection.item, opts))
                    .ok_or("Compass lookup is unavailable in this world.")?;
                if !selection.catalog_matches(&catalog) {
                    return Err("Compass catalog changed. Open the compass again.");
                }
                Ok(())
            })
        })
        .unwrap_or(Err("Compass or dimension changed. Open the compass again."));
    if let Err(message) = valid {
        with_runtime(|rt| rt.abandon_navigation(player.name(), token));
        player.send_message(message);
        return false;
    }
    selection.token = state::nonce();
    // If another held-item use already opened a new menu, never
    // overwrite it with the older page navigation.
    let published = with_runtime(|rt| {
        rt.publish_navigation(
            player.name(),
            token,
            moddedmc_api::tick_count(),
            selection.clone(),
        )
    });
    if published {
        match selection.page {
            MenuPage::Groups(page) => open_group_menu(player, &selection, page),
            MenuPage::Targets(page) => open_menu(player, &selection, page),
        }
    }
    published
}

struct Compasses;

impl Mod for Compasses {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::Dimension)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        let interaction = interaction::require()?;
        interaction::require_stack_data_capacity(
            moddedmc_api::abi::MAX_STACK_DATA,
            moddedmc_api::abi::MAX_STACK_BYTES,
        )?;
        interaction.require_extension(InteractionExtension::ImmediateItemUse)?;
        interaction.require_extension(InteractionExtension::HeldTracker)?;
        let commands = commands::require()?;
        commands.require_tree()?;
        let _ = HOST.set(Host {
            commands,
            items: items::require_defaults()?,
            content,
            entities,
            interaction,
            stacks: interaction::require_player_stack_data()?,
            debit: interaction::require_player_stack_data_debit().ok(),
            biomes: worldgen_lookup::require()?,
            environment: worldgen_environment::require()?,
            registry: worldgen_lookup::require_registry()?,
            structures: worldgen_lookup::require_structures()?,
            groups: worldgen_lookup::require_groups().ok(),
            tags: tags::require()?,
            travel: content
                .require_extension(WorldExtension::LoadedSafeLandingNear)
                .ok()
                .and_then(|()| chunks::require_tickets("compasses").ok()),
            modes: mobs::require()
                .ok()
                .filter(|m| m.require_extension(MobsExtension::Taming).is_ok()),
            lifecycle: lifecycle::require().ok(),
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
        let load = |nature| {
            config::Options::load(
                moddedmc_api::data_dir(),
                nature,
                host.modes.is_some(),
                host.debit.is_some(),
                host.travel.is_some(),
            )
            .map_err(|error| {
                moddedmc_api::error(&format!("Invalid compass configuration: {error}"));
                RegistrationError::InvalidDefinition
            })
        };
        let _ = CONFIG.set((load(true)?, load(false)?));
        use fastnbt::Value;
        let defaults = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:compass".into())),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    Value::Int(1),
                )])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        // A vanilla carrier remains the fallback when release artwork is not staged.
        for (id, name) in [
            ("naturescompass:naturescompass", "Nature's Compass"),
            ("explorerscompass:explorerscompass", "Explorer's Compass"),
        ] {
            host.items.add_item(
                registry,
                &Item {
                    id,
                    display_name: name,
                    carrier: "minecraft:compass",
                    model: "minecraft:item/compass",
                },
                &defaults,
            )?;
        }
        if let Ok(items) = items::require()
            && items.supports_item_wear_gauge()
        {
            for id in [NATURE, EXPLORER] {
                let capacity = options(id).map_or(0, |config| config.costs.durability);
                if capacity != 0 {
                    items.item_wear_gauge(
                        registry,
                        id,
                        &ItemWearGauge {
                            data_key: "moddedmc:data",
                            prefix: "MCc3",
                            offset: state::WEAR_OFFSET,
                            capacity: i32::from(capacity),
                        },
                    )?;
                }
            }
        }
        host.commands.add_tree(
            registry,
            "compasses",
            "Filter the current compass catalog",
            0,
            None,
            &[
                Branch {
                    node: Node {
                        parent: None,
                        name: "filter",
                        argument: Argument::Literal,
                        tag: Some(FILTER),
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: Some(0),
                        name: "query",
                        argument: Argument::Greedy,
                        tag: Some(FILTER),
                    },
                    op_level: 0,
                },
            ],
        )?;
        host.interaction.on_use_item(registry, use_item)?;
        host.content.on_tick(registry, tick)?;
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag != FILTER {
            return 0;
        }
        let (Some(host), Some(player)) = (HOST.get(), command.player) else {
            return 0;
        };
        let filter = host.commands.string(&command, "query").unwrap_or_default();
        if filter.len() > 128 {
            command.reply("Compass filter must be at most 128 bytes.");
            return 0;
        }
        let selection = with_runtime(|rt| {
            let token = rt.menus.get(player.name())?.token;
            rt.take_action(
                player.name(),
                token,
                moddedmc_api::tick_count(),
                "filter",
                0,
            )
        });
        let Some(mut selection) = selection else {
            command.reply("Open a compass target catalog first.");
            return 0;
        };
        let token = selection.token;
        selection.filter = filter.trim().to_ascii_lowercase();
        selection.page = MenuPage::Targets(0);
        i32::from(navigate(&player, selection, token))
    }

    fn menu_click(&self, player: Player<'_>, action: &str) {
        let Some(action) = action.strip_prefix("compasses:") else {
            return;
        };
        let mut parts = action.split('/');
        let (Some(kind), Some(token), Some(index)) = (parts.next(), parts.next(), parts.next())
        else {
            return;
        };
        if parts.next().is_some() || kind == "filter" {
            return;
        }
        let (Ok(token), Ok(index)) = (u128::from_str_radix(token, 16), index.parse::<usize>())
        else {
            return;
        };
        let selection = with_runtime(|rt| {
            rt.take_action(
                player.name(),
                token,
                moddedmc_api::tick_count(),
                kind,
                index,
            )
        });
        let Some(mut selection) = selection else {
            return;
        };
        if kind == "teleport" {
            teleport::request(&player, selection);
            return;
        }
        if matches!(kind, "page" | "groups" | "sort") {
            selection.page = match kind {
                "groups" => MenuPage::Groups(index),
                "sort" => {
                    selection.sort = selection.sort.next(selection.item);
                    MenuPage::Targets(0)
                }
                _ => MenuPage::Targets(index),
            };
            navigate(&player, selection, token);
            return;
        }
        let target = match kind {
            "pick" => selection
                .displayed_targets()
                .get(index)
                .map(|id| ((*id).to_owned(), false)),
            "gpick" => selection
                .offered_groups
                .get(index)
                .and_then(|&i| selection.groups.get(i))
                .map(|g| (g.id.clone(), true)),
            "next" if index == 0 && selection.can_next() => {
                Some((selection.state.target.clone(), selection.state.is_group))
            }
            _ => None,
        };
        if let Some((target, is_group)) = target {
            start_search(&player, selection, target, kind == "next", is_group);
        }
    }
}

moddedmc_api::export_mod!(Compasses);
