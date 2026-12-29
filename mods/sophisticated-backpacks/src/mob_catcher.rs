//! Mob catchers: store native entity snapshots in the backpack archive.
use super::*;
use moddedmc_api::{
    Pos,
    interaction::{UseMob, UseOnBlock},
};

const BASIC: &str = "sophisticatedbackpacks:mob_catcher_upgrade";
const ADVANCED: &str = "sophisticatedbackpacks:advanced_mob_catcher_upgrade";
static STORAGE: OnceLock<mobs::DurableMobStorage> = OnceLock::new();
static CLONE: OnceLock<mobs::MobClone> = OnceLock::new();
static CONFIG: OnceLock<Config> = OnceLock::new();
static CAPTURES: TrackedMap<(usize, i32), CaptureRequest> = TrackedMap::new();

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
            basic_max_slot_cost: crate::release_settings::BASIC_MAX_SLOT_COST,
            advanced_max_slot_cost: crate::release_settings::ADVANCED_MAX_SLOT_COST,
            animal_multiplier: 1.0,
            hostile_multiplier: 2.0,
            entity_block_list: Vec::new(),
            hostile_overrides: Vec::new(),
            passive_overrides: Vec::new(),
            _disallow_inventory_entities: crate::release_settings::DISALLOW_INVENTORY_ENTITIES,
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
    // The release includes a partially occupied final row; each physical
    // index still has to exist in the saved profile.
    let rows = bag.items.len().div_ceil(cols);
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
                if bag.items.get(index).is_none_or(Option::is_some) || !seen.insert(index) {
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
    let rows = bag.items.len().div_ceil(cols);
    for y in 0..=rows.checked_sub(height)? {
        for x in 0..=cols.checked_sub(width)? {
            if (y..y + height).all(|row| {
                (x..x + width).all(|col| {
                    let i = row * cols + col;
                    bag.items.get(i).is_some_and(Option::is_none) && !blocked(bag, i)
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
    if !CAPTURES.has_entries() {
        return;
    }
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
                    || closed_root(host, world, player, id) != Some(true)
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
        || !worn::unique(world, player, &snapshot.slots, id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
        || !no_foreign_carrier(world, Some(player), id)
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
    let closed = closed_root(host, event.world, player, id) == Some(true);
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
        .filter_map(|face| placed_transfer::adjacent(event.position, face));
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
            && (carries_id(world, player, context.bag)
                || !no_foreign_carrier(world, Some(player), context.bag)
                || stack_bag(&cursor).is_some_and(|(bag, _)| bag == context.bag)))
    {
        return false;
    }
    if let Some(holder) = context.guest_holder
        && (!guest_mob_page(context, context.page)
            || !cursor.is_empty()
            || !player.may_build()
            || mobs::require().ok().and_then(|api| api.game_mode(player)) != Some(0)
            || !guest_write_allowed(world, player, context, holder))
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
    if context.guest_holder.is_some() && !guest_release_current(&store, context, uuid) {
        return false;
    }
    let range = player
        .attribute_value("minecraft:block_interaction_range")
        .unwrap_or(4.5);
    let positions = placed_transfer::aimed_block(world, player, range)
        .map(|(_, hit)| hit)
        .into_iter()
        .flat_map(|hit| {
            [hit.face, 1]
                .into_iter()
                .filter_map(move |face| placed_transfer::adjacent(hit.block, face))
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

fn guest_release_current(store: &Store, context: Context, uuid: [u8; 16]) -> bool {
    let Some(page) = menu_page(context.page) else {
        return false;
    };
    let Some(bag) = store.bags.get(&context.bag) else {
        return false;
    };
    if !guest_mob_page(context, context.page)
        || !bag.settings.another_player_can_open
        || bag.has_inception()
        || bag.has_children()
        || bag.infinity() != 0
        || !installed(&bag.upgrades)
    {
        return false;
    }
    // The live physical wearer was validated before STORE_LOCK. The native
    // restore transaction compares the exact canonical archive and saved
    // entity. Do not acquire the native menu/cursor lock under STORE_LOCK.
    ACTIVE.lock().ok().is_some_and(|views| {
        views
            .get(&context.root().0)
            .filter(|view| view.context == context && !view.pending_upgrade_redraw)
            .and_then(|view| {
                menu_mobs(view.bag.as_ref()?, page)
                    .iter()
                    .find(|mob| mob.uuid == uuid)
            })
            .is_some_and(|displayed| menu_mobs(bag, page).contains(displayed))
    })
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
mod partial_row_tests {
    use super::*;

    fn holder(slots: usize) -> Bag {
        let mut bag = Bag::with_profile(
            0,
            tier_config::Profile {
                inventory_slot_count: slots,
                upgrade_slot_count: 1,
            },
        );
        bag.upgrades[0] = marker(BASIC);
        bag
    }

    fn captured_rabbit(x: usize, y: usize) -> Result<Captured, &'static str> {
        let nbt = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:rabbit".into())),
            (
                "UUID",
                Value::IntArray(fastnbt::IntArray::new(vec![0, 0, 0, 1])),
            ),
        ]))
        .map_err(|_| "rabbit snapshot")?;
        Ok(Captured {
            kind: "minecraft:rabbit".into(),
            uuid: 1u128.to_be_bytes(),
            nbt,
            x,
            y,
            width: 2,
            height: 2,
            cost: 3,
            hostile: false,
        })
    }

    #[test]
    fn a_partial_row_can_hold_only_a_complete_physical_rectangle() -> Result<(), &'static str> {
        assert_eq!(footprint(0.49, 0.6, 3), (2, 2));
        let mut eleven = holder(11);
        let mut ten = holder(10);
        assert_eq!(find_space(&eleven, 2, 2), Some((0, 0)));
        assert_eq!(find_space(&ten, 2, 2), None);
        assert_eq!(find_space(&holder(18), 2, 2), Some((0, 0)));

        eleven.items[10] = marker("minecraft:diamond");
        assert!(eleven.items[10].is_some());
        assert_eq!(find_space(&eleven, 2, 2), None);
        eleven.items[10] = None;
        eleven.captured_mobs.push(captured_rabbit(0, 0)?);
        assert!(eleven.valid());
        for index in [0, 1, 9, 10] {
            assert!(blocked(&eleven, index));
        }
        assert!(!blocked(&eleven, 2));
        assert_eq!(find_space(&eleven, 2, 2), None);
        eleven.items[10] = marker("minecraft:diamond");
        assert!(!eleven.valid());
        eleven.items[10] = None;

        ten.captured_mobs.push(captured_rabbit(0, 0)?);
        assert!(!ten.valid());
        let mut crossing = holder(11);
        crossing.captured_mobs.push(captured_rabbit(1, 0)?);
        assert!(!crossing.valid());
        Ok(())
    }
}
