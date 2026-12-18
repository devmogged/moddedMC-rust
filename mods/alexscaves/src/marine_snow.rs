//! Exact loaded Marine Snow growth actions with journaled physical-hand debit.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    block_output::CellEdit,
    entities::{self, EntitiesExtension},
    fluid_world,
    interaction::PreUseRay,
    mobs, multi_entity_cas,
    player_transactions::SlotEdit,
};

use crate::{CONTENT, neodymium::relative};

const CORALS: [&str; 5] = ["tube", "brain", "bubble", "fire", "horn"];
const FORMS: [&str; 4] = ["_coral_block", "_coral", "_coral_fan", "_coral_wall_fan"];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    fluid_world::require()?;
    multi_entity_cas::require_player_cells()?;
    Ok(())
}

fn dead_coral_successor(id: &str) -> Option<String> {
    let name = id.strip_prefix("minecraft:dead_")?;
    let (family, suffix) = name.split_once('_')?;
    (CORALS.contains(&family)
        && FORMS
            .iter()
            .any(|form| form.strip_prefix('_') == Some(suffix)))
    .then(|| format!("minecraft:{name}"))
}

fn split_state(selector: &str) -> Option<(&str, Option<&str>)> {
    if let Some((id, rest)) = selector.split_once('[') {
        Some((id, Some(rest.strip_suffix(']')?)))
    } else {
        Some((selector, None))
    }
}

fn growth_target(selector: &str) -> Option<String> {
    let (id, props) = split_state(selector)?;
    if let Some(target) = dead_coral_successor(id) {
        // Forge carries over common properties. The corresponding stock coral
        // pair has the same selectors where shared (waterlogged, wall facing).
        return Some(match props {
            Some(props) => format!("{target}[{props}]"),
            None => target,
        });
    }
    None
}

fn remainder(raw: &[u8], creative: bool) -> Option<Vec<u8>> {
    let mut stack: HashMap<String, Value> = fastnbt::from_bytes(raw).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == "alexscaves:marine_snow") {
        return None;
    }
    let count = match stack.get("count") {
        Some(Value::Int(count @ 1..)) => *count,
        _ => return None,
    };
    if creative {
        return Some(raw.to_vec());
    }
    if count == 1 {
        return Some(Vec::new());
    }
    stack.insert("count".to_owned(), Value::Int(count - 1));
    fastnbt::to_bytes(&stack).ok()
}

fn wet(ray: &PreUseRay<'_>, pos: Pos) -> Option<bool> {
    let fluids = fluid_world::require().ok()?;
    Some(
        std::iter::once(pos)
            .chain((0..6).map(|face| relative(pos, face)))
            .any(|cell| {
                fluids
                    .inspect(ray.world, cell)
                    .is_some_and(|fluid| fluid.fluid.as_deref() == Some("minecraft:water"))
            }),
    )
}

fn apply(ray: &PreUseRay<'_>) -> Option<bool> {
    if !ray.may_build {
        return None;
    }
    let mode = mobs::require().ok()?.game_mode(ray.player)?;
    if !matches!(mode, 0 | 1) {
        return None;
    }
    let rest = remainder(ray.stack_nbt, mode == 1)?;
    let (pos, _) = ray.block?;
    let before = ray.world.block_state(pos)?;
    let content = *CONTENT.get()?;
    let selected = content.describe_state(before)?;
    let next = if let Some(selector) = growth_target(&selected) {
        content.state(&selector)?
    } else {
        crate::cave_clusters::mussel_growth(before)?
    };
    if next == before || !wet(ray, pos)? {
        return None;
    }
    let slot = if ray.main_hand {
        ray.player.player_selected_slot().filter(|slot| *slot < 9)?
    } else {
        40
    };
    let hand = SlotEdit {
        slot,
        expected: ray.stack_nbt,
        replacement: &rest,
    };
    let edit = CellEdit {
        position: pos,
        state: before,
        replacement_state: next,
        incarnation: 0,
        expected: None,
        replacement: None,
    };
    Some(multi_entity_cas::require_player_cells().ok()?.compare(
        ray.world,
        ray.player,
        &[hand],
        &[edit],
        &[],
    ))
}

pub(crate) fn pre_use(ray: &PreUseRay<'_>) -> bool {
    apply(ray).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{CORALS, FORMS, growth_target};

    #[test]
    fn dead_stock_forms_keep_target_properties_and_live_forms_are_not_edited() {
        for family in CORALS {
            for form in FORMS {
                let dead = format!("minecraft:dead_{family}{form}");
                let live = format!("minecraft:{family}{form}");
                assert_eq!(growth_target(&dead), Some(live.clone()));
                assert_eq!(growth_target(&live), None);
            }
        }
        assert_eq!(
            growth_target("minecraft:dead_tube_coral_wall_fan[facing=east,waterlogged=false]")
                .as_deref(),
            Some("minecraft:tube_coral_wall_fan[facing=east,waterlogged=false]")
        );
    }
}
