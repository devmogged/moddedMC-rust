//! Basic and advanced tool swapper automatic click/attack selection.
use super::*;
use crate::player_upgrades::{ToolCandidate, best_tool};
use moddedmc_api::Pos;
use serde::{Deserialize, Serialize};

const ID: &str = "sophisticatedbackpacks:tool_swapper_upgrade";
const ADVANCED: &str = "sophisticatedbackpacks:advanced_tool_swapper_upgrade";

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

fn installed(bag: &Bag) -> Option<filters::Filter> {
    if bag.infinity() != 0 {
        return None;
    }
    for raw in bag.upgrades.iter().flatten() {
        match single_item_id(raw).as_deref() {
            Some(ID) => {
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

fn run(
    world: World<'_>,
    entity: Entity<'_>,
    nested_inventory: bool,
    choose: impl Fn(&Host, u64, &Bag, &filters::Filter, &[u8], &[Stack]) -> Decision,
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
    for raw in &snapshot.slots {
        let Some((id, tier)) = single_bag(raw) else {
            continue;
        };
        let canonical = store.canonical(id);
        if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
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
            let slot = match choose(host, upgrade_id, bag, &filter, held, candidates) {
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
    // shortcut: native real/fake-player destroy progress (effects, environment,
    // enchantments) is unavailable; use the base vanilla formula.
    on_block_click(world, entity, state, block, hardness, |raw, _| {
        inspection
            .tool(raw, state)
            .map_or(0.0, |tool| base_progress(tool, hardness))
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
    run(world, entity, false, |host, id, bag, filter, held, _| {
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
    })
    .unwrap_or(false)
}

/// Before the native attack reads the held stack and damage modifiers.
pub fn on_attack(world: World<'_>, entity: Entity<'_>) -> bool {
    run(
        world,
        entity,
        true,
        |host, _, bag, filter, held, inventory| {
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
mod tests {
    use super::*;

    #[test]
    fn child_installed_swappers_follow_eligible_upgrade_members() {
        let mut store = Store::default();
        let mut root = Bag::new(2);
        root.upgrades[0] = marker(INCEPTION);
        root.items[2] = with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 2);
        store.bags.insert(1, root);
        let mut child = Bag::new(0);
        child.upgrades[0] = marker(ID);
        store.bags.insert(2, child);
        let members = inception::members(&store, 1);
        let selected = installed_swappers(&store, &members, true);
        assert_eq!(
            selected.iter().map(|(id, _, _)| *id).collect::<Vec<_>>(),
            vec![2]
        );
        assert!(installed_swappers(&store, &members[..1], true).is_empty());
        assert_eq!(inception::ordered(&store, 2, &members, true), vec![2]);
        store.bags.get_mut(&1).unwrap().upgrades[1] = marker(ID);
        let selected = installed_swappers(&store, &members, true);
        assert_eq!(
            selected.iter().map(|(id, _, _)| *id).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn mining_swappers_include_children_but_use_only_their_own_storage() {
        let mut store = Store::default();
        let mut root = Bag::new(2);
        root.upgrades[0] = marker(INCEPTION);
        root.upgrades[1] = marker(ID);
        root.items[2] = with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 2);
        store.bags.insert(1, root);
        let mut child = Bag::new(0);
        child.upgrades[0] = marker(ID);
        store.bags.insert(2, child);
        let members = inception::members(&store, 1);
        let routes = installed_swappers(&store, &members, false);
        assert_eq!(
            routes
                .into_iter()
                .map(|(id, _, sources)| (id, sources))
                .collect::<Vec<_>>(),
            vec![(1, vec![1]), (2, vec![2])]
        );
        assert_eq!(installed_swappers(&store, &members[..1], false).len(), 1);
    }

    #[test]
    fn mining_progress_and_previous_block_are_carrier_scoped() {
        let tool = moddedmc_api::abi::ToolInfo {
            speed: 6.0,
            correct_for_drops: true,
            requires_correct_tool: true,
        };
        assert!((base_progress(tool, 0.2) - 1.0).abs() < 0.0001);
        assert_eq!(base_progress(tool, -1.0), 0.0);
        assert_eq!(base_progress(tool, 0.0), 1.0);
        assert!(!keep_mining_tool(
            (0, u64::MAX),
            "minecraft:stone",
            true,
            1.5
        ));
        assert!(keep_mining_tool(
            (0, u64::MAX),
            "minecraft:stone",
            true,
            1.5
        ));
        assert!(!keep_mining_tool(
            (0, u64::MAX - 1),
            "minecraft:stone",
            true,
            1.5
        ));
        assert!(!keep_mining_tool(
            (0, u64::MAX),
            "minecraft:dirt",
            true,
            0.5
        ));
    }

    #[test]
    fn instant_blocks_do_not_replace_the_last_mined_target() {
        let id = (0, u64::MAX - 2);
        assert!(!keep_mining_tool(id, "minecraft:stone", true, 1.5));
        assert!(keep_mining_tool(id, "minecraft:torch", true, 0.0));
        assert!(keep_mining_tool(id, "minecraft:stone", true, 1.5));
        assert!(!keep_mining_tool(id, "minecraft:dirt", false, 0.5));
        assert!(!keep_mining_tool(id, "minecraft:stone", true, 1.5));
    }

    #[test]
    fn mining_targets_do_not_leak_between_world_archives() {
        let first = (1, u64::MAX - 3);
        let second = (2, u64::MAX - 3);
        assert!(!keep_mining_tool(first, "minecraft:stone", true, 1.5));
        assert!(!keep_mining_tool(second, "minecraft:stone", true, 1.5));
        assert!(keep_mining_tool(first, "minecraft:stone", true, 1.5));
        assert!(keep_mining_tool(second, "minecraft:stone", true, 1.5));
    }

    #[test]
    fn sword_priority_and_strict_damage_order() {
        assert_eq!(
            best_weapon(5.0, [(0, false, 5.0), (1, false, 8.0)]),
            Decision::Swap(1)
        );
        assert_eq!(
            best_weapon(9.0, [(0, false, 12.0), (1, true, 3.0), (2, true, 3.0)]),
            Decision::Swap(1)
        );
        assert_eq!(best_weapon(5.0, [(0, false, 5.0)]), Decision::Keep);
        assert_eq!(
            best_weapon(0.0, [(0, false, 0.0), (1, true, 0.0)]),
            Decision::Pass
        );
        assert_eq!(best_weapon(0.0, [(0, false, 1.0)]), Decision::Swap(0));
    }

    #[test]
    fn weapon_damage_replaces_duplicate_mainhand_modifier_ids() {
        let modifier = |id: &str, slot: &str, amount: f64, operation: &str| {
            Value::Compound(
                [
                    (
                        "type".into(),
                        Value::String("minecraft:attack_damage".into()),
                    ),
                    ("id".into(), Value::String(id.into())),
                    ("slot".into(), Value::String(slot.into())),
                    ("amount".into(), Value::Double(amount)),
                    ("operation".into(), Value::String(operation.into())),
                ]
                .into_iter()
                .collect(),
            )
        };
        let damage = damage(Value::List(vec![
            modifier(
                "minecraft:base_attack_damage",
                "mainhand",
                20.0,
                "add_value",
            ),
            modifier("minecraft:base_attack_damage", "hand", 3.0, "add_value"),
            modifier("minecraft:base_attack_damage", "offhand", 99.0, "add_value"),
            modifier("test:bonus", "any", 0.5, "add_multiplied_total"),
        ]));
        assert_eq!(damage, 7.5);
        assert_eq!(best_weapon(8.0, [(0, false, damage)]), Decision::Keep);
    }

    #[test]
    fn advanced_defaults_and_modes() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker(ADVANCED);
        let defaults = installed(&bag).unwrap();
        assert_eq!(defaults.templates.len(), 8);
        assert_eq!(defaults.tool_swapper, Settings::default());
        assert!(Mode::Any.permits_block_click(false));
        assert!(Mode::OnlyTools.permits_block_click(true));
        assert!(!Mode::OnlyTools.permits_block_click(false));
        assert!(!Mode::NoSwap.permits_block_click(true));
        assert_eq!(Mode::Any.next().next().next(), Mode::Any);
        bag.upgrades[0] = marker(ID);
        let basic = installed(&bag).unwrap();
        assert_eq!(basic.tool_swapper, Settings::default());
        assert!(basic.templates.is_empty());
    }

    #[test]
    fn advanced_settings_round_trip_and_filter_selection() {
        struct Native;
        impl filters::Native for Native {
            fn components(&self, _: &[u8], _: &[u8], _: bool, _: bool) -> Option<bool> {
                Some(true)
            }
            fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
                Some(false)
            }
        }
        let mut bag = Bag::new(0);
        let upgrade = marker(ADVANCED).unwrap();
        let sword = marker("minecraft:diamond_sword").unwrap();
        let pickaxe = marker("minecraft:iron_pickaxe").unwrap();
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.tool_swapper.mode = Mode::NoSwap;
        filter.tool_swapper.swap_weapon = false;
        filter.set_template(0, Some(&sword));
        bag.upgrades[0] = filter.write(&upgrade);
        let saved = installed(&bag).unwrap();
        assert_eq!(saved, filter);
        assert!(!matches_filter(&saved, &bag, &sword, &Native));
        assert!(matches_filter(&saved, &bag, &pickaxe, &Native));
        filter.allow = true;
        assert!(matches_filter(&filter, &bag, &sword, &Native));
        assert!(!matches_filter(&filter, &bag, &pickaxe, &Native));
        filter.enabled = false;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(installed(&bag).is_none());
    }
}
