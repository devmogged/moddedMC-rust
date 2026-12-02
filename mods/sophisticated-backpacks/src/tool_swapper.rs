//! Basic tool swapper, matching the release's automatic click/attack selection.
use super::*;
use crate::player_upgrades::{ToolCandidate, best_tool};

const ID: &str = "sophisticatedbackpacks:tool_swapper_upgrade";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Pass,
    Keep,
    Swap(usize),
}

fn installed(bag: &Bag) -> bool {
    bag.infinity() == 0
        && bag
            .upgrades
            .iter()
            .flatten()
            .any(|raw| single_item_id(raw).as_deref() == Some(ID))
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
    for modifier in modifiers {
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
    best_sword
        .0
        .or(best_tool.0)
        .map_or(Decision::Keep, Decision::Swap)
}

fn run(
    world: World<'_>,
    entity: Entity<'_>,
    choose: impl Fn(&Host, &Bag, &[u8]) -> Decision,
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
        let Some(bag) = store.bags.get(&canonical).filter(|bag| installed(bag)) else {
            continue;
        };
        let slot = match choose(host, bag, held) {
            Decision::Pass => continue,
            Decision::Keep => return Some(true),
            Decision::Swap(slot) => slot,
        };
        let limit = host.stacks.info(held)?.max_count;
        let Some((trial, selected)) =
            transfers::tool_swap_plan(bag, slot, held, limit, &host.stacks)
        else {
            continue;
        };
        let mut replacement = snapshot.slots.clone();
        replacement[usize::from(snapshot.selected)] = selected;
        store.bags.insert(canonical, trial);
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
    Some(false)
}

/// Before a normal block click, with the native target state and break context.
/// The progress callback receives the stack and whether to use the fake player.
// shortcut: needs host pre-block-click dispatch, native destroy progress for
// real/fake player and previous clicked block tracking before vanilla mining.
pub fn on_block_click(
    world: World<'_>,
    entity: Entity<'_>,
    state: u32,
    same_block_or_zero_hardness: bool,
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
    run(world, entity, |host, bag, held| {
        if !tool(host, held) && host.stacks.component(held, "minecraft:weapon").is_none() {
            return Decision::Pass;
        }
        let Some(main) = inspection.tool(held, state) else {
            return Decision::Pass;
        };
        let good = (!main.requires_correct_tool || main.correct_for_drops)
            && (main.speed > 1.5 || progress(held, false) >= 1.0);
        if good && same_block_or_zero_hardness {
            return Decision::Keep;
        }
        let candidates = bag.items.iter().enumerate().filter_map(|(slot, raw)| {
            let raw = raw.as_deref()?;
            Some(ToolCandidate {
                slot,
                tool: inspection.tool(raw, state)?,
                progress: progress(raw, true),
                filter_matches: true,
            })
        });
        best_tool(if good { main.speed } else { 0.0 }, candidates)
            .map_or(Decision::Pass, Decision::Swap)
    })
    .unwrap_or(false)
}

/// Before the native attack reads the held stack and damage modifiers.
// shortcut: needs host pre-player-attack dispatch before inventory/attack locks.
pub fn on_attack(world: World<'_>, entity: Entity<'_>) -> bool {
    run(world, entity, |host, bag, held| {
        if sword(host, held) {
            return Decision::Keep;
        }
        if !tool(host, held) {
            return Decision::Pass;
        }
        let candidates = bag.items.iter().enumerate().filter_map(|(slot, raw)| {
            let raw = raw.as_deref()?;
            let is_sword = sword(host, raw);
            (is_sword || tool(host, raw)).then(|| (slot, is_sword, weapon_damage(host, raw)))
        });
        best_weapon(weapon_damage(host, held), candidates)
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    #[test]
    fn basic_upgrade_only() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker("sophisticatedbackpacks:advanced_tool_swapper_upgrade");
        assert!(!installed(&bag));
        bag.upgrades[0] = marker(ID);
        assert!(installed(&bag));
    }
}
