//! Source Chorus Blade: Void-tier sword and short-range random right-click
//! teleport. The original performs ten attempts, keeping the player's Y
//! coordinate fixed, and requires air at the destination and a block below.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    interaction::{UseItem, UseResult},
    items::{Item, ItemDefaults},
};

use crate::{CONTENT, EFFECTS, equipment};

pub const ID: &str = "legendary_monsters:chorus_blade";
const RANGE: f64 = 10.0;
const ATTEMPTS: u64 = 10;
const COOLDOWN: u32 = 60;
const TELEPORT_SOUND: &str = "minecraft:entity.enderman.teleport";

const SOURCE_LORE: [&str; 2] = [
    "§6Special Ability: §7 Teleports player to random location nearby.",
    "§7 for example it can be used to dodge an attack. §6[RIGHT CLICK TO USE]",
];

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let Value::Compound(mut components) = equipment::void_sword_components() else {
        unreachable!("Void sword components are always a compound");
    };
    // Unlike Void Sword, the source ChorusBladeItem constructor doesn't
    // override rarity; default/common is inherited from SwordItem.
    components.remove("minecraft:rarity");
    components.insert(
        "minecraft:lore".to_owned(),
        Value::List(
            SOURCE_LORE
                .iter()
                .map(|line| Value::String((*line).into()))
                .collect(),
        ),
    );
    let stack = HashMap::from([
        (
            "id".to_owned(),
            Value::String("minecraft:diamond_sword".into()),
        ),
        ("components".to_owned(), Value::Compound(components)),
    ]);
    let nbt = fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: ID,
            display_name: "Chorus Blade",
            carrier: "minecraft:diamond_sword",
            model: "legendary_monsters:item/chorus_blade",
        },
        &nbt,
    )
}

/// SplitMix64 bounds the work to 10 deterministic candidates. It varies with
/// actor and world tick and uses no global RNG lock on the server tick thread.
fn mix(mut n: u64) -> u64 {
    n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    n ^ (n >> 31)
}

fn candidate(origin: [f64; 3], actor: i32, tick: u64, attempt: u64) -> [f64; 3] {
    let seed = mix((actor as u64).rotate_left(19) ^ tick.rotate_left(7) ^ attempt);
    let unit = |n| ((n >> 11) as f64) / 9_007_199_254_740_992.0;
    let x = origin[0] + (unit(seed) - 0.5) * RANGE;
    let z = origin[2] + (unit(mix(seed)) - 0.5) * RANGE;
    [x, origin[1], z]
}

fn as_block(position: [f64; 3]) -> Option<Pos> {
    if !position.iter().all(|coordinate| coordinate.is_finite())
        || position[0].abs() > 29_999_995.0
        || position[2].abs() > 29_999_995.0
        || position[1] < -20_000.0
        || position[1] > 20_000.0
    {
        return None;
    }
    Some(Pos {
        x: position[0].floor() as i32,
        y: position[1].floor() as i32,
        z: position[2].floor() as i32,
    })
}

fn is_empty(state: u32, empty: &[u32]) -> bool {
    empty.contains(&state)
}

fn valid_destination(world: World<'_>, at: [f64; 3]) -> bool {
    let (Some(content), Some(pos)) = (CONTENT.get(), as_block(at)) else {
        return false;
    };
    let empty = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .into_iter()
        .filter_map(|name| content.state(name))
        .collect::<Vec<_>>();
    if empty.is_empty() {
        return false;
    }
    let mut states = [0; 2];
    let blocks = [
        pos,
        Pos {
            y: pos.y - 1,
            ..pos
        },
    ];
    world.read(&blocks, &mut states) && is_empty(states[0], &empty) && !is_empty(states[1], &empty)
}

pub fn on_use(context: &mut UseItem<'_>) -> UseResult {
    if context.item != ID {
        return UseResult::Pass;
    }
    let Some(player) = context.player else {
        return UseResult::Fail;
    };
    let (Some(online_player), Some(dimension)) = (player.as_player(), context.world.dimension_id())
    else {
        return UseResult::Fail;
    };
    let Some(view) = player.view() else {
        return UseResult::Fail;
    };
    let origin = view.position;
    let tick = moddedmc_api::tick_count();
    for attempt in 0..ATTEMPTS {
        let at = candidate(origin, player.id(), tick, attempt);
        if valid_destination(context.world, at)
            && online_player.teleport(dimension, at[0], at[1], at[2], None)
        {
            player.reset_fall_distance();
            break;
        }
    }
    // ChorusBladeItem.use first adds 20 ticks, then its execute helper adds
    // 60 ticks. The latter wins even when all ten destinations are blocked.
    context.cooldown(COOLDOWN);
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            context.world,
            origin,
            TELEPORT_SOUND,
            SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_random_attempts_are_bounded_and_stable() {
        let origin = [1500.3, 70.5, -250.7];
        let first = candidate(origin, 123, 500, 0);
        assert_eq!(first, candidate(origin, 123, 500, 0));
        assert_ne!(first, candidate(origin, 123, 500, 1));
        assert_ne!(first, candidate(origin, 123, 501, 0));
        for attempt in 0..ATTEMPTS {
            let at = candidate(origin, 123, 500, attempt);
            assert!((at[0] - origin[0]).abs() < RANGE / 2.0);
            assert!((at[2] - origin[2]).abs() < RANGE / 2.0);
            assert_eq!(at[1], origin[1]);
        }
    }

    #[test]
    fn source_lore_and_placement_bounds() {
        assert_eq!(SOURCE_LORE.len(), 2);
        assert_eq!(COOLDOWN, 60);
        assert_eq!(
            as_block([-0.2, 70.9, -10.1]),
            Some(Pos {
                x: -1,
                y: 70,
                z: -11
            })
        );
        assert_eq!(as_block([f64::NAN, 70.0, 5.0]), None);
        assert_eq!(as_block([30_000_000.0, 70.0, 5.0]), None);
    }
}
