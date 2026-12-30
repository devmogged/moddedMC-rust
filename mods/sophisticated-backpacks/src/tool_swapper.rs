//! Basic and advanced tool swapper automatic click/attack selection.
use super::*;
use crate::player_upgrades::{ToolCandidate, best_tool};
use moddedmc_api::Pos;
use serde::{Deserialize, Serialize};

const ID: &str = "sophisticatedbackpacks:tool_swapper_upgrade";
const ADVANCED: &str = "sophisticatedbackpacks:advanced_tool_swapper_upgrade";
const ENABLED: &str = "sophisticatedcore:enabled";
pub(super) const TOGGLE: u64 = 7840;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Mode {
    #[default]
    Any,
    OnlyTools,
    NoSwap,
}

impl Mode {
    pub fn next(self) -> Self {
        match self {
            Self::Any => Self::OnlyTools,
            Self::OnlyTools => Self::NoSwap,
            Self::NoSwap => Self::Any,
        }
    }

    // The pinned Java release checks the swords tag in ONLY_TOOLS.
    fn permits_block_click(self, held_is_sword: bool) -> bool {
        match self {
            Self::Any => true,
            Self::OnlyTools => held_is_sword,
            Self::NoSwap => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Settings {
    pub swap_weapon: bool,
    pub mode: Mode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            swap_weapon: true,
            mode: Mode::Any,
        }
    }
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Pass,
    Keep,
    Swap(usize),
}

pub(super) fn component_enabled(raw: &[u8]) -> Option<bool> {
    match tank::field(raw, ENABLED)? {
        None | Some(Value::Byte(1)) => Some(true),
        Some(Value::Byte(0)) => Some(false),
        _ => None,
    }
}

pub(super) fn upgrade_enabled(raw: &[u8]) -> Option<bool> {
    match single_item_id(raw).as_deref() {
        Some(ID) => component_enabled(raw),
        Some(ADVANCED) => Some(filters::Filter::read(raw)?.enabled),
        _ => None,
    }
}

pub(super) fn toggle_key(raw: &mut Vec<u8>) -> Option<bool> {
    let enabled = !upgrade_enabled(raw)?;
    if single_item_id(raw).as_deref() == Some(ID) {
        *raw = tank::set_field(raw, ENABLED, Value::Byte(i8::from(enabled)))?;
    } else {
        let mut filter = filters::Filter::read(raw)?;
        filter.enabled = enabled;
        *raw = filter.write(raw)?;
    }
    Some(enabled)
}

pub(super) fn toggle_from_menu(event: &Action<'_>, ctx: Context, index: usize) {
    let Ok(_lock) = STORE_LOCK.lock() else { return };
    let Some(expected) = ACTIVE.lock().ok().and_then(|views| {
        let view = views.get(&ctx.root().0)?;
        if view.context != ctx || view.pending_upgrade_redraw {
            return None;
        }
        Some(view.bag.as_ref()?.upgrades.get(index)?.clone())
    }) else {
        return;
    };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !store.live_context(event.world, ctx) {
        return;
    }
    let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
        return;
    };
    if !same_stack(&Some(raw.clone()), &expected) {
        return;
    }
    let Some(enabled) = toggle_key(raw) else {
        return;
    };
    if write(event.world, &store) {
        event.player.action_bar(if enabled {
            "Tool Swapper enabled"
        } else {
            "Tool Swapper paused"
        });
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(UPGRADES),
            },
        );
    }
}

fn installed(bag: &Bag) -> Option<filters::Filter> {
    if bag.infinity() != 0 {
        return None;
    }
    for raw in bag.upgrades.iter().flatten() {
        match single_item_id(raw).as_deref() {
            Some(ID) if component_enabled(raw) == Some(true) => {
                let mut filter = filters::Filter::cooking(0);
                filter.allow = false;
                return Some(filter);
            }
            Some(ADVANCED) => return filters::Filter::read(raw).filter(|filter| filter.enabled),
            _ => {}
        }
    }
    None
}

fn installed_swappers(
    store: &Store,
    members: &[u64],
    nested_inventory: bool,
) -> Vec<(u64, filters::Filter, Vec<u64>)> {
    inception::upgrade_bags(members)
        .filter_map(|id| {
            let filter = installed(store.bags.get(&id)?)?;
            let sources = if nested_inventory && inception::inventories_enabled() {
                inception::ordered(store, id, members, true)
            } else {
                vec![id]
            };
            Some((id, filter, sources))
        })
        .collect()
}

fn matches_filter(
    filter: &filters::Filter,
    bag: &Bag,
    raw: &[u8],
    native: &impl filters::Native,
) -> bool {
    filter.matches(raw, &bag.items, &bag.settings, native) == Some(true)
}

fn sword(host: &Host, raw: &[u8]) -> bool {
    item_id(raw).is_some_and(|id| host.tags.contains("item", "minecraft:swords", &id))
}

fn tool(host: &Host, raw: &[u8]) -> bool {
    host.stacks.component(raw, "minecraft:tool").is_some()
}

fn damage(modifiers: Value) -> f64 {
    let Value::List(modifiers) = modifiers else {
        return 0.0;
    };
    let mut add = 0.0;
    let mut base = 0.0;
    let mut total = 1.0;
    // Java removes an existing modifier with the same ID before adding
    // the next one. Walk backwards so only the final main-hand entry wins.
    let mut seen = std::collections::HashSet::new();
    for modifier in modifiers.into_iter().rev() {
        let Value::Compound(m) = modifier else {
            continue;
        };
        if !matches!(m.get("type"), Some(Value::String(s)) if s.trim_start_matches("minecraft:") == "attack_damage")
            || matches!(m.get("slot"), Some(Value::String(s)) if !matches!(s.as_str(), "mainhand" | "hand" | "any"))
        {
            continue;
        }
        let amount = match m.get("amount") {
            Some(Value::Double(n)) => *n,
            Some(Value::Float(n)) => f64::from(*n),
            _ => continue,
        };
        if let Some(Value::String(id)) = m.get("id")
            && !seen.insert(id.clone())
        {
            continue;
        }
        match m.get("operation") {
            Some(Value::String(s)) if s == "add_value" => add += amount,
            Some(Value::String(s)) if s == "add_multiplied_base" => base += amount,
            Some(Value::String(s)) if s == "add_multiplied_total" => total *= 1.0 + amount,
            _ => {}
        }
    }
    // The fresh vanilla ATTACK_DAMAGE attribute has a base of 2, rather
    // than the player's overridden base of 1.
    let subtotal = 2.0 + add;
    ((subtotal + subtotal * base) * total).clamp(0.0, 2048.0)
}

fn weapon_damage(host: &Host, raw: &[u8]) -> f64 {
    host.stacks
        .component(raw, "minecraft:attribute_modifiers")
        .and_then(|raw| stack_fields(&raw))
        .and_then(|mut fields| fields.remove("value"))
        .map_or(2.0, damage)
}

fn best_weapon(main: f64, candidates: impl IntoIterator<Item = (usize, bool, f64)>) -> Decision {
    let mut best_tool = (None, main);
    let mut best_sword = (None, 0.0);
    for (slot, sword, damage) in candidates {
        let best = if sword {
            &mut best_sword
        } else {
            &mut best_tool
        };
        if damage > best.1 {
            *best = (Some(slot), damage);
        }
    }
    best_sword.0.or(best_tool.0).map_or_else(
        || {
            if main > 0.0 {
                Decision::Keep
            } else {
                Decision::Pass
            }
        },
        Decision::Swap,
    )
}

fn ordinary_native_custody(slots: &[Vec<u8>], cursor: &[u8]) -> bool {
    cursor.is_empty()
        && slots
            .iter()
            .filter(|stack| item_id(stack).is_some_and(|id| tier(&id).is_some()))
            .count()
            == 1
}

#[derive(Clone, Copy)]
struct KeyPhysical<'a> {
    ordinary: bool,
    selected: usize,
    slots: &'a [Vec<u8>],
}

fn run(
    world: World<'_>,
    entity: Entity<'_>,
    nested_inventory: bool,
    key_scope: bool,
    choose: impl Fn(&Host, u64, &Bag, &filters::Filter, &[u8], &[Stack], KeyPhysical<'_>) -> Decision,
) -> Option<bool> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let _lock = STORE_LOCK.try_lock().ok()?;
    let snapshot = host.transfers.snapshot(entity)?;
    let held = snapshot.slots.get(usize::from(snapshot.selected))?;
    if item_id(held).is_none_or(|id| tier(&id).is_some()) {
        return Some(false);
    }
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let worn = worn::carried(world, entity);
    // Duplicate detection still covers every actual physical slot, including
    // slots that are not eligible Backpack handlers. Only selection is ordered.
    let carriers = || worn.iter().map(|bag| &bag.raw).chain(&snapshot.slots);
    let roots = worn
        .iter()
        .map(|bag| &bag.raw)
        .chain(worn::inventory_order().filter_map(|slot| snapshot.slots.get(slot as usize)));
    for raw in roots {
        let Some((id, tier)) = single_bag(raw) else {
            continue;
        };
        let canonical = store.canonical(id);
        if !unique_carrier(carriers(), id, tier)
            || !no_foreign_carrier(world, Some(entity), id)
            || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
            || store.root_lockout(id, tier).is_some()
            || ACTIVE
                .lock()
                .ok()?
                .keys()
                .any(|root| store.canonical(*root) == canonical)
        {
            continue;
        }
        let members = inception::held_members(&store, canonical, &snapshot);
        for (upgrade_id, filter, sources) in installed_swappers(&store, &members, nested_inventory)
        {
            let bag = &store.bags[&upgrade_id];
            let mut inventory = Vec::new();
            let candidates = if sources.len() > 1 {
                for source in &sources {
                    let source_bag = &store.bags[source];
                    inventory.extend(source_bag.items.iter().map(|slot| {
                        slot.as_ref()
                            .filter(|raw| {
                                filters::processing_allowed(
                                    source_bag,
                                    *source != upgrade_id,
                                    raw,
                                    false,
                                    &host.stacks,
                                )
                            })
                            .cloned()
                    }));
                }
                inventory.as_slice()
            } else {
                bag.items.as_slice()
            };
            // Only the ordinary finite native carrier participates in the
            // exact stale-key refusal. No linked, nested or accessory expansion.
            let physical = KeyPhysical {
                ordinary: key_scope
                    && id == canonical
                    && upgrade_id == id
                    && sources.len() == 1
                    && !store.groups.contains_key(&canonical)
                    && !bag.has_inception()
                    && !bag.has_children()
                    && bag.infinity() == 0
                    && worn.is_empty()
                    && ordinary_native_custody(&snapshot.slots, &snapshot.cursor)
                    && snapshot.slots.iter().any(|stack| stack == raw),
                selected: usize::from(snapshot.selected),
                slots: &snapshot.slots,
            };
            let slot = match choose(host, upgrade_id, bag, &filter, held, candidates, physical) {
                Decision::Pass => continue,
                Decision::Keep => return Some(true),
                Decision::Swap(slot) => slot,
            };
            let limit = host.stacks.info(held)?.max_count;
            let (trials, selected) = if sources.len() == 1 {
                let Some((trial, selected)) =
                    transfers::tool_swap_plan(bag, slot, held, limit, &host.stacks)
                else {
                    continue;
                };
                (vec![(upgrade_id, trial)], selected)
            } else {
                let Some(raw) = inventory.get(slot).and_then(Option::as_deref) else {
                    continue;
                };
                let trials = sources
                    .iter()
                    .map(|source| (*source, store.bags[source].clone()))
                    .collect();
                let Some(result) = transfers::nested_tool_swap_plan(
                    trials,
                    upgrade_id,
                    raw,
                    held,
                    limit,
                    &host.stacks,
                ) else {
                    continue;
                };
                result
            };
            let mut replacement = snapshot.slots.clone();
            replacement[usize::from(snapshot.selected)] = selected;
            for (source, trial) in trials {
                store.bags.insert(source, trial);
            }
            return transfers::commit(
                world,
                entity,
                host,
                key,
                Some(&before),
                &store,
                &snapshot,
                &replacement,
                None,
                None,
            );
        }
    }
    Some(false)
}

type MiningTargetKey = (usize, u64);
// Keep existing item-type cycling for all other routes. The narrowly retained
// paid resource is only used when its exact original still exists in a
// separate physical player slot, not for guessing mutable Java stack identity.
const MAX_KEY_RESOURCE_BYTES: usize = 1024;
const MAX_KEY_PAID_RESOURCES: usize = 8;

#[derive(Clone, PartialEq, Eq)]
struct PaidKeyResource {
    raw: Vec<u8>,
    hand_slot: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct CachedTool {
    id: String,
    paid: Option<PaidKeyResource>,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct KeyCycle {
    target: String,
    given: std::collections::VecDeque<CachedTool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyChoice {
    Swap(usize),
    StalePaid,
    Pass,
}

impl KeyCycle {
    fn has_id(&self, id: &str) -> bool {
        self.given.iter().any(|tool| tool.id == id)
    }

    fn select(
        &mut self,
        target: &str,
        held: &[u8],
        inventory: &[Stack],
        valid: impl Fn(&[u8]) -> bool,
        cache_paid: impl Fn(&[u8]) -> Option<PaidKeyResource>,
        known_stale: impl Fn(&PaidKeyResource) -> bool,
    ) -> KeyChoice {
        if self.target != target {
            self.target = target.to_owned();
            self.given.clear();
        }
        if let Some(id) = item_id(held)
            && valid(held)
            && !self.has_id(&id)
        {
            self.given.push_back(CachedTool { id, paid: None });
        }
        let candidates: Vec<_> = inventory
            .iter()
            .enumerate()
            .filter_map(|(slot, raw)| {
                let raw = raw.as_deref()?;
                valid(raw)
                    .then(|| item_id(raw).map(|id| (slot, id)))
                    .flatten()
            })
            .collect();
        let next = if let Some(candidate) = candidates.iter().find(|(_, id)| !self.has_id(id)) {
            candidate.clone()
        } else {
            let mut found = None;
            while let Some(old) = self.given.pop_front() {
                if let Some(candidate) = candidates.iter().find(|(_, id)| *id == old.id) {
                    // The released wrapper removes this cached entry before
                    // extracting its exact ItemResource. If the known paid
                    // original is still outside the bag, a different marked
                    // same-item resource is not an acceptable substitution.
                    if old.paid.as_ref().is_some_and(&known_stale) {
                        return KeyChoice::StalePaid;
                    }
                    found = Some(candidate.clone());
                    break;
                }
            }
            let Some(candidate) = found else {
                return KeyChoice::Pass;
            };
            candidate
        };
        let paid = if self.given.iter().filter(|tool| tool.paid.is_some()).count()
            < MAX_KEY_PAID_RESOURCES
        {
            inventory[next.0].as_deref().and_then(cache_paid)
        } else {
            None
        };
        self.given.push_back(CachedTool { id: next.1, paid });
        KeyChoice::Swap(next.0)
    }
}

fn paid_cache_snapshot(
    raw: &[u8],
    inventory: &[Stack],
    physical: KeyPhysical<'_>,
    native: &impl filters::Native,
) -> Option<PaidKeyResource> {
    if !physical.ordinary
        || raw.len() > MAX_KEY_RESOURCE_BYTES
        || transfers::amount(raw) != Some(1)
        || inventory
            .iter()
            .flatten()
            .filter(|other| transfers::equal_resource(raw, other, native))
            .count()
            != 1
        || physical
            .slots
            .iter()
            .any(|other| transfers::equal_resource(raw, other, native))
    {
        return None;
    }
    let raw = transfers::counted(raw, 1)?;
    (raw.len() <= MAX_KEY_RESOURCE_BYTES).then_some(PaidKeyResource {
        raw,
        hand_slot: physical.selected,
    })
}

fn known_stale_paid(
    paid: &PaidKeyResource,
    inventory: &[Stack],
    physical: KeyPhysical<'_>,
    native: &impl filters::Native,
) -> bool {
    if !physical.ordinary || paid.hand_slot == physical.selected {
        return false;
    }
    let cached = &paid.raw;
    let Some(original) = physical.slots.get(paid.hand_slot) else {
        return false;
    };
    // The uniquely paid original remains exactly in the hand slot which
    // received it. Moving it or changing its actual components leaves the
    // old item-type behavior unchanged; native raw does not establish UID.
    if transfers::amount(original) != Some(1)
        || !transfers::equal_resource(cached, original, native)
        || physical
            .slots
            .iter()
            .filter(|raw| transfers::equal_resource(cached, raw, native))
            .count()
            != 1
    {
        return false;
    }
    let Some(id) = item_id(cached) else {
        return false;
    };
    // A merely worn tool may be the same mutable Java ItemStack. Only a
    // different non-damage resource, with the exact old paid resource still
    // separately present, justifies refusing this narrow wrapped selection.
    let mut found = false;
    for raw in inventory
        .iter()
        .flatten()
        .filter(|raw| item_id(raw).as_deref() == Some(id.as_str()))
    {
        found = true;
        if transfers::equal_resource(raw, cached, native)
            || native.components(raw, cached, true, false) != Some(false)
        {
            return false;
        }
    }
    found
}

static KEY_CYCLES: LazyLock<Mutex<HashMap<MiningTargetKey, KeyCycle>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct CycleUpdate {
    key: MiningTargetKey,
    before: Option<KeyCycle>,
    next: KeyCycle,
    requires_commit: bool,
}

fn swap_for_target(
    world: World<'_>,
    player: Entity<'_>,
    target: &str,
    valid: impl Fn(&Host, &[u8]) -> bool,
) -> bool {
    let pending = std::cell::RefCell::new(Vec::<CycleUpdate>::new());
    let swapped = run(
        world,
        player,
        true,
        true,
        |host, id, bag, _, held, inventory, physical| {
            if !bag.upgrades.iter().flatten().any(|raw| {
                single_item_id(raw).as_deref() == Some(ADVANCED)
                    && filters::Filter::read(raw).is_some_and(|f| f.enabled)
            }) {
                return Decision::Pass;
            }
            let key = (world.id(), id);
            let Some(before) = KEY_CYCLES
                .lock()
                .ok()
                .map(|cycles| cycles.get(&key).cloned())
            else {
                return Decision::Pass;
            };
            let mut cycle = before.clone().unwrap_or_default();
            let choice = cycle.select(
                target,
                held,
                inventory,
                |raw| valid(host, raw),
                |raw| paid_cache_snapshot(raw, inventory, physical, &host.stacks),
                |raw| known_stale_paid(raw, inventory, physical, &host.stacks),
            );
            let decision = match choice {
                KeyChoice::Swap(slot) => Decision::Swap(slot),
                KeyChoice::StalePaid => Decision::Pass,
                KeyChoice::Pass => return Decision::Pass,
            };
            pending.borrow_mut().push(CycleUpdate {
                key,
                before,
                next: cycle,
                requires_commit: matches!(choice, KeyChoice::Swap(_)),
            });
            decision
        },
    )
    .unwrap_or(false);
    let pending = pending.into_inner();
    if !pending.is_empty()
        && let Ok(mut cycles) = KEY_CYCLES.lock()
    {
        let committed = if swapped {
            pending.iter().rposition(|update| update.requires_commit)
        } else {
            None
        };
        for (index, update) in pending.into_iter().enumerate() {
            if (update.requires_commit && committed != Some(index))
                || cycles.get(&update.key) != update.before.as_ref()
            {
                continue;
            }
            if cycles.len() >= 4096 && !cycles.contains_key(&update.key) {
                cycles.clear();
            }
            cycles.insert(update.key, update.next);
        }
    }
    swapped
}

pub(super) fn key_swap(world: World<'_>, player: Entity<'_>) {
    let Some(host) = HOST.get() else { return };
    let (Some(view), Some(eye_height)) = (player.view(), player.eye_height()) else {
        return;
    };
    let mut from = view.position;
    from[1] += eye_height;
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let end = |range: f64| {
        let range = range.clamp(0.0, 64.0);
        [
            from[0] - yaw.sin() * pitch.cos() * range,
            from[1] - pitch.sin() * range,
            from[2] + yaw.cos() * pitch.cos() * range,
        ]
    };
    let entity_end = end(player
        .attribute_value("minecraft:entity_interaction_range")
        .unwrap_or(3.0));
    if let Some((_, Some(id))) = world.raycast(from, entity_end, Some(player.id())) {
        host.entities.with_entity(world, id, |mob| {
            let kind = mob.type_id();
            let animal = host.mobs.love_ticks(mob).is_some();
            let shearable = host.mobs.ready_for_shearing(mob);
            let living = host.mobs.health(mob).is_some();
            let tameable = host
                .mobs
                .tame_status(mob, moddedmc_api::mobs::TameFamily::TamableAnimal)
                .is_some();
            swap_for_target(world, player, kind, |_, raw| {
                (shearable && is_shears(host, raw))
                    || crate::tool_mappings::matches(
                        host,
                        crate::tool_mappings::Kind::Entity,
                        kind,
                        raw,
                        |predicate| match predicate {
                            "animal" => animal,
                            "living" => living,
                            "bee" => kind == "minecraft:bee",
                            "tameable" => tameable,
                            _ => false,
                        },
                    )
            });
        });
        return;
    }
    let block_end = end(player
        .attribute_value("minecraft:block_interaction_range")
        .unwrap_or(4.5));
    let Some(hit) = world.outline(from, block_end).filter(|hit| hit.hit) else {
        return;
    };
    let mut state = [0];
    if !world.read(&[hit.block], &mut state) {
        return;
    }
    let Some(description) = content::require()
        .ok()
        .and_then(|api| api.describe_state(state[0]))
    else {
        return;
    };
    let block = description.split('[').next().unwrap_or(&description);
    let rail = host.tags.contains("block", "minecraft:rails", block);
    let item_handler = moddedmc_api::containers::require()
        .ok()
        .is_some_and(|containers| {
            containers
                .at(world, hit.block, moddedmc_api::abi::NO_FACE)
                .is_some()
        });
    swap_for_target(world, player, block, |_, raw| {
        world.can_transform_block(hit.block, 1, raw) == Some(true)
            || (is_shears(host, raw)
                && matches!(
                    block,
                    "minecraft:beehive" | "minecraft:bee_nest" | "minecraft:pumpkin"
                ))
            || crate::tool_mappings::matches(
                host,
                crate::tool_mappings::Kind::Block,
                block,
                raw,
                |predicate| match predicate {
                    "all" => true,
                    "rail" => rail,
                    "item_handler" => item_handler,
                    _ => false,
                },
            )
    });
}

fn is_shears(host: &Host, raw: &[u8]) -> bool {
    item_id(raw).is_some_and(|id| {
        id == "minecraft:shears" || host.tags.contains("item", "c:tools/shear", &id)
    })
}

static LAST_BLOCK: LazyLock<Mutex<HashMap<MiningTargetKey, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn keep_mining_tool(key: MiningTargetKey, block: &str, good: bool, hardness: f32) -> bool {
    // Java returns before updating lastMinedBlock for a suitable tool on
    // zero-hardness blocks. Preserve the previous non-instant target.
    if good && hardness == 0.0 {
        return true;
    }
    let Ok(mut last) = LAST_BLOCK.lock() else {
        return false;
    };
    if last.len() >= 4096 && !last.contains_key(&key) {
        last.clear();
    }
    let same_block = last.insert(key, block.to_owned()).as_deref() == Some(block);
    good && same_block
}

fn base_progress(tool: moddedmc_api::abi::ToolInfo, hardness: f32) -> f32 {
    if hardness < 0.0 {
        return 0.0;
    }
    if hardness == 0.0 {
        return 1.0;
    }
    tool.speed
        / hardness
        / if tool.correct_for_drops || !tool.requires_correct_tool {
            30.0
        } else {
            100.0
        }
}

pub(super) fn pre_mine(world: World<'_>, entity: Entity<'_>, pos: Pos, state: u32) {
    let Some(hardness) = world.destroy_speed(pos) else {
        return;
    };
    let Some(description) = content::require()
        .ok()
        .and_then(|api| api.describe_state(state))
    else {
        return;
    };
    let block = description.split('[').next().unwrap_or(&description);
    let Ok(inspection) = moddedmc_api::stacks::require_inspection() else {
        return;
    };
    let mining = moddedmc_api::stacks::require_mining_inspection().ok();
    on_block_click(world, entity, state, block, hardness, |raw, neutral| {
        if let Some(mining) = mining {
            mining
                .progress(world, entity, pos, state, raw, neutral)
                .unwrap_or(0.0)
        } else {
            inspection
                .tool(raw, state)
                .map_or(0.0, |tool| base_progress(tool, hardness))
        }
    });
}

pub(super) fn pre_attack(world: World<'_>, entity: Entity<'_>, _: Entity<'_>) {
    on_attack(world, entity);
}
/// Before a normal block click, with the native target state and break context.
/// The progress callback receives the stack and whether to use the fake player.
pub fn on_block_click(
    world: World<'_>,
    entity: Entity<'_>,
    state: u32,
    block: &str,
    hardness: f32,
    progress: impl Fn(&[u8], bool) -> f32,
) -> bool {
    let Some(host) = HOST.get() else { return false };
    if !matches!(host.mobs.game_mode(entity), Some(0 | 2)) {
        return false;
    }
    let Ok(inspection) = moddedmc_api::stacks::require_inspection() else {
        return false;
    };
    if content::require()
        .ok()
        .and_then(|api| api.describe_state(state))
        .is_none_or(|s| {
            matches!(
                s.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        })
    {
        return false;
    }
    run(
        world,
        entity,
        false,
        false,
        |host, id, bag, filter, held, _, _| {
            if !filter
                .tool_swapper
                .mode
                .permits_block_click(sword(host, held))
                || (!tool(host, held) && host.stacks.component(held, "minecraft:weapon").is_none())
                || !matches_filter(filter, bag, held, &host.stacks)
            {
                return Decision::Pass;
            }
            let Some(main) = inspection.tool(held, state) else {
                return Decision::Pass;
            };
            let good = (!main.requires_correct_tool || main.correct_for_drops)
                && (main.speed > 1.5 || progress(held, false) >= 1.0);
            if keep_mining_tool((world.id(), id), block, good, hardness) {
                return Decision::Keep;
            }
            let candidates = bag.items.iter().enumerate().filter_map(|(slot, raw)| {
                let raw = raw.as_deref()?;
                Some(ToolCandidate {
                    slot,
                    tool: inspection.tool(raw, state)?,
                    progress: progress(raw, true),
                    filter_matches: matches_filter(filter, bag, raw, &host.stacks),
                })
            });
            best_tool(if good { main.speed } else { 0.0 }, candidates)
                .map_or(Decision::Pass, Decision::Swap)
        },
    )
    .unwrap_or(false)
}

/// Before the native attack reads the held stack and damage modifiers.
pub fn on_attack(world: World<'_>, entity: Entity<'_>) -> bool {
    run(
        world,
        entity,
        true,
        false,
        |host, _, bag, filter, held, inventory, _| {
            if !filter.tool_swapper.swap_weapon {
                return Decision::Pass;
            }
            if sword(host, held) {
                return Decision::Keep;
            }
            if !tool(host, held) || !matches_filter(filter, bag, held, &host.stacks) {
                return Decision::Pass;
            }
            let candidates = inventory.iter().enumerate().filter_map(|(slot, raw)| {
                let raw = raw.as_deref()?;
                let is_sword = sword(host, raw);
                ((is_sword || tool(host, raw)) && matches_filter(filter, bag, raw, &host.stacks))
                    .then(|| (slot, is_sword, weapon_damage(host, raw)))
            });
            best_weapon(weapon_damage(host, held), candidates)
        },
    )
    .unwrap_or(false)
}

#[cfg(test)]
mod toggle_tests {
    use super::*;

    struct ResourceComponents;

    impl filters::Native for ResourceComponents {
        fn components(&self, a: &[u8], b: &[u8], components: bool, damage: bool) -> Option<bool> {
            let mark = |raw: &[u8]| tank::field(raw, "ToolMark");
            let wear = |raw: &[u8]| {
                let fields = stack_fields(raw)?;
                let Value::Compound(parts) = fields.get("components")? else {
                    return None;
                };
                Some(parts.get("minecraft:damage").cloned())
            };
            Some((!components || mark(a)? == mark(b)?) && (!damage || wear(a)? == wear(b)?))
        }

        fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
            None
        }
    }

    fn marked_tool(id: &str, mark: i32, damage: i32) -> Vec<u8> {
        let raw = tank::set_field(&marker(id).unwrap(), "ToolMark", Value::Int(mark)).unwrap();
        let mut fields = stack_fields(&raw).unwrap();
        let Value::Compound(components) = fields.get_mut("components").unwrap() else {
            panic!("test tool components");
        };
        components.insert("minecraft:damage".into(), Value::Int(damage));
        fastnbt::to_bytes(&fields).unwrap()
    }

    #[test]
    fn ordinary_key_custody_counts_uninitialized_backpack_types_and_cursor() {
        let bag = marker("sophisticatedbackpacks:netherite_backpack").unwrap();
        let other = marker("sophisticatedbackpacks:iron_backpack").unwrap();
        let tool = marked_tool("minecraft:iron_hoe", 61, 7);
        assert!(ordinary_native_custody(&[bag.clone(), tool.clone()], &[]));
        assert!(!ordinary_native_custody(&[bag.clone(), other], &[]));
        assert!(!ordinary_native_custody(&[bag], &tool));
        assert!(!ordinary_native_custody(&[tool], &[]));
    }

    #[test]
    fn cache_snapshots_only_unique_ordinary_paid_resources() {
        let tool = marked_tool("minecraft:iron_hoe", 61, 7);
        let different = marked_tool("minecraft:iron_hoe", 62, 7);
        let slots = [different.clone()];
        let physical = KeyPhysical {
            ordinary: true,
            selected: 0,
            slots: &slots,
        };
        let one = [Some(tool.clone())];
        let cache = paid_cache_snapshot(&tool, &one, physical, &ResourceComponents).unwrap();
        assert_eq!(cache.hand_slot, 0);
        assert!(transfers::equal_resource(
            &tool,
            &cache.raw,
            &ResourceComponents
        ));
        assert!(
            paid_cache_snapshot(
                &tool,
                &[Some(tool.clone()), Some(tool.clone())],
                physical,
                &ResourceComponents
            )
            .is_none()
        );
        let duplicate = [tool.clone()];
        assert!(
            paid_cache_snapshot(
                &tool,
                &one,
                KeyPhysical {
                    slots: &duplicate,
                    ..physical
                },
                &ResourceComponents
            )
            .is_none()
        );
        assert!(
            paid_cache_snapshot(
                &tool,
                &one,
                KeyPhysical {
                    ordinary: false,
                    ..physical
                },
                &ResourceComponents
            )
            .is_none()
        );
    }

    #[test]
    fn stale_paid_different_iron_hoe_refuses_once_then_allows_current_resource() {
        let first = marked_tool("minecraft:iron_hoe", 61, 7);
        let different = marked_tool("minecraft:iron_hoe", 62, 7);
        let diamond = marked_tool("minecraft:diamond_hoe", 63, 11);
        let stick = marker("minecraft:stick").unwrap();
        let initial = vec![Some(first.clone()), Some(diamond.clone())];
        let mut cycle = KeyCycle::default();
        let valid = |raw: &[u8]| item_id(raw).is_some_and(|id| id.ends_with("_hoe"));
        let paid = |raw: &[u8]| {
            Some(PaidKeyResource {
                raw: raw.to_vec(),
                hand_slot: 1,
            })
        };
        assert_eq!(
            cycle.select("grass", &stick, &initial, valid, paid, |_| false),
            KeyChoice::Swap(0)
        );
        let second = vec![Some(stick.clone()), Some(diamond.clone())];
        assert_eq!(
            cycle.select("grass", &different, &second, valid, paid, |_| false),
            KeyChoice::Swap(1)
        );
        let current = vec![Some(stick), Some(different)];
        let slots = vec![diamond.clone(), first.clone()];
        let physical = KeyPhysical {
            ordinary: true,
            selected: 0,
            slots: &slots,
        };
        let stale =
            |raw: &PaidKeyResource| known_stale_paid(raw, &current, physical, &ResourceComponents);
        assert!(stale(&PaidKeyResource {
            raw: first,
            hand_slot: 1
        }));
        assert_eq!(
            cycle.select("grass", &diamond, &current, valid, paid, stale),
            KeyChoice::StalePaid
        );
        assert_eq!(
            cycle.select("grass", &diamond, &current, valid, paid, stale),
            KeyChoice::Swap(1)
        );
    }

    #[test]
    fn stale_guard_preserves_same_mark_wear_and_unproved_physical_origin() {
        let first = marked_tool("minecraft:iron_hoe", 61, 7);
        let worn = marked_tool("minecraft:iron_hoe", 61, 8);
        let different = marked_tool("minecraft:iron_hoe", 62, 7);
        let diamond = marked_tool("minecraft:diamond_hoe", 63, 11);
        let paid = PaidKeyResource {
            raw: first.clone(),
            hand_slot: 1,
        };
        let slots = vec![diamond.clone(), first.clone()];
        let physical = KeyPhysical {
            ordinary: true,
            selected: 0,
            slots: &slots,
        };
        assert!(!known_stale_paid(
            &paid,
            &[Some(worn)],
            physical,
            &ResourceComponents
        ));
        assert!(!known_stale_paid(
            &paid,
            &[Some(different.clone()), Some(first.clone())],
            physical,
            &ResourceComponents
        ));
        let no_original = [diamond];
        assert!(!known_stale_paid(
            &paid,
            &[Some(different.clone())],
            KeyPhysical {
                slots: &no_original,
                ..physical
            },
            &ResourceComponents
        ));
        assert!(!known_stale_paid(
            &paid,
            &[Some(different)],
            KeyPhysical {
                ordinary: false,
                ..physical
            },
            &ResourceComponents
        ));
    }

    #[test]
    fn a_paused_basic_upgrade_stays_paused_when_promoted_and_can_resume() {
        let mut basic = marker(ID).unwrap();
        assert_eq!(upgrade_enabled(&basic), Some(true));
        assert_eq!(toggle_key(&mut basic), Some(false));
        let marked = tank::set_field(&basic, "Marker", Value::Int(45)).unwrap();
        let plain_advanced = marker(ADVANCED).unwrap();
        let mut promoted = finish_recipe(&Finish {
            recipe: "sophisticated-backpacks:advanced_tool_swapper_upgrade",
            grid: vec![marked.as_slice()],
            result: plain_advanced.as_slice(),
        })
        .unwrap()
        .result;
        assert_eq!(upgrade_enabled(&promoted), Some(false));
        assert_eq!(tank::field(&promoted, "Marker"), Some(Some(Value::Int(45))));
        assert_eq!(toggle_key(&mut promoted), Some(true));
        assert_eq!(upgrade_enabled(&promoted), Some(true));
        assert_eq!(tank::field(&promoted, "Marker"), Some(Some(Value::Int(45))));
    }
}
