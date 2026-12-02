//! Basic mob catcher: store native entity snapshots in the backpack archive.
use super::*;
use moddedmc_api::{Pos, interaction::UseOnBlock};

const BASIC: &str = "sophisticatedbackpacks:mob_catcher_upgrade";
const VILLAGER: &str = "minecraft:villager";
static STORAGE: OnceLock<mobs::MobStorage> = OnceLock::new();
static CONFIG: OnceLock<Config> = OnceLock::new();

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    basic_max_slot_cost: usize,
    animal_multiplier: f64,
    entity_block_list: Vec<String>,
    hostile_overrides: Vec<String>,
    passive_overrides: Vec<String>,
    disallow_inventory_entities: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            basic_max_slot_cost: 18,
            animal_multiplier: 1.0,
            entity_block_list: Vec::new(),
            hostile_overrides: Vec::new(),
            passive_overrides: Vec::new(),
            disallow_inventory_entities: false,
        }
    }
}
pub(super) fn configure() -> Result<(), InterfaceUnavailable> {
    let _ = STORAGE.set(mobs::require_storage()?);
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
}

fn columns(size: usize) -> usize {
    if size <= 81 { 9 } else { 12 }
}
impl Captured {
    fn occupies(&self, slot: usize, columns: usize) -> bool {
        let (x, y) = (slot % columns, slot / columns);
        x >= self.x && x - self.x < self.width && y >= self.y && y - self.y < self.height
    }
}

pub(super) fn installed(upgrades: &[Stack]) -> bool {
    upgrades
        .iter()
        .flatten()
        .any(|raw| single_item_id(raw).as_deref() == Some(BASIC))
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

fn eligible(
    host: &Host,
    config: &Config,
    player: Entity<'_>,
    mob: Entity<'_>,
) -> Option<&'static str> {
    let kind = host.mobs.kind(mob).unwrap_or_else(|| mob.type_id());
    let kind = if kind == "villager" { VILLAGER } else { kind };
    // shortcut: needs host mob category and general inventory/ownership capability.
    // The host can save vanilla villagers and registered mobs; unknown
    // categories must be explicitly designated passive by the operator.
    ((kind == VILLAGER || matches_entity(host.tags, &config.passive_overrides, kind))
        && !matches!(
            kind,
            "minecraft:player"
                | "minecraft:wither"
                | "minecraft:ender_dragon"
                | "player"
                | "wither"
                | "ender_dragon"
        )
        && mob.flags() & entities::ENTITY_ALIVE != 0
        && mob.vehicle().is_none()
        && host.mobs.passengers(mob).is_empty()
        && !config.disallow_inventory_entities
        && !matches_entity(host.tags, &config.entity_block_list, kind)
        && !host
            .tags
            .contains("entity_type", "c:capturing_not_supported", kind)
        && (!matches_entity(host.tags, &config.hostile_overrides, kind)
            || matches_entity(host.tags, &config.passive_overrides, kind))
        && host
            .mobs
            .pet_owner(mob)
            .is_none_or(|owner| host.mobs.uuid(player) == Some(owner)))
    .then_some(kind)
}

fn available(store: &Store, id: u64, tier: u8) -> Option<u64> {
    if store.root_lockout(id, tier).is_some() {
        return None;
    }
    let canonical = store.canonical(id);
    let bag = store.bags.get(&canonical)?;
    (bag.valid() && installed(&bag.upgrades)).then_some(canonical)
}

// shortcut: needs host composable held-item entity interaction. A targeted
// capture key avoids replacing another mod's exclusive per-kind hook.
pub(super) fn capture_key(world: World<'_>, player: Entity<'_>, _: &str, phase: u8) {
    if phase != player_actions::ACTION_PRESSED {
        return;
    }
    let Some(host) = HOST.get() else {
        return;
    };
    let Some((id, tier)) = player
        .player_selected_slot()
        .and_then(|slot| player.player_inventory_stack(slot))
        .as_deref()
        .and_then(single_bag)
    else {
        return;
    };
    if !has_bag(player, id, tier) || closed_root(host, player, id) != Some(true) {
        return;
    }
    let (Some(view), Some(eye_height)) = (player.view(), player.eye_height()) else {
        return;
    };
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
    if let Some((_, Some(target))) = world.raycast(from, to, Some(player.id())) {
        host.entities
            .with_entity(world, target, |mob| capture(world, player, mob, id, tier));
    }
}

fn capture(world: World<'_>, player: Entity<'_>, mob: Entity<'_>, id: u64, tier: u8) -> UseResult {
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
    let Some(mut store) = read(world) else {
        return UseResult::Fail;
    };
    let Some(canonical) = available(&store, id, tier) else {
        return UseResult::Pass;
    };
    let Some(kind) = eligible(host, config, player, mob) else {
        requester.action_bar("This mob cannot be captured by the basic mob catcher.");
        return UseResult::Fail;
    };
    if ACTIVE.lock().map_or(true, |views| views.contains_key(&id)) {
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
    let Some(cost) = slot_cost(f64::from(health), maximum, config.animal_multiplier) else {
        return UseResult::Fail;
    };
    if cost > config.basic_max_slot_cost.clamp(1, 120) {
        requester.action_bar("This mob exceeds the basic mob catcher slot cost.");
        return UseResult::Fail;
    }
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
    let Some(nbt) = storage.save(mob) else {
        return UseResult::Fail;
    };
    let saved = Captured {
        kind: kind.into(),
        uuid,
        nbt,
        x,
        y,
        width,
        height,
        cost,
    };
    let before = store.clone();
    store
        .bags
        .get_mut(&canonical)
        .unwrap()
        .captured_mobs
        .push(saved);
    // shortcut: needs host durable entity/archive transaction. Keep the full
    // snapshot before discard, roll back on refusal; restore checks UUIDs.
    if !write(world, &store) {
        return UseResult::Fail;
    }
    if !mob.discard() {
        if !write(world, &before) {
            moddedmc_api::error("mob catcher capture rollback failed");
        }
        return UseResult::Fail;
    }
    requester.action_bar("Captured mob.");
    UseResult::Consume
}

fn target(world: World<'_>, position: Pos, face: u8) -> Option<[f64; 3]> {
    let offset = match face {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        5 => [1, 0, 0],
        _ => return None,
    };
    let pos = Pos {
        x: position.x.checked_add(offset[0])?,
        y: position.y.checked_add(offset[1])?,
        z: position.z.checked_add(offset[2])?,
    };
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

// shortcut: needs host captured-mob menu control and targeted release; sneak-use
// the held backpack against a block to release the first stored mob for now.
pub(super) fn release(event: &mut UseOnBlock<'_>) -> UseResult {
    if !event.sneaking {
        return UseResult::Pass;
    }
    let Some((id, tier)) = event.stack.read().as_deref().and_then(single_bag) else {
        return UseResult::Pass;
    };
    let (Some(host), Some(storage), Some(player)) = (HOST.get(), STORAGE.get(), event.player)
    else {
        return UseResult::Pass;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return UseResult::Fail;
    };
    let Some(mut store) = read(event.world) else {
        return UseResult::Fail;
    };
    let Some(canonical) = available(&store, id, tier) else {
        return UseResult::Pass;
    };
    let Some(saved) = store.bags[&canonical].captured_mobs.first().cloned() else {
        return UseResult::Pass;
    };
    if closed_root(host, player, id) != Some(true) {
        return UseResult::Fail;
    }
    let Some(spawned) = [event.face, 1].into_iter().find_map(|face| {
        let at = target(event.world, event.position, face)?;
        storage.restore(event.world, &saved.kind, &saved.nbt, at)
    }) else {
        return UseResult::Fail;
    };
    store
        .bags
        .get_mut(&canonical)
        .unwrap()
        .captured_mobs
        .remove(0);
    if !write(event.world, &store) {
        if host
            .entities
            .with_entity(event.world, spawned, |mob| mob.discard())
            != Some(true)
        {
            moddedmc_api::error("mob catcher release rollback failed");
        }
        return UseResult::Fail;
    }
    if let Some(requester) = player.as_player() {
        requester.action_bar("Released mob.");
    }
    UseResult::Consume
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_uses_both_health_values_and_the_hard_limit() {
        assert_eq!(slot_cost(20.0, 20.0, 1.0), Some(20));
        assert_eq!(slot_cost(16.0, 20.0, 1.0), Some(18));
        assert_eq!(slot_cost(15.1, 20.0, 1.0), Some(18));
        assert_eq!(slot_cost(0.0, 20.0, 1.0), None);
        assert_eq!(slot_cost(3.0, 4.0, 2.0), Some(7));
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
        });
        assert!(valid(&bag));
        assert!(blocked(&bag, 0));
        assert_ne!(find_space(&bag, width, height), Some((0, 0)));
        let bytes = serde_json::to_vec(&bag).unwrap();
        let mut bag: Bag = serde_json::from_slice(&bytes).unwrap();
        assert!(valid(&bag));
        bag.items[0] = marker("minecraft:stone");
        assert!(!valid(&bag));
        bag.items[0] = None;
        bag.upgrades[0] = None;
        assert!(!valid(&bag));
    }
}
