//! Native tack and mount gestures for a 2.0.2 Candicorn.
use std::{collections::BTreeMap, sync::Mutex};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, EntityView},
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    equipment::{self, Slot},
    interaction::{UseMob, UseResult},
    mobs, stacks,
};

const SADDLE: &str = "minecraft:saddle";
const SHEARS: &str = "minecraft:shears";
// Serialize the rare physical gesture so two players cannot both pay a saddle
// for the same empty slot. Don't take this lock on ordinary entity ticks.
static TACK: Mutex<()> = Mutex::new(());

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_storage()?;
    equipment::require()?.require_living_actions()?;
    stacks::require()?.require_damage()
}

fn live_tack(mob: Entity<'_>) -> Option<Option<Vec<u8>>> {
    // This is the native equipment snapshot, not a second remembered saddle bit.
    // Only read it on an actual click. A read/parse refusal is not an empty slot.
    let raw = mobs::require_storage().ok()?.save(mob)?;
    let root: fastnbt::Value = fastnbt::from_bytes(&raw).ok()?;
    let Value::Compound(root) = root else {
        return None;
    };
    match root.get("equipment") {
        None => Some(None),
        Some(Value::Compound(installed)) => match installed.get("saddle") {
            None => Some(None),
            Some(Value::Compound(stored)) => match stored.get("id") {
                Some(Value::String(id)) if id == SADDLE => {
                    Some(Some(fastnbt::to_bytes(stored).ok()?))
                }
                Some(Value::String(id)) if id == "minecraft:air" => Some(None),
                _ => None,
            },
            _ => None,
        },
        Some(_) => None,
    }
}

pub(crate) fn interact(
    ctx: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    item: &str,
    owner: Option<[u8; 16]>,
) -> Option<UseResult> {
    let registry = mobs::require().ok()?;
    let owner_click = owner.is_some_and(|uuid| registry.uuid(player) == Some(uuid));
    let eligible = owner.is_some()
        && mob.age().is_some_and(|age| age >= 0)
        && mob.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0
        && mob.is_equine();
    if !eligible {
        return None;
    }
    if item != SADDLE && item != SHEARS && (ctx.sneaking || !owner_click) {
        return None;
    }

    let _tack = TACK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(saddle) = live_tack(mob) else {
        return Some(UseResult::Fail);
    };
    let Ok(equipment) = equipment::require() else {
        return Some(UseResult::Fail);
    };
    if item == SADDLE && saddle.is_none() {
        let Some(raw) = ctx.stack.read() else {
            return Some(UseResult::Fail);
        };
        let Ok(Value::Compound(mut stack)) = fastnbt::from_bytes(&raw) else {
            return Some(UseResult::Fail);
        };
        stack.insert("count".to_owned(), Value::Int(1));
        let Ok(raw) = fastnbt::to_bytes(&stack) else {
            return Some(UseResult::Fail);
        };
        if !equipment.set_living_equipment(mob, Slot::Saddle, Some(&raw), false) {
            return Some(UseResult::Fail);
        }
        if !ctx.creative {
            ctx.stack.shrink(1);
        }
        return Some(UseResult::Success);
    }
    if item == SHEARS
        && let Some(saddle) = saddle.as_ref()
    {
        if !owner_click {
            return Some(UseResult::Fail);
        }
        let worn = if ctx.creative {
            None
        } else {
            let (Some(raw), Ok(stacks)) = (ctx.stack.read(), stacks::require()) else {
                return Some(UseResult::Fail);
            };
            let Some(worn) = stacks.damage(&raw, 1) else {
                return Some(UseResult::Fail);
            };
            Some(worn)
        };
        if !equipment.set_living_equipment(mob, Slot::Saddle, None, false) {
            return Some(UseResult::Fail);
        }
        if worn.is_some_and(|next| !ctx.stack.write(&next)) {
            equipment.set_living_equipment(mob, Slot::Saddle, Some(saddle), false);
            return Some(UseResult::Fail);
        }
        return Some(UseResult::Success);
    }
    if !ctx.sneaking && owner_click && saddle.is_some() {
        return Some(
            if registry.passengers(mob).is_empty()
                && player.vehicle().is_none()
                && player.start_riding(mob.id(), false)
            {
                UseResult::Success
            } else {
                UseResult::Fail
            },
        );
    }
    None
}
