//! Single-item GrindstoneHelper processing. Preserve unrelated saved components.
use crate::grinding::{experience_bound, recovered_experience, repair_cost};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    effects::{self, Effects, SOUND_BLOCKS},
    interaction::{BlockUseResult, UseBlock},
    mobs::{self, Mobs},
};
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::{BuildHasher, Hasher},
    sync::OnceLock,
};

pub type Compound = HashMap<String, Value>;
static MOBS: OnceLock<Mobs> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = MOBS.set(mobs::require()?);
    let _ = EFFECTS.set(effects::require()?);
    Ok(())
}

pub struct ResultStack {
    pub item: Compound,
    pub bound: i32,
    pub admission: u32,
}

pub fn single(input: &Compound) -> Option<ResultStack> {
    if !matches!(input.get("count"), None | Some(Value::Int(1))) {
        return None;
    }
    let Value::String(id) = input.get("id")? else {
        return None;
    };
    let book = id == "minecraft:enchanted_book";
    let key = if book {
        "minecraft:stored_enchantments"
    } else {
        "minecraft:enchantments"
    };
    let mut item = input.clone();
    let Some(Value::Compound(components)) = item.get_mut("components") else {
        return None;
    };
    let Some(Value::Compound(enchants)) = components.get(key) else {
        return None;
    };
    if enchants.is_empty() {
        return None;
    }
    let registry = crate::effective_enchantments::entries()?;
    let mut curses = Compound::new();
    let mut costs = Vec::new();
    for (id, value) in enchants {
        let Value::Int(level) = value else {
            return None;
        };
        if *level <= 0 {
            return None;
        }
        let entry = crate::effective_enchantments::get(&registry, id)?;
        if entry.curse() {
            curses.insert(id.clone(), value.clone());
        } else {
            costs.push(crate::effective_enchantments::minimum_cost(entry, *level));
        }
    }
    let admission = costs.iter().copied().fold(0i32, i32::wrapping_add).max(0) as u32;
    let bound = experience_bound(costs);
    let penalty = repair_cost(curses.len());
    if curses.is_empty() {
        components.remove(key);
    } else {
        components.insert(key.into(), Value::Compound(curses));
    }
    // Repair cost of zero is the item default; preserve all other components.
    if penalty == 0 {
        components.remove("minecraft:repair_cost");
    } else {
        components.insert("minecraft:repair_cost".into(), Value::Int(penalty));
    }
    let transmute = book && !components.contains_key(key);
    if components.is_empty() {
        item.remove("components");
    }
    if transmute {
        item.insert("id".into(), Value::String("minecraft:book".into()));
    }
    Some(ResultStack {
        item,
        bound,
        admission,
    })
}

pub fn roll(bound: i32) -> u32 {
    if bound <= 0 {
        return 0;
    }
    // Independently seeded native randomness; exact Java world RNG is not exposed.
    let bound64 = bound as u64;
    let mut state = RandomState::new().build_hasher();
    let limit = u64::MAX - u64::MAX % bound64;
    for nonce in 0u64.. {
        state.write_u64(nonce);
        let v = state.finish();
        if v < limit {
            return recovered_experience(bound, (v % bound64) as i32)
                .unwrap_or(0)
                .max(0) as u32;
        }
    }
    unreachable!()
}

pub fn hand(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(player) = ctx.player else {
        return BlockUseResult::Pass;
    };
    // Do not silently consume or ignore the second hand in a two-input recipe.
    let other = if ctx.main_hand {
        40
    } else {
        let Some(slot) = player.player_selected_slot() else {
            return BlockUseResult::Pass;
        };
        slot
    };
    if player.player_inventory_item(other).is_some() || ctx.stack.count() != 1 {
        return BlockUseResult::Pass;
    }
    let Some(before) = ctx.stack.read() else {
        return BlockUseResult::Pass;
    };
    let Some(result) = fastnbt::from_bytes(&before)
        .ok()
        .and_then(|item| single(&item))
    else {
        return BlockUseResult::Pass;
    };
    let Ok(after) = fastnbt::to_bytes(&result.item) else {
        return BlockUseResult::Fail;
    };
    let Some(view) = player.view() else {
        return BlockUseResult::Fail;
    };
    if !ctx.stack.write(&after) {
        return BlockUseResult::Fail;
    }
    let points = roll(result.bound);
    // shortcut: the SDK awards XP via physical orbs. Replace with direct
    // mending-aware player award when the shared player XP interface exists.
    if points > 0
        && MOBS.get().and_then(|m| {
            m.award_experience(
                ctx.world,
                [view.position[0], view.position[1] + 1.2, view.position[2]],
                points,
            )
        }) != Some(true)
    {
        ctx.stack.write(&before);
        return BlockUseResult::Fail;
    }
    crate::advancements::fire(player, crate::advancements::GRIND);
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            ctx.world,
            [ctx.position.x, ctx.position.y, ctx.position.z].map(|v| f64::from(v) + 0.5),
            "minecraft:block.grindstone.use",
            SOUND_BLOCKS,
            1.,
            1.,
        );
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(nbt: Value) -> Compound {
        let Value::Compound(value) = nbt else {
            panic!("stack")
        };
        value
    }
    #[test]
    fn strips_noncurse_and_rebuilds_penalty_without_touching_damage_or_name() {
        let input = item(
            fastnbt::nbt!({"id":"minecraft:diamond_sword","count":1i32,"components":{
                "minecraft:enchantments":{"minecraft:sharpness":3i32,"minecraft:vanishing_curse":1i32},
                "minecraft:damage":42i32,"minecraft:repair_cost":15i32,"minecraft:custom_name":"name"
            }}),
        );
        let result = single(&input).unwrap();
        assert_eq!(result.bound, 12);
        assert_eq!(result.admission, 23);
        assert_eq!(
            result.item["components"],
            fastnbt::nbt!({
                "minecraft:enchantments":{"minecraft:vanishing_curse":1i32},
                "minecraft:damage":42i32,"minecraft:repair_cost":1i32,"minecraft:custom_name":"name"
            })
        );
    }
    #[test]
    fn books_transmute_only_without_curses_and_unknown_enchantments_fail_closed() {
        let input = item(
            fastnbt::nbt!({"id":"minecraft:enchanted_book","count":1i32,"components":{
                "minecraft:stored_enchantments":{"minecraft:efficiency":1i32},"minecraft:repair_cost":3i32
            }}),
        );
        let output = single(&input).unwrap();
        assert_eq!(output.bound, 1);
        assert_eq!(
            output.item,
            item(fastnbt::nbt!({"id":"minecraft:book","count":1i32}))
        );
        let unknown = item(
            fastnbt::nbt!({"id":"minecraft:enchanted_book","count":1i32,"components":{
                "minecraft:stored_enchantments":{"example:custom":1i32}
            }}),
        );
        assert!(single(&unknown).is_none());
        let cursed = item(
            fastnbt::nbt!({"id":"minecraft:enchanted_book","count":1i32,"components":{
                "minecraft:stored_enchantments":{"minecraft:binding_curse":1i32}
            }}),
        );
        let result = single(&cursed).unwrap();
        assert_eq!(result.bound, 0);
        assert_eq!(
            result.item["id"],
            Value::String("minecraft:enchanted_book".into())
        );
    }
    #[test]
    fn custom_registry_cost_and_curse_membership_control_grinding() {
        let input = item(fastnbt::nbt!({
            "id":"minecraft:enchanted_book","count":1i32,
            "components":{
                "minecraft:stored_enchantments":{"cei_test:ordinary":2i32,"cei_test:curse":1i32},
                "minecraft:custom_data":{"Marker":7i32}
            }
        }));
        let result = single(&input).unwrap();
        assert_eq!(result.admission, 10);
        assert_eq!(result.bound, 5);
        assert_eq!(
            result.item["components"],
            fastnbt::nbt!({
                "minecraft:stored_enchantments":{"cei_test:curse":1i32},
                "minecraft:custom_data":{"Marker":7i32},
                "minecraft:repair_cost":1i32
            })
        );
        assert_eq!(
            result.item["id"],
            Value::String("minecraft:enchanted_book".into())
        );
    }
    #[test]
    fn rolls_stay_within_release_bounds() {
        for _ in 0..100 {
            assert!((12..24).contains(&roll(12)));
        }
        assert_eq!(roll(0), 0);
    }
}
