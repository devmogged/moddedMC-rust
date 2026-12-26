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
#[derive(Clone, Default)]
struct KeyCycle {
    target: String,
    given: std::collections::VecDeque<String>,
}

impl KeyCycle {
    fn select(
        &mut self,
        target: &str,
        held: &[u8],
        inventory: &[Stack],
        valid: impl Fn(&[u8]) -> bool,
    ) -> Option<usize> {
        if self.target != target {
            self.target = target.to_owned();
            self.given.clear();
        }
        if let Some(id) = item_id(held)
            && valid(held)
            && !self.given.contains(&id)
        {
            self.given.push_back(id);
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
        let next = candidates
            .iter()
            .find(|(_, id)| !self.given.contains(id))
            .cloned()
            .or_else(|| {
                while let Some(old) = self.given.pop_front() {
                    if let Some(candidate) = candidates.iter().find(|(_, id)| *id == old) {
                        return Some(candidate.clone());
                    }
                }
                None
            })?;
        self.given.push_back(next.1);
        Some(next.0)
    }
}

static KEY_CYCLES: LazyLock<Mutex<HashMap<MiningTargetKey, KeyCycle>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn swap_for_target(
    world: World<'_>,
    player: Entity<'_>,
    target: &str,
    valid: impl Fn(&Host, &[u8]) -> bool,
) -> bool {
    let pending = std::cell::RefCell::new(None);
    let swapped = run(world, player, true, |host, id, bag, _, held, inventory| {
        if !bag.upgrades.iter().flatten().any(|raw| {
            single_item_id(raw).as_deref() == Some(ADVANCED)
                && filters::Filter::read(raw).is_some_and(|f| f.enabled)
        }) {
            return Decision::Pass;
        }
        let key = (world.id(), id);
        let Some(mut cycle) = KEY_CYCLES
            .lock()
            .ok()
            .map(|cycles| cycles.get(&key).cloned().unwrap_or_default())
        else {
            return Decision::Pass;
        };
        let Some(slot) = cycle.select(target, held, inventory, |raw| valid(host, raw)) else {
            return Decision::Pass;
        };
        *pending.borrow_mut() = Some((key, cycle));
        Decision::Swap(slot)
    })
    .unwrap_or(false);
    if swapped
        && let Some((key, cycle)) = pending.into_inner()
        && let Ok(mut cycles) = KEY_CYCLES.lock()
    {
        if cycles.len() >= 4096 && !cycles.contains_key(&key) {
            cycles.clear();
        }
        cycles.insert(key, cycle);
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
mod toggle_tests {
    use super::*;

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
