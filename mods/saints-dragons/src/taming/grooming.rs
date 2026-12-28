//! Brush-only loot. A forced pluck gives the literal species scale instead.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    container_loot::{self, EntityLoot},
    content::World,
    entities::Entity,
    interaction::Stack,
    stacks::{self, GroundItemOutputs},
};

use crate::{ENTITIES, MOBS, STACKS};

static LOOT: OnceLock<EntityLoot> = OnceLock::new();
static RETIRE: OnceLock<GroundItemOutputs> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = LOOT.set(container_loot::require_entity_loot()?);
    let _ = RETIRE.set(stacks::require_ground_item_outputs()?);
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
    // The brush replaces each result with 1..=10 items. The transformed
    // output budget grows by at most that factor, before any tool/state edit.
    if !(1..=10).contains(&count) {
        return None;
    }
    let mut out = Vec::new();
    let mut bytes = 0usize;
    for item in items {
        let capacity = i32::try_from(stacks.info(&item)?.max_count).ok()?;
        let before = out.len();
        apply_count(&mut out, &item, count, capacity)?;
        for stack in &out[before..] {
            bytes = bytes.checked_add(stack.len())?;
        }
        if out.len() > moddedmc_api::abi::MAX_LOOT_RESULT_STACKS * 10
            || bytes > moddedmc_api::abi::MAX_LOOT_RESULT_BYTES * 10
        {
            return None;
        }
    }
    Some(out)
}

/// Replace (not multiply) the original count on **each** result, preserving
/// components. A replacement pack can also roll an unstackable item.
fn apply_count(out: &mut Vec<Vec<u8>>, item: &[u8], count: i32, capacity: i32) -> Option<()> {
    let mut stack: HashMap<String, Value> = fastnbt::from_bytes(item).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(id)) if !id.is_empty() && id != "minecraft:air")
        || !(1..=10).contains(&count)
        || capacity <= 0
    {
        return None;
    }
    let mut remaining = count;
    while remaining > 0 {
        let n = remaining.min(capacity);
        stack.insert("count".into(), Value::Int(n));
        out.push(fastnbt::to_bytes(&stack).ok()?);
        remaining -= n;
    }
    Some(())
}

/// A genuinely empty borrowed hand differs from a nonempty unreadable stack.
pub(super) fn hand_witness(stack: &Stack<'_>) -> Option<Vec<u8>> {
    witness(stack.count(), stack.read())
}

fn witness(count: u32, saved: Option<Vec<u8>>) -> Option<Vec<u8>> {
    if count == 0 {
        saved.map_or_else(|| Some(Vec::new()), |data| data.is_empty().then_some(data))
    } else {
        saved.filter(|data| !data.is_empty())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Drops {
    Complete,
    RolledBack,
    Partial,
}

struct DropWitness {
    id: i32,
    uuid: [u8; 16],
    canonical: Vec<u8>,
}

enum Spawned<T> {
    Refused,
    Tracked(T),
    Untracked,
}

fn saved_id(bytes: &[u8]) -> Option<String> {
    match fastnbt::from_bytes::<HashMap<String, Value>>(bytes)
        .ok()?
        .remove("id")?
    {
        Value::String(id) => Some(id),
        _ => None,
    }
}

pub(super) fn drop_at(world: World<'_>, at: [f64; 3], rewards: &[Vec<u8>]) -> Drops {
    let (Some(stacks), Some(entities), Some(mobs), Some(retire)) =
        (STACKS.get(), ENTITIES.get(), MOBS.get(), RETIRE.get())
    else {
        return Drops::RolledBack;
    };
    publish(
        rewards,
        |offered| {
            let Some(id) = stacks.spawn(world, at, [0.0, 0.2, 0.0], offered) else {
                return Spawned::Refused;
            };
            let witness = entities
                .with_entity(world, id, |entity| {
                    let canonical = stacks.entity_stack(entity)?;
                    if saved_id(&canonical)? != saved_id(offered)?
                        || stacks.info(&canonical)?.count != stacks.info(offered)?.count
                        || stacks.matches_components(&canonical, offered, true, true) != Some(true)
                    {
                        return None;
                    }
                    Some(DropWitness {
                        id,
                        uuid: mobs.uuid(entity)?,
                        canonical,
                    })
                })
                .flatten();
            witness.map_or(Spawned::Untracked, Spawned::Tracked)
        },
        |witness| {
            entities.with_entity(world, witness.id, |entity| {
                mobs.uuid(entity) == Some(witness.uuid)
                    && retire.replace(entity, &witness.canonical, &[], &[])
            }) == Some(true)
        },
    )
}

// Any successful but untracked publication or failed exact retirement prevents a
// full refund. A changed stack or reused entity ID is never blindly discarded.
fn publish<T>(
    rewards: &[Vec<u8>],
    mut spawn: impl FnMut(&[u8]) -> Spawned<T>,
    mut retire: impl FnMut(T) -> bool,
) -> Drops {
    let mut spawned = Vec::new();
    for reward in rewards {
        let removed = match spawn(reward) {
            Spawned::Tracked(witness) => {
                spawned.push(witness);
                continue;
            }
            Spawned::Refused => true,
            Spawned::Untracked => false,
        };
        let mut removed = removed;
        for witness in spawned {
            removed &= retire(witness);
        }
        return if removed {
            Drops::RolledBack
        } else {
            Drops::Partial
        };
    }
    Drops::Complete
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_nonempty_hand_is_not_an_empty_or_matching_witness() {
        assert_eq!(witness(0, None), Some(Vec::new()));
        assert_eq!(witness(1, None), None);
        assert_eq!(witness(1, Some(Vec::new())), None);
        assert_eq!(witness(0, Some(vec![1])), None);
        assert_eq!(witness(1, Some(vec![1])), Some(vec![1]));
    }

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
            publish::<i32>(&[], |_| unreachable!(), |_| unreachable!()),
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
                |s| {
                    if s[0] == veto {
                        Spawned::Refused
                    } else {
                        Spawned::Tracked(i32::from(s[0]))
                    }
                },
                |id| {
                    retired.push(id);
                    id != missing
                },
            );
            assert_eq!(actual, expected);
            assert_eq!(retired, if veto == 3 { vec![1, 2] } else { vec![] });
        }
    }
    #[test]
    fn untracked_output_is_never_treated_as_an_empty_refused_drop() {
        let rewards = [vec![1], vec![2], vec![3]];
        let mut retired = Vec::new();
        assert_eq!(
            publish(
                &rewards,
                |s| if s[0] == 2 {
                    Spawned::Untracked
                } else {
                    Spawned::Tracked(s[0])
                },
                |id| {
                    retired.push(id);
                    true
                },
            ),
            Drops::Partial
        );
        assert_eq!(retired, [1]);
    }
}
