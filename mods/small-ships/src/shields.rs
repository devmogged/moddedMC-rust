//! Field shield mounting and hull protection.

use crate::{API, Interfaces, LIVE, SHIP_ACTION_LOCK, dockyard, leash};
use moddedmc_api::{
    abi::SOUND_NEUTRAL,
    entities::Entity,
    interaction::{UseMob, UseResult},
};
use std::collections::HashMap;

const KEY: &str = "smallships:shields";
const DRAKKAR: usize = 4;
const CAPACITY: usize = 10;

type Stack = HashMap<String, fastnbt::Value>;

fn is_shield(tag: &Stack) -> bool {
    tag.get("id") == Some(&fastnbt::Value::String("minecraft:shield".into()))
        && tag.get("count") == Some(&fastnbt::Value::Int(1))
}

// Shieldable.java:153-154 mounts a single copy even if the held stack is larger.
fn single_shield(mut tag: Stack) -> Option<Stack> {
    if !matches!(tag.get("count"), Some(fastnbt::Value::Int(count)) if *count > 0) {
        return None;
    }
    tag.insert("count".into(), fastnbt::Value::Int(1));
    is_shield(&tag).then_some(tag)
}

#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Shields {
    slots: Vec<Stack>,
}

fn decode(bytes: &[u8]) -> Option<Shields> {
    let shields: Shields = fastnbt::from_bytes(bytes).ok()?;
    (shields.slots.len() <= CAPACITY && shields.slots.iter().all(is_shield)).then_some(shields)
}

fn load(actor: Entity<'_>) -> Option<Shields> {
    match actor.data(KEY) {
        None => Some(Shields::default()),
        Some(bytes) => decode(&bytes),
    }
}

// Shieldable.java:119-137; SmallShipsConfig.java:290-291.
fn factor(count: usize, reduction: f64) -> f32 {
    // The saved hull model cannot represent negative damage or healing wrecks.
    (1. - (count as f64 * reduction / 100.) as f32).max(0.)
}

pub(crate) fn damage_factor(actor: Entity<'_>, kind: usize) -> f32 {
    if kind != DRAKKAR {
        return 1.;
    }
    load(actor).map_or(1., |shields| {
        factor(
            shields.slots.len(),
            crate::config::get().ship_general_shield_damage_reduction,
        )
    })
}

pub(crate) fn use_actor(ctx: &mut UseMob<'_>) -> UseResult {
    // Ship.java:1225-1236 handles leads and sail interactions before shields.
    match leash::use_actor(ctx) {
        UseResult::Pass => {}
        result => return result,
    }
    let (Some(api), Some(actor), Some(player)) = (API.get(), ctx.mob, ctx.player) else {
        return UseResult::Pass;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some(uuid) = api.mobs.uuid(actor) else {
        return UseResult::Pass;
    };
    if !LIVE
        .lock()
        .unwrap()
        .get(&actor.id())
        .is_some_and(|live| live.uuid == uuid && live.kind == DRAKKAR && live.wreck.afloat())
        || dockyard::working(ctx.world, actor)
    {
        return UseResult::Pass;
    }
    mount(ctx, api, actor, player)
}

fn mount(
    ctx: &mut UseMob<'_>,
    api: &Interfaces,
    actor: Entity<'_>,
    player: Entity<'_>,
) -> UseResult {
    if ctx.stack.count() == 0 || api.mobs.game_mode(player) == Some(3) {
        return UseResult::Pass;
    }
    let Some(stack) = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Stack>(&bytes).ok())
        .and_then(single_shield)
    else {
        return UseResult::Pass;
    };
    let Some(mut shields) = load(actor) else {
        return UseResult::Fail;
    };
    if shields.slots.len() == CAPACITY {
        return UseResult::Pass;
    }
    // Shieldable.java:148-158 mounts the first vacant slot and consumes one
    // shield in survival. Retain the mounted copy's NBT.
    shields.slots.push(stack);
    if !fastnbt::to_bytes(&shields).is_ok_and(|bytes| actor.set_data(KEY, &bytes)) {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    if let Some(view) = actor.view() {
        let [x, y, z] = view.position;
        api.effects.play_sound(
            ctx.world,
            [x, y + 4., z],
            "minecraft:block.wood.hit",
            SOUND_NEUTRAL,
            15.,
            1.5,
        );
    }
    UseResult::Success
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;

    #[test]
    fn protection_matches_release_configuration() {
        // Shieldable.java:119-137; DrakkarEntity.java:155-156.
        let default = crate::config::Config::default().ship_general_shield_damage_reduction;
        assert!((factor(0, default) - 1.).abs() < 0.00001);
        assert!((factor(6, default) - 0.82).abs() < 0.00001);
        assert!((factor(CAPACITY, default) - 0.7).abs() < 0.00001);
        let configured: crate::config::Config =
            serde_json::from_str(r#"{"shipGeneralShieldDamageReduction":12.5}"#).unwrap();
        assert!((factor(4, configured.ship_general_shield_damage_reduction) - 0.5).abs() < 0.00001);
        assert!((factor(4, -5.) - 1.2).abs() < 0.00001);
        assert!(factor(10, 15.).abs() < 0.00001);
    }

    #[test]
    fn mounting_from_a_stack_preserves_components_on_one_shield() {
        let mut stack = Stack::from([
            (
                "id".into(),
                fastnbt::Value::String("minecraft:shield".into()),
            ),
            ("count".into(), fastnbt::Value::Int(3)),
            (
                "components".into(),
                fastnbt::Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    fastnbt::Value::Int(16),
                )])),
            ),
        ]);
        let mounted = single_shield(stack.clone()).unwrap();
        stack.insert("count".into(), fastnbt::Value::Int(1));
        assert_eq!(mounted, stack);
        assert!(is_shield(&mounted));
    }

    #[test]
    fn saved_shields_preserve_components_and_reject_invalid_slots() {
        // Shieldable.java:47-52,93-114 saves complete stacks per slot.
        let shield = HashMap::from([
            (
                "id".into(),
                fastnbt::Value::String("minecraft:shield".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
            (
                "components".into(),
                fastnbt::Value::Compound(HashMap::from([(
                    "minecraft:damage".into(),
                    fastnbt::Value::Int(17),
                )])),
            ),
        ]);
        let full = Shields {
            slots: vec![shield.clone(); CAPACITY],
        };
        assert_eq!(decode(&fastnbt::to_bytes(&full).unwrap()), Some(full));
        let overfilled = Shields {
            slots: vec![shield.clone(); CAPACITY + 1],
        };
        assert!(decode(&fastnbt::to_bytes(&overfilled).unwrap()).is_none());
        let mut invalid = shield;
        invalid.insert("count".into(), fastnbt::Value::Int(2));
        let malformed = Shields {
            slots: vec![invalid],
        };
        assert!(decode(&fastnbt::to_bytes(&malformed).unwrap()).is_none());
        assert!(decode(b"null").is_none());
    }
}
