//! Mob catchers: store native entity snapshots in the backpack archive.
use super::*;
use moddedmc_api::{
    Pos,
    interaction::{UseMob, UseOnBlock},
};

const BASIC: &str = "sophisticatedbackpacks:mob_catcher_upgrade";
const ADVANCED: &str = "sophisticatedbackpacks:advanced_mob_catcher_upgrade";
#[cfg(test)]
const VILLAGER: &str = "minecraft:villager";
static STORAGE: OnceLock<mobs::DurableMobStorage> = OnceLock::new();
static CLONE: OnceLock<mobs::MobClone> = OnceLock::new();
static CONFIG: OnceLock<Config> = OnceLock::new();
static CAPTURES: LazyLock<Mutex<HashMap<(usize, i32), CaptureRequest>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct CaptureRequest {
    owner: Owner,
    carrier: (u64, u8),
    hand: u32,
    aimed: bool,
    target: i32,
    uuid: [u8; 16],
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    basic_max_slot_cost: usize,
    advanced_max_slot_cost: usize,
    animal_multiplier: f64,
    hostile_multiplier: f64,
    entity_block_list: Vec<String>,
    hostile_overrides: Vec<String>,
    passive_overrides: Vec<String>,
    // Vanilla 26.3 has no living roots implementing Java Container.
    // Retain the setting for compatibility with configurations from the Java mod.
    #[serde(rename = "disallowInventoryEntities")]
    _disallow_inventory_entities: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            basic_max_slot_cost: 18,
            advanced_max_slot_cost: 72,
            animal_multiplier: 1.0,
            hostile_multiplier: 2.0,
            entity_block_list: Vec::new(),
            hostile_overrides: Vec::new(),
            passive_overrides: Vec::new(),
            _disallow_inventory_entities: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Catcher {
    Basic,
    Advanced,
}

impl Catcher {
    fn accepts(self, hostile: bool) -> bool {
        self == Self::Advanced || !hostile
    }

    fn max_cost(self, config: &Config) -> usize {
        match self {
            Self::Basic => config.basic_max_slot_cost,
            Self::Advanced => config.advanced_max_slot_cost,
        }
        .clamp(1, 120)
    }
}
pub(super) fn configure() -> Result<(), InterfaceUnavailable> {
    let _ = STORAGE.set(mobs::require_durable_storage()?);
    let _ = CLONE.set(mobs::require_clone()?);
    entities::require()?.require_extension(entities::EntitiesExtension::JournaledDiscard)?;
    CONFIG.get_or_init(|| {
        std::fs::read(moddedmc_api::data_dir().join("mob_catcher.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    });
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Captured {
    kind: String,
    uuid: [u8; 16],
    nbt: Vec<u8>,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    cost: usize,
    #[serde(default)]
    hostile: bool,
}

pub(super) fn captured_identities(store: &Store) -> std::collections::BTreeSet<[u8; 16]> {
    store
        .bags
        .values()
        .flat_map(|bag| bag.captured_mobs.iter().map(|mob| mob.uuid))
        .collect()
}

pub(super) fn clone_captured(
    bag: &mut Bag,
    used: &mut std::collections::BTreeSet<[u8; 16]>,
) -> Option<()> {
    clone_captured_with(bag, used, |mob| {
        CLONE.get()?.snapshot(&mob.kind, &mob.nbt, mob.uuid)
    })
}

fn clone_captured_with(
    bag: &mut Bag,
    used: &mut std::collections::BTreeSet<[u8; 16]>,
    mut copy: impl FnMut(&Captured) -> Option<([u8; 16], Vec<u8>)>,
) -> Option<()> {
    for mob in &mut bag.captured_mobs {
        let (uuid, nbt) = copy(mob)?;
        if !used.insert(uuid) {
            return None;
        }
        mob.uuid = uuid;
        mob.nbt = nbt;
    }
    Some(())
}

fn columns(size: usize) -> usize {
    if size <= 81 { 9 } else { 12 }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayoutKind {
    Fixed(usize),
    Stack(usize),
    Mob(usize),
}

#[derive(Clone, Copy)]
struct LayoutPart {
    kind: LayoutKind,
    first: usize,
    width: usize,
    height: usize,
}

fn fit_layout(
    parts: &[LayoutPart],
    slots: usize,
    cols: usize,
    compact: bool,
    fill_stack_gaps: bool,
) -> Option<Vec<(LayoutKind, usize)>> {
    let mut occupied = vec![false; slots];
    let mut result = Vec::with_capacity(parts.len());
    let mut next = 0;
    for part in parts {
        let fits = |slot: usize| {
            slot < slots
                && slot % cols + part.width <= cols
                && (0..part.height).all(|y| {
                    (0..part.width).all(|x| occupied.get(slot + y * cols + x) == Some(&false))
                })
        };
        let fitted = if matches!(part.kind, LayoutKind::Fixed(_)) {
            fits(part.first).then_some(part.first)?
        } else if !compact && fits(part.first) {
            part.first
        } else {
            let start = if fill_stack_gaps && matches!(part.kind, LayoutKind::Stack(_)) {
                0
            } else if compact || part.first >= slots {
                next
            } else {
                next.max(part.first)
            };
            (start..slots).find(|&slot| fits(slot))?
        };
        for y in 0..part.height {
            for x in 0..part.width {
                occupied[fitted + y * cols + x] = true;
            }
        }
        result.push((part.kind, fitted));
        next = if !compact && fitted == part.first {
            next.max(fitted + (part.height - 1) * cols + part.width)
        } else {
            fitted + part.width
        };
    }
    Some(result)
}

/// Release tier upgrades fit mob rectangles and item stacks together when
/// the inventory changes from nine to twelve columns. Apply only a full fit.
pub(super) fn relayout(bag: &mut Bag, target_slots: usize) -> bool {
    let source_cols = columns(bag.items.len());
    let target_cols = columns(target_slots);
    if source_cols == target_cols || bag.captured_mobs.is_empty() {
        return true;
    }
    let rows = bag.items.len().div_ceil(source_cols);
    let mut parts = Vec::new();
    for (slot, item) in bag.items.iter().enumerate() {
        if let Some((index, mob)) = bag
            .captured_mobs
            .iter()
            .enumerate()
            .find(|(_, mob)| mob.y * source_cols + mob.x == slot)
        {
            parts.push(LayoutPart {
                kind: LayoutKind::Mob(index),
                first: mob.y.min(rows.saturating_sub(mob.height)) * target_cols
                    + mob.x.min(target_cols.saturating_sub(mob.width)),
                width: mob.width,
                height: mob.height,
            });
        } else if item.is_some() {
            parts.push(LayoutPart {
                kind: if bag.settings.no_sort.contains(&slot)
                    || bag.settings.memory.contains_key(&slot)
                {
                    LayoutKind::Fixed(slot)
                } else {
                    LayoutKind::Stack(slot)
                },
                first: slot,
                width: 1,
                height: 1,
            });
        }
    }
    let fit = fit_layout(&parts, target_slots, target_cols, false, false)
        .or_else(|| fit_layout(&parts, target_slots, target_cols, true, false))
        .or_else(|| {
            // Last release fallback: fixed parts, largest mobs, then stacks
            // filling remaining gaps.
            parts.sort_by_key(|part| {
                (
                    match part.kind {
                        LayoutKind::Fixed(_) => 0,
                        LayoutKind::Mob(_) => 1,
                        LayoutKind::Stack(_) => 2,
                    },
                    std::cmp::Reverse(part.width * part.height),
                    part.first,
                )
            });
            fit_layout(&parts, target_slots, target_cols, true, true)
        });
    let Some(fit) = fit else { return false };
    let mut items = vec![None; target_slots];
    let mut mobs = bag.captured_mobs.clone();
    let mut pending_void = std::collections::BTreeMap::new();
    let mut pending_compact = std::collections::BTreeMap::new();
    for (kind, target) in fit {
        match kind {
            LayoutKind::Fixed(source) | LayoutKind::Stack(source) => {
                items[target] = bag.items[source].clone();
                if let Some(raw) = bag.pending_void.get(&source) {
                    pending_void.insert(target, raw.clone());
                }
                if let Some(&gui) = bag.pending_compact.get(&source) {
                    pending_compact.insert(target, gui);
                }
            }
            LayoutKind::Mob(index) => {
                mobs[index].x = target % target_cols;
                mobs[index].y = target / target_cols;
            }
        }
    }
    bag.items = items;
    bag.captured_mobs = mobs;
    bag.pending_void = pending_void;
    bag.pending_compact = pending_compact;
    true
}

impl Captured {
    fn occupies(&self, slot: usize, columns: usize) -> bool {
        let (x, y) = (slot % columns, slot / columns);
        x >= self.x && x - self.x < self.width && y >= self.y && y - self.y < self.height
    }
}

pub(super) fn installed(upgrades: &[Stack]) -> bool {
    best_upgrade(upgrades).is_some()
}

fn best_upgrade(upgrades: &[Stack]) -> Option<Catcher> {
    let mut best = None;
    for raw in upgrades.iter().flatten() {
        match single_item_id(raw).as_deref() {
            Some(ADVANCED) => return Some(Catcher::Advanced),
            Some(BASIC) => best = Some(Catcher::Basic),
            _ => {}
        }
    }
    best
}

pub(super) fn can_change_upgrades(bag: &Bag, upgrades: &[Stack]) -> bool {
    if bag.captured_mobs.is_empty() {
        return true;
    }
    match best_upgrade(upgrades) {
        None => false,
        Some(Catcher::Advanced) => true,
        Some(Catcher::Basic) => {
            if best_upgrade(&bag.upgrades) == Some(Catcher::Basic) {
                return true;
            }
            let max = CONFIG
                .get()
                .map_or(18, |config| Catcher::Basic.max_cost(config));
            bag.captured_mobs
                .iter()
                .all(|mob| !mob.hostile && mob.cost <= max)
        }
    }
}
pub(super) fn blocked(bag: &Bag, index: usize) -> bool {
    bag.captured_mobs
        .iter()
        .any(|mob| mob.occupies(index, columns(bag.items.len())))
}
pub(super) fn valid(bag: &Bag) -> bool {
    if bag.captured_mobs.is_empty() {
        return true;
    }
    if !installed(&bag.upgrades) {
        return false;
    }
    let cols = columns(bag.items.len());
    let rows = bag.items.len() / cols;
    let mut seen = std::collections::BTreeSet::new();
    let mut uuids = std::collections::BTreeSet::new();
    for mob in &bag.captured_mobs {
        if mob.width == 0
            || mob.height == 0
            || mob.cost == 0
            || mob.x.checked_add(mob.width).is_none_or(|end| end > cols)
            || mob.y.checked_add(mob.height).is_none_or(|end| end > rows)
            || mob.width * mob.height < mob.cost
            || mob.nbt.is_empty()
            || !uuids.insert(mob.uuid)
        {
            return false;
        }
        for y in mob.y..mob.y + mob.height {
            for x in mob.x..mob.x + mob.width {
                let index = y * cols + x;
                if bag.items[index].is_some() || !seen.insert(index) {
                    return false;
                }
            }
        }
    }
    true
}

fn slot_cost(health: f64, maximum: f64, multiplier: f64) -> Option<usize> {
    if !health.is_finite() || !maximum.is_finite() || !multiplier.is_finite() || health <= 0.0 {
        return None;
    }
    let maximum = maximum.max(health).max(1.0);
    Some(
        ((maximum + health.min(maximum)) * 0.5 * multiplier.clamp(0.1, 10.0))
            .ceil()
            .max(1.0) as usize,
    )
}

fn footprint(width: f64, height: f64, cost: usize) -> (usize, usize) {
    let target = width.max(0.25) / height.max(0.25) * 1.4;
    let mut best = (1, cost);
    let mut score = f64::INFINITY;
    let mut aspect = f64::INFINITY;
    for w in 1..=cost {
        for h in 1..=cost {
            if w * h < cost {
                continue;
            }
            let a = ((w as f64 / h as f64) / target).ln().abs();
            let s = a * 10.0 + (w * h - cost) as f64 * 0.75;
            if s < score - 0.001
                || ((s - score).abs() <= 0.001
                    && (a < aspect - 0.001
                        || ((a - aspect).abs() <= 0.001
                            && (w > best.0 || (w == best.0 && h < best.1)))))
            {
                best = (w, h);
                score = s;
                aspect = a;
            }
        }
    }
    best
}

fn find_space(bag: &Bag, width: usize, height: usize) -> Option<(usize, usize)> {
    let cols = columns(bag.items.len());
    let rows = bag.items.len() / cols;
    for y in 0..=rows.checked_sub(height)? {
        for x in 0..=cols.checked_sub(width)? {
            if (y..y + height).all(|row| {
                (x..x + width).all(|col| {
                    let i = row * cols + col;
                    bag.items[i].is_none() && !blocked(bag, i)
                })
            }) {
                return Some((x, y));
            }
        }
    }
    None
}

fn matches_entity(tags: moddedmc_api::tags::Tags, entries: &[String], kind: &str) -> bool {
    entries.iter().any(|entry| {
        entry
            .strip_prefix('#')
            .map_or(entry == kind, |tag| tags.contains("entity_type", tag, kind))
    })
}

fn hostile(passive_override: bool, hostile_override: bool, native_hostile: bool) -> bool {
    !passive_override && (hostile_override || native_hostile)
}

fn capture_kind(native: &str, registered: Option<&str>) -> String {
    registered.map_or_else(
        || {
            if native.contains(':') {
                native.to_owned()
            } else {
                format!("minecraft:{native}")
            }
        },
        str::to_owned,
    )
}

fn capture_cost(
    catcher: Catcher,
    config: &Config,
    hostile: bool,
    health: f64,
    maximum: f64,
) -> Option<usize> {
    let multiplier = if hostile {
        config.hostile_multiplier
    } else {
        config.animal_multiplier
    };
    let cost = slot_cost(health, maximum, multiplier)?;
    (catcher.accepts(hostile) && cost <= catcher.max_cost(config)).then_some(cost)
}

fn eligible(
    host: &Host,
    storage: mobs::DurableMobStorage,
    config: &Config,
    player: Entity<'_>,
    mob: Entity<'_>,
    catcher: Catcher,
) -> Option<(String, bool)> {
    let native = mob.type_id();
    let native_hostile = storage.storable_hostile(mob)?;
    let kind = capture_kind(native, host.mobs.kind(mob));
    let is_hostile = hostile(
        matches_entity(host.tags, &config.passive_overrides, &kind),
        matches_entity(host.tags, &config.hostile_overrides, &kind),
        native_hostile,
    );
    (catcher.accepts(is_hostile)
        && !matches!(
            native.strip_prefix("minecraft:").unwrap_or(native),
            "player" | "wither" | "ender_dragon"
        )
        && !matches_entity(host.tags, &config.entity_block_list, &kind)
        && !host
            .tags
            .contains("entity_type", "c:capturing_not_supported", &kind)
        && host
            .mobs
            .pet_owner(mob)
            .is_none_or(|owner| host.mobs.uuid(player) == Some(owner)))
    .then_some((kind, is_hostile))
}

fn available(store: &Store, id: u64, tier: u8) -> Option<u64> {
    if store.root_lockout(id, tier).is_some() {
        return None;
    }
    let canonical = store.canonical(id);
    let bag = store.bags.get(&canonical)?;
    (canonical == id && bag.valid() && installed(&bag.upgrades)).then_some(canonical)
}

pub(super) fn capture_key(world: World<'_>, player: Entity<'_>, _: &str, phase: u8) {
    if phase != player_actions::ACTION_PRESSED {
        return;
    }
    let Some(hand) = player.player_selected_slot() else {
        return;
    };
    let (Some(carrier), Some(target)) = (
        player
            .player_inventory_stack(hand)
            .as_deref()
            .and_then(single_bag),
        aimed_target(world, player),
    ) else {
        return;
    };
    let Some(host) = HOST.get() else { return };
    host.entities.with_entity(world, target, |mob| {
        queue_capture(world, player, mob, carrier, hand, true);
    });
}

pub(super) fn capture_click(event: &mut UseMob<'_>) -> UseResult {
    let (Some(player), Some(mob), Some(carrier)) = (
        event.player,
        event.mob,
        event.stack.read().as_deref().and_then(single_bag),
    ) else {
        return UseResult::Pass;
    };
    let Some(hand) = (if event.main_hand {
        player.player_selected_slot()
    } else {
        Some(40)
    }) else {
        return UseResult::Pass;
    };
    if !read(event.world).is_some_and(|store| available(&store, carrier.0, carrier.1).is_some()) {
        return UseResult::Pass;
    }
    if queue_capture(event.world, player, mob, carrier, hand, false) {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

fn queue_capture(
    world: World<'_>,
    player: Entity<'_>,
    mob: Entity<'_>,
    carrier: (u64, u8),
    hand: u32,
    aimed: bool,
) -> bool {
    let (Some(host), Some(owner), Ok(mut pending)) =
        (HOST.get(), Owner::capture(player), CAPTURES.lock())
    else {
        return false;
    };
    let Some(uuid) = host.mobs.uuid(mob) else {
        return false;
    };
    pending.insert(
        (world.id(), owner.entity),
        CaptureRequest {
            owner,
            carrier,
            hand,
            aimed,
            target: mob.id(),
            uuid,
        },
    );
    true
}

fn target_in_reach(player: Entity<'_>, mob: Entity<'_>) -> Option<bool> {
    let eye = player.eye_height()?;
    let mut position = player.view()?.position;
    position[1] += eye;
    let bounds = mob.body()?;
    let distance: f64 = (0..3)
        .map(|axis| {
            let offset = (bounds.min[axis] - position[axis])
                .max(position[axis] - bounds.max[axis])
                .max(0.0);
            offset * offset
        })
        .sum();
    let range = player
        .attribute_value("minecraft:entity_interaction_range")
        .unwrap_or(3.0);
    Some(distance <= range * range)
}

fn aimed_target(world: World<'_>, player: Entity<'_>) -> Option<i32> {
    let view = player.view()?;
    let eye_height = player.eye_height()?;
    let mut from = view.position;
    from[1] += eye_height;
    let (yaw, pitch) = (
        f64::from(view.yaw).to_radians(),
        f64::from(view.pitch).to_radians(),
    );
    let range = player
        .attribute_value("minecraft:entity_interaction_range")
        .unwrap_or(3.0)
        .clamp(0.0, 64.0);
    let to = [
        from[0] - yaw.sin() * pitch.cos() * range,
        from[1] - pitch.sin() * range,
        from[2] + yaw.cos() * pitch.cos() * range,
    ];
    world.raycast(from, to, Some(player.id()))?.1
}

pub(super) fn tick_capture(world: World<'_>) {
    let Some(host) = HOST.get() else { return };
    let requests = {
        let Ok(mut pending) = CAPTURES.lock() else {
            return;
        };
        if pending.is_empty() {
            return;
        }
        let keys: Vec<_> = pending
            .keys()
            .filter(|key| key.0 == world.id())
            .copied()
            .collect();
        keys.into_iter()
            .filter_map(|key| pending.remove(&key))
            .collect::<Vec<_>>()
    };
    for request in requests {
        host.entities
            .with_entity(world, request.owner.entity, |player| {
                let (id, tier) = request.carrier;
                if !request.owner.matches(player)
                    || (request.hand != 40 && player.player_selected_slot() != Some(request.hand))
                    || closed_root(host, player, id) != Some(true)
                    || (request.aimed && aimed_target(world, player) != Some(request.target))
                {
                    return;
                }
                host.entities.with_entity(world, request.target, |mob| {
                    if host.mobs.uuid(mob) == Some(request.uuid)
                        && target_in_reach(player, mob) == Some(true)
                    {
                        capture(world, player, mob, id, tier, request.hand);
                    }
                });
            });
    }
}

fn capture_snapshot(
    mut store: Store,
    bag: u64,
    mut saved: Captured,
    nbt: &[u8],
) -> Option<Vec<u8>> {
    if !snapshot_matches_uuid(nbt, saved.uuid) {
        return None;
    }
    saved.nbt = nbt.to_vec();
    store.bags.get_mut(&bag)?.captured_mobs.push(saved);
    store.encode()
}

fn snapshot_matches_uuid(nbt: &[u8], identity: [u8; 16]) -> bool {
    if nbt.len() > moddedmc_api::abi::MAX_STACK_BYTES {
        return false;
    }
    let Some(fields) = stack_fields(nbt) else {
        return false;
    };
    matches!(fields.get("UUID"), Some(Value::IntArray(uuid))
        if uuid.len() == 4 && uuid.iter().flat_map(|word| word.to_be_bytes()).eq(identity))
        && !fields.contains_key("Passengers")
}

fn capture(
    world: World<'_>,
    player: Entity<'_>,
    mob: Entity<'_>,
    id: u64,
    tier: u8,
    hand: u32,
) -> UseResult {
    let (Some(host), Some(storage), Some(config)) = (HOST.get(), STORAGE.get(), CONFIG.get())
    else {
        return UseResult::Pass;
    };
    let Some(requester) = player.as_player() else {
        return UseResult::Pass;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return UseResult::Fail;
    };
    let Some(&key) = KEY.get() else {
        return UseResult::Fail;
    };
    let Some(Some(before)) = host.transfers.read(world, key) else {
        return UseResult::Fail;
    };
    let Some(store) = Store::decode(&before) else {
        return UseResult::Fail;
    };
    let Some(canonical) = available(&store, id, tier) else {
        return UseResult::Pass;
    };
    let Some(catcher) = best_upgrade(&store.bags[&canonical].upgrades) else {
        return UseResult::Pass;
    };
    let Some((kind, hostile)) = eligible(host, *storage, config, player, mob, catcher) else {
        requester.action_bar("This mob cannot be captured by this mob catcher.");
        return UseResult::Fail;
    };
    if ACTIVE.lock().map_or(true, |views| {
        views
            .keys()
            .any(|other| store.canonical(*other) == canonical)
    }) {
        return UseResult::Fail;
    }
    let Some(snapshot) = host.transfers.snapshot(player) else {
        return UseResult::Fail;
    };
    if snapshot
        .slots
        .get(hand as usize)
        .and_then(|raw| single_bag(raw))
        != Some((id, tier))
        || !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
        || !no_foreign_carrier(world, Some(player.id()), id)
    {
        return UseResult::Fail;
    }
    let (Some((health, max)), Some(body), Some(uuid)) =
        (host.mobs.health(mob), mob.body(), host.mobs.uuid(mob))
    else {
        return UseResult::Fail;
    };
    let maximum = mob
        .attribute_value("minecraft:max_health")
        .unwrap_or(0.0)
        .max(f64::from(max));
    let Some(cost) = capture_cost(catcher, config, hostile, f64::from(health), maximum) else {
        requester.action_bar("This mob exceeds the mob catcher slot cost.");
        return UseResult::Fail;
    };
    if store
        .bags
        .values()
        .any(|bag| bag.captured_mobs.iter().any(|saved| saved.uuid == uuid))
    {
        return UseResult::Fail;
    }
    let (width, height) = footprint(body.max[0] - body.min[0], body.max[1] - body.min[1], cost);
    let Some((x, y)) = find_space(&store.bags[&canonical], width, height) else {
        requester.action_bar("There is no empty rectangle for this mob.");
        return UseResult::Fail;
    };
    let saved = Captured {
        kind,
        uuid,
        nbt: Vec::new(),
        x,
        y,
        width,
        height,
        cost,
        hostile,
    };
    if !mob.discard_journaled(world, key, Some(&before), |nbt| {
        capture_snapshot(store, canonical, saved, nbt)
    }) {
        return UseResult::Fail;
    }
    requester.action_bar("Captured mob.");
    UseResult::Consume
}

fn adjacent(position: Pos, face: u8) -> Option<Pos> {
    let offset = match face {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        5 => [1, 0, 0],
        _ => return None,
    };
    Some(Pos {
        x: position.x.checked_add(offset[0])?,
        y: position.y.checked_add(offset[1])?,
        z: position.z.checked_add(offset[2])?,
    })
}

fn without_ground(nbt: &[u8]) -> bool {
    let Some(fields) = stack_fields(nbt) else {
        return false;
    };
    matches!(fields.get("NoGravity"), Some(Value::Byte(v)) if *v != 0)
        || matches!(
            fields.get("id"),
            Some(Value::String(kind)) if matches!(
                kind.strip_prefix("minecraft:").unwrap_or(kind),
                "dolphin" | "nautilus" | "squid"
            )
        )
}

fn target(world: World<'_>, pos: Pos, groundless: bool) -> Option<[f64; 3]> {
    if groundless {
        return Some([
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ]);
    }
    let below = Pos {
        y: pos.y.checked_sub(1)?,
        ..pos
    };
    let top = world
        .collision_shape(below)?
        .iter()
        .map(|b| b.max[1])
        .reduce(f64::max)?;
    Some([
        f64::from(pos.x) + 0.5,
        f64::from(below.y) + top,
        f64::from(pos.z) + 0.5,
    ])
}

fn ahead(position: [f64; 3], yaw: f32, distance: f64) -> Pos {
    let yaw = f64::from(yaw).to_radians();
    Pos {
        x: (position[0] - yaw.sin() * distance).floor() as i32,
        y: position[1].floor() as i32,
        z: (position[2] + yaw.cos() * distance).floor() as i32,
    }
}

pub(super) fn release(event: &mut UseOnBlock<'_>) -> UseResult {
    if !event.sneaking {
        return UseResult::Pass;
    }
    let Some((id, tier)) = event.stack.read().as_deref().and_then(single_bag) else {
        return UseResult::Pass;
    };
    let (Some(host), Some(player)) = (HOST.get(), event.player) else {
        return UseResult::Pass;
    };
    let closed = closed_root(host, player, id) == Some(true);
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return UseResult::Fail;
    };
    let Some(&key) = KEY.get() else {
        return UseResult::Fail;
    };
    let Some(Some(before)) = host.transfers.read(event.world, key) else {
        return UseResult::Pass;
    };
    let Some(store) = Store::decode(&before) else {
        return UseResult::Fail;
    };
    let Some(canonical) = available(&store, id, tier) else {
        return UseResult::Pass;
    };
    if store.bags[&canonical].captured_mobs.is_empty() {
        return UseResult::Pass;
    }
    if !closed || !has_unique_loaded_carrier(event.world, player, id, tier) {
        return UseResult::Fail;
    }
    let positions = [event.face, 1]
        .into_iter()
        .filter_map(|face| adjacent(event.position, face));
    release_stored(
        event.world,
        player,
        store,
        canonical,
        None,
        (key, &before),
        positions,
    )
}

pub(super) const MENU: u8 = 157;
pub(super) const RELEASE: u64 = 7300;

pub(super) fn menu_page(page: u8) -> Option<usize> {
    (MENU..MENU + UPGRADES)
        .contains(&page)
        .then(|| usize::from(page - MENU))
}

pub(super) fn menu_mobs(bag: &Bag, page: usize) -> &[Captured] {
    let start = (page * PAGE_SIZE).min(bag.captured_mobs.len());
    let stop = (start + PAGE_SIZE).min(bag.captured_mobs.len());
    &bag.captured_mobs[start..stop]
}

impl Captured {
    pub(super) fn identity(&self) -> [u8; 16] {
        self.uuid
    }

    pub(super) fn menu_icon(&self) -> Stack {
        let kind = self
            .kind
            .split_once(':')
            .map_or(self.kind.as_str(), |(_, path)| path);
        linked::control_icon(
            "minecraft:name_tag",
            &format!("Release {}", kind.replace('_', " ")),
        )
    }
}

pub(super) fn release_from_menu(
    world: World<'_>,
    player: Entity<'_>,
    context: Context,
    uuid: [u8; 16],
) -> bool {
    let (Some(host), Some(requester), Some(&kind), Some(&key)) =
        (HOST.get(), player.as_player(), KIND.get(), KEY.get())
    else {
        return false;
    };
    let Some(cursor) = host.cursor.get(&requester, kind, context.menu) else {
        return false;
    };
    if menu_page(context.page).is_none()
        || !context.owner.matches(player)
        || !active(context)
        || !authorized_context(world, player, context)
        || (context.parent.is_some()
            && (carries_id(player, context.bag)
                || !no_foreign_carrier(world, Some(player.id()), context.bag)
                || stack_bag(&cursor).is_some_and(|(bag, _)| bag == context.bag)))
    {
        return false;
    }
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return false;
    };
    let Some(Some(before)) = host.transfers.read(world, key) else {
        return false;
    };
    let Some(store) = Store::decode(&before) else {
        return false;
    };
    if !store.live_context(world, context) || store.canonical(context.bag) != context.bag {
        return false;
    }
    let Some(view) = player.view() else {
        return false;
    };
    let Some(eye) = player.eye_height() else {
        return false;
    };
    let mut from = view.position;
    from[1] += eye;
    let (yaw, pitch) = (
        f64::from(view.yaw).to_radians(),
        f64::from(view.pitch).to_radians(),
    );
    let range = player
        .attribute_value("minecraft:block_interaction_range")
        .unwrap_or(4.5)
        .clamp(0.0, 64.0);
    let to = [
        from[0] - yaw.sin() * pitch.cos() * range,
        from[1] - pitch.sin() * range,
        from[2] + yaw.cos() * pitch.cos() * range,
    ];
    let positions = world
        .outline(from, to)
        .filter(|hit| hit.hit)
        .into_iter()
        .flat_map(|hit| {
            [hit.face, 1]
                .into_iter()
                .filter_map(move |face| adjacent(hit.block, face))
        });
    matches!(
        release_stored(
            world,
            player,
            store,
            context.bag,
            Some(uuid),
            (key, &before),
            positions
        ),
        UseResult::Consume
    )
}

fn release_stored(
    world: World<'_>,
    player: Entity<'_>,
    mut store: Store,
    canonical: u64,
    uuid: Option<[u8; 16]>,
    (key, before): (Key, &[u8]),
    positions: impl IntoIterator<Item = Pos>,
) -> UseResult {
    let (Some(host), Some(storage), Some(view), Some(bag)) = (
        HOST.get(),
        STORAGE.get(),
        player.view(),
        store.bags.get_mut(&canonical),
    ) else {
        return UseResult::Fail;
    };
    let Some(index) = bag
        .captured_mobs
        .iter()
        .position(|mob| uuid.is_none_or(|id| mob.uuid == id))
    else {
        return UseResult::Fail;
    };
    let saved = bag.captured_mobs.remove(index);
    if !snapshot_matches_uuid(&saved.nbt, saved.uuid) {
        return UseResult::Fail;
    }
    let Some(after) = store.encode() else {
        return UseResult::Fail;
    };
    let fallback = [1.0, 2.0].map(|distance| ahead(view.position, view.yaw, distance));
    let groundless = without_ground(&saved.nbt);
    if !positions
        .into_iter()
        .chain(fallback)
        .filter_map(|pos| target(world, pos, groundless))
        .any(|at| {
            storage.restore_archive(
                world,
                &saved.kind,
                &saved.nbt,
                at,
                view.yaw,
                moddedmc_api::block_output::ArchiveEdit {
                    key,
                    expected: Some(before),
                    replacement: &after,
                },
            )
        })
    {
        host.effects.play_sound(
            world,
            view.position,
            "minecraft:block.note_block.bass",
            moddedmc_api::effects::SOUND_PLAYERS,
            0.7,
            0.8,
        );
        return UseResult::Fail;
    }
    host.effects.play_sound(
        world,
        view.position,
        "minecraft:entity.item.pickup",
        moddedmc_api::effects::SOUND_PLAYERS,
        0.7,
        1.2,
    );
    if let Some(requester) = player.as_player() {
        requester.action_bar("Released mob.");
    }
    UseResult::Consume
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_plan_preserves_the_checkpointed_villager_and_checks_its_uuid() {
        let uuid = [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4];
        let saved = Captured {
            kind: VILLAGER.into(),
            uuid,
            nbt: Vec::new(),
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            cost: 1,
            hostile: false,
        };
        let mut store = Store::default();
        let id = store.reserve(0).unwrap();
        store.bags.get_mut(&id).unwrap().upgrades[0] = marker(ADVANCED);
        let mut record: HashMap<String, Value> = HashMap::from([
            ("id".into(), Value::String(VILLAGER.into())),
            (
                "UUID".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![1, 2, 3, 4])),
            ),
            ("Xp".into(), Value::Int(93)),
        ]);
        let nbt = fastnbt::to_bytes(&record).unwrap();
        let updated = capture_snapshot(store.clone(), id, saved.clone(), &nbt).unwrap();
        let loaded = Store::decode(&updated).unwrap();
        assert_eq!(loaded.bags[&id].captured_mobs[0].nbt, nbt);
        assert!(store.bags[&id].captured_mobs.is_empty());

        record.insert(
            "UUID".into(),
            Value::IntArray(fastnbt::IntArray::new(vec![1, 2, 3, 5])),
        );
        assert!(capture_snapshot(store, id, saved, &fastnbt::to_bytes(&record).unwrap()).is_none());
    }

    #[test]
    fn catcher_pages_keep_the_uuid_bound_to_each_displayed_entry() {
        let mut bag = Bag::new(3);
        for id in 0..=PAGE_SIZE {
            bag.captured_mobs.push(Captured {
                kind: VILLAGER.into(),
                uuid: [id as u8; 16],
                nbt: Vec::new(),
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                cost: 1,
                hostile: false,
            });
        }
        assert_eq!(menu_mobs(&bag, menu_page(MENU).unwrap()).len(), PAGE_SIZE);
        assert_eq!(menu_mobs(&bag, 1)[0].identity(), [PAGE_SIZE as u8; 16]);
        assert!(menu_mobs(&bag, 2).is_empty());
    }

    #[test]
    fn cost_uses_both_health_values_and_the_hard_limit() {
        assert_eq!(slot_cost(20.0, 20.0, 1.0), Some(20));
        assert_eq!(slot_cost(16.0, 20.0, 1.0), Some(18));
        assert_eq!(slot_cost(15.1, 20.0, 1.0), Some(18));
        assert_eq!(slot_cost(0.0, 20.0, 1.0), None);
        assert_eq!(slot_cost(3.0, 4.0, 2.0), Some(7));
    }

    #[test]
    fn advanced_prefers_its_own_limit_and_hostile_multiplier() {
        let config = Config::default();
        assert_eq!(
            best_upgrade(&[marker(BASIC), marker(ADVANCED)]),
            Some(Catcher::Advanced)
        );
        assert_eq!(
            best_upgrade(&[marker(ADVANCED), marker(BASIC)]),
            Some(Catcher::Advanced)
        );
        assert_eq!(best_upgrade(&[marker(BASIC)]), Some(Catcher::Basic));
        assert_eq!(best_upgrade(&[None]), None);
        assert_eq!(capture_cost(Catcher::Basic, &config, true, 5.0, 5.0), None);
        assert_eq!(
            capture_cost(Catcher::Advanced, &config, true, 20.0, 20.0),
            Some(40)
        );
        assert_eq!(
            capture_cost(Catcher::Advanced, &config, true, 36.0, 36.0),
            Some(72)
        );
        assert_eq!(
            capture_cost(Catcher::Advanced, &config, true, 36.1, 36.1),
            None
        );
        assert_eq!(
            capture_cost(Catcher::Advanced, &config, false, 20.0, 20.0),
            Some(20)
        );
        let custom: Config =
            serde_json::from_str(r#"{"advancedMaxSlotCost":30,"hostileMultiplier":1.5}"#).unwrap();
        assert_eq!(
            capture_cost(Catcher::Advanced, &custom, true, 20.0, 20.0),
            Some(30)
        );
    }

    #[test]
    fn passive_override_takes_precedence_over_hostility() {
        assert!(hostile(false, false, true));
        assert!(!hostile(false, false, false));
        assert!(hostile(false, true, false));
        assert!(!hostile(true, true, true));
    }

    #[test]
    fn capture_uses_the_logical_kind_or_namespaces_the_native_type() {
        assert_eq!(capture_kind("cow", None), "minecraft:cow");
        assert_eq!(capture_kind("minecraft:villager", None), VILLAGER);
        assert_eq!(capture_kind("zombie", Some("example:mob")), "example:mob");
    }

    #[test]
    fn release_ground_rule_uses_saved_state_and_water_category() {
        let snapshot = |id: &str, gravity: i8| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(id.into())),
                ("NoGravity", Value::Byte(gravity)),
            ]))
            .unwrap()
        };
        assert!(without_ground(&snapshot("minecraft:squid", 0)));
        assert!(without_ground(&snapshot("minecraft:ghast", 1)));
        assert!(!without_ground(&snapshot("minecraft:cod", 0)));
        assert!(!without_ground(&snapshot(VILLAGER, 0)));
        assert!(!without_ground(&[]));
        let pos = ahead([10.5, 64.0, -3.5], 90.0, 2.0);
        assert_eq!((pos.x, pos.y, pos.z), (8, 64, -4));
    }

    #[test]
    fn creative_copy_reidentifies_snapshots_and_rejects_duplicate_uuid() {
        let mut bag = Bag::new(2);
        bag.upgrades[0] = marker(BASIC);
        bag.captured_mobs.push(Captured {
            kind: VILLAGER.into(),
            uuid: [1; 16],
            nbt: vec![10, 0, 0, 0],
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            cost: 1,
            hostile: false,
        });
        let original = bag.captured_mobs.clone();
        let mut copy = bag.clone();
        let mut used = std::collections::BTreeSet::from([[1; 16]]);
        assert!(clone_captured_with(&mut copy, &mut used, |_| Some(([1; 16], vec![1]))).is_none());
        assert_eq!(copy.captured_mobs, original);
        clone_captured_with(&mut copy, &mut used, |_| Some(([2; 16], vec![2]))).unwrap();
        assert_eq!(bag.captured_mobs, original);
        assert_eq!(copy.captured_mobs[0].uuid, [2; 16]);
        assert_eq!(copy.captured_mobs[0].nbt, vec![2]);
        assert_eq!(copy.captured_mobs[0].cost, original[0].cost);
        assert!(valid(&copy));
    }

    #[test]
    fn tier_layout_fits_mobs_and_keeps_fixed_items_without_loss() {
        let mut bag = Bag::new(3);
        bag.upgrades[0] = marker(BASIC);
        bag.captured_mobs.push(Captured {
            kind: VILLAGER.into(),
            uuid: [1; 16],
            nbt: vec![10, 0, 0, 0],
            x: 1,
            y: 1,
            width: 2,
            height: 2,
            cost: 4,
            hostile: false,
        });
        bag.items[13] = marker("minecraft:stone");
        bag.settings.no_sort.insert(13);
        bag.items[21] = marker("minecraft:diamond");
        assert!(valid(&bag));
        assert!(bag.grow(4));
        assert!(valid(&bag));
        assert_eq!(
            bag.items[13]
                .as_deref()
                .and_then(super::super::item_id)
                .as_deref(),
            Some("minecraft:stone")
        );
        assert_eq!(
            bag.items
                .iter()
                .flatten()
                .filter(|raw| super::super::item_id(raw).as_deref() == Some("minecraft:diamond"))
                .count(),
            1
        );
        assert_eq!(bag.captured_mobs[0].uuid, [1; 16]);
        assert_eq!(bag.captured_mobs[0].nbt, vec![10, 0, 0, 0]);
    }

    #[test]
    fn footprint_and_reservation_survive_archive_reload() {
        let mut bag = Bag::new(2);
        bag.upgrades[0] = marker(BASIC);
        let (width, height) = footprint(0.6, 1.95, 10);
        assert!(width * height >= 10);
        assert_eq!(find_space(&bag, width, height), Some((0, 0)));
        bag.captured_mobs.push(Captured {
            kind: VILLAGER.into(),
            uuid: [1; 16],
            nbt: vec![10, 0, 0, 0],
            x: 0,
            y: 0,
            width,
            height,
            cost: 10,
            hostile: false,
        });
        assert!(valid(&bag));
        assert!(blocked(&bag, 0));
        assert_ne!(find_space(&bag, width, height), Some((0, 0)));
        let bytes = serde_json::to_vec(&bag).unwrap();
        let mut bag: Bag = serde_json::from_slice(&bytes).unwrap();
        assert!(valid(&bag));
        bag.upgrades[0] = marker(ADVANCED);
        assert!(valid(&bag));
        assert!(blocked(&bag, 0));
        let bytes = serde_json::to_vec(&bag).unwrap();
        bag = serde_json::from_slice(&bytes).unwrap();
        assert!(valid(&bag));
        let mut basic = bag.upgrades.clone();
        basic[0] = marker(BASIC);
        assert!(can_change_upgrades(&bag, &basic));
        bag.captured_mobs[0].hostile = true;
        let bytes = serde_json::to_vec(&bag).unwrap();
        bag = serde_json::from_slice(&bytes).unwrap();
        assert!(!can_change_upgrades(&bag, &basic));
        bag.captured_mobs[0].hostile = false;
        bag.captured_mobs[0].cost = 19;
        assert!(!can_change_upgrades(&bag, &basic));
        assert!(can_change_upgrades(&bag, &bag.upgrades));
        bag.captured_mobs[0].cost = 10;
        bag.items[0] = marker("minecraft:stone");
        assert!(!valid(&bag));
        bag.items[0] = None;
        bag.upgrades[0] = None;
        assert!(!valid(&bag));
    }
}
