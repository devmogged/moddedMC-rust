//! Brush-only loot. A forced pluck gives the literal species scale instead.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    container_loot::{self, EntityLoot},
    content::World,
    entities::Entity,
};

use crate::{ENTITIES, STACKS};

static LOOT: OnceLock<EntityLoot> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = LOOT.set(container_loot::require_entity_loot()?);
    Ok(())
}

/// DragonLootTables.dropGroomingLoot gets one roll with the dragon's origin,
/// THIS_ENTITY and the brushing player's luck. There is no tool context.
pub(super) fn roll(
    mob: Entity<'_>,
    player: Entity<'_>,
    species: &str,
    count: i32,
) -> Option<Vec<Vec<u8>>> {
    let table = format!("saintsdragons:gameplay/grooming/{species}");
    let luck = player.attribute_value("minecraft:luck")? as f32;
    let items = LOOT.get()?.roll_gift(mob, &table, None, luck)?;
    let stacks = STACKS.get()?;
    let mut out = Vec::new();
    for item in items {
        let capacity = i32::try_from(stacks.info(&item)?.max_count).ok()?.max(1);
        apply_count(&mut out, &item, count, capacity)?;
    }
    Some(out)
}

/// Replace (not multiply) the original count on **each** result, preserving
/// components. A replacement pack can also roll an unstackable item.
fn apply_count(out: &mut Vec<Vec<u8>>, item: &[u8], count: i32, capacity: i32) -> Option<()> {
    let mut stack: HashMap<String, Value> = fastnbt::from_bytes(item).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(id)) if !id.is_empty() && id != "minecraft:air")
        || capacity <= 0
    {
        return None;
    }
    let mut remaining = count.max(1);
    while remaining > 0 {
        let n = remaining.min(capacity);
        stack.insert("count".into(), Value::Int(n));
        out.push(fastnbt::to_bytes(&stack).ok()?);
        remaining -= n;
    }
    Some(())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Drops {
    Complete,
    RolledBack,
    Partial,
}

pub(super) fn drop_at(world: World<'_>, at: [f64; 3], rewards: &[Vec<u8>]) -> Drops {
    let (Some(stacks), Some(entities)) = (STACKS.get(), ENTITIES.get()) else {
        return Drops::RolledBack;
    };
    publish(
        rewards,
        |stack| stacks.spawn(world, at, [0.0, 0.2, 0.0], stack),
        |id| entities.with_entity(world, id, |e| stacks.set_entity_stack(e, &[])) == Some(true),
    )
}

// A plugin can veto a later drop. Retire every earlier output before
// refunding the brush and the shedding cycle. If an output is already
// beyond our control, do not allow the same cycle to pay out again.
fn publish(
    rewards: &[Vec<u8>],
    mut spawn: impl FnMut(&[u8]) -> Option<i32>,
    mut retire: impl FnMut(i32) -> bool,
) -> Drops {
    let mut spawned = Vec::new();
    for reward in rewards {
        let Some(id) = spawn(reward) else {
            let mut removed = true;
            for id in spawned {
                removed &= retire(id);
            }
            return if removed {
                Drops::RolledBack
            } else {
                Drops::Partial
            };
        };
        spawned.push(id);
    }
    Drops::Complete
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_brush_count_replaces_every_roll_and_keeps_components() {
        let mut out = Vec::new();
        let data = Value::Compound(HashMap::from([("marker".into(), Value::Int(17))]));
        for (id, count, limit) in [
            ("minecraft:emerald", 22, 64),
            ("minecraft:diamond", 31, 64),
            ("minecraft:saddle", 1, 1),
        ] {
            let stack = HashMap::from([
                ("id", Value::String(id.into())),
                ("count", Value::Int(count)),
                ("components", data.clone()),
            ]);
            apply_count(&mut out, &fastnbt::to_bytes(&stack).unwrap(), 7, limit).unwrap();
        }
        assert_eq!(out.len(), 9);
        for (i, item) in out.iter().enumerate() {
            let decoded: HashMap<String, Value> = fastnbt::from_bytes(item).unwrap();
            assert_eq!(decoded["count"], Value::Int(if i < 2 { 7 } else { 1 }));
            assert_eq!(decoded["components"], data);
        }
    }

    #[test]
    fn empty_roll_is_valid_and_cancelled_output_does_not_allow_a_partial_refund() {
        assert_eq!(
            publish(&[], |_| unreachable!(), |_| unreachable!()),
            Drops::Complete
        );
        let rewards = [vec![1], vec![2], vec![3]];
        for (veto, missing, expected) in [
            (1, 0, Drops::RolledBack),
            (3, 0, Drops::RolledBack),
            (3, 1, Drops::Partial),
            (4, 0, Drops::Complete),
        ] {
            let mut retired = Vec::new();
            let actual = publish(
                &rewards,
                |s| (s[0] != veto).then_some(i32::from(s[0])),
                |id| {
                    retired.push(id);
                    id != missing
                },
            );
            assert_eq!(actual, expected);
            assert_eq!(retired, if veto == 3 { vec![1, 2] } else { vec![] });
        }
    }
}
