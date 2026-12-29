//! The released Entity Warper teleports every nearby entity to the user,
//! excluding dropped items and armor stands. It is a rare, ordinary item;
//! there is no projectile, throw arc or damage when used in the main hand.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_PLAYERS,
    entities::Entity,
    interaction::{UseItem, UseResult},
    items::{Item, ItemDefaults},
};

use crate::{EFFECTS, ENTITIES};

pub const ID: &str = "legendary_monsters:entity_warper";
const RADIUS: f64 = 4.0;
const COOLDOWN_TICKS: u32 = 140;
const TELEPORT_SOUND: &str = "minecraft:entity.enderman.teleport";
const PARTICLE: &str = "minecraft:end_rod";
// Hanging entities are source-eligible. Keep invisible native marker/seat
// carriers excluded until ownership can distinguish them from vanilla targets.
const WARP_ENTITY_EXCLUDE: u32 = moddedmc_api::entities::ENTITY_PUSH_IGNORED;
const LORE: [&str; 2] = [
    "§6Special Ability: §7Teleports all entities",
    "§7in 4 block radius to player! §6[RIGHT CLICK TO USE].",
];

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let stack = HashMap::from([
        ("id", Value::String("minecraft:blaze_rod".to_owned())),
        (
            "components",
            Value::Compound(HashMap::from([
                (
                    "minecraft:rarity".to_owned(),
                    Value::String("rare".to_owned()),
                ),
                (
                    "minecraft:lore".to_owned(),
                    Value::List(
                        LORE.iter()
                            .map(|line| Value::String((*line).into()))
                            .collect(),
                    ),
                ),
            ])),
        ),
    ]);
    let nbt = fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: ID,
            display_name: "Entity Warper",
            carrier: "minecraft:blaze_rod",
            model: "legendary_monsters:item/entity_warper",
        },
        &nbt,
    )
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(left, right)| (left - right).powi(2))
        .sum()
}

fn eligible_target(id: i32, except: i32, kind: &str, position: [f64; 3]) -> bool {
    id != except
        && !matches!(
            kind,
            "item" | "minecraft:item" | "armor_stand" | "minecraft:armor_stand"
        )
        && position.iter().all(|coordinate| coordinate.is_finite())
}

/// Candidate list follows the source's AABB radius check. That is a cube,
/// rather than a sphere, then sorting by distance before teleporting.
fn candidates(world: World<'_>, center: [f64; 3], except: i32) -> Vec<i32> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    let low = center.map(|coordinate| coordinate - RADIUS);
    let high = center.map(|coordinate| coordinate + RADIUS);
    let mut candidates: Vec<_> = entities
        .entities_matching(world, low, high, except, WARP_ENTITY_EXCLUDE)
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |entity| {
                let kind = entity.type_id();
                let view = entity.view()?;
                eligible_target(id, except, kind, view.position)
                    .then_some((id, distance_squared(center, view.position)))
            })?
        })
        .collect();
    candidates.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    candidates.into_iter().map(|(id, _)| id).collect()
}

fn teleport_target(entity: Entity<'_>, world: World<'_>, destination: [f64; 3]) -> bool {
    if let Some(player) = entity.as_player() {
        if let Some(dimension) = world.dimension_id() {
            return player.teleport(
                dimension,
                destination[0],
                destination[1],
                destination[2],
                None,
            );
        }
        false
    } else {
        entity.set_position(destination);
        entity.reset_fall_distance();
        true
    }
}

pub fn on_use(context: &mut UseItem<'_>) -> UseResult {
    if context.item != ID {
        return UseResult::Pass;
    }
    let Some(actor) = context.player else {
        return UseResult::Fail;
    };
    let Some(position) = actor.view().map(|view| view.position) else {
        return UseResult::Fail;
    };
    let Some(entities) = ENTITIES.get() else {
        return UseResult::Fail;
    };
    let targets = candidates(context.world, position, actor.id());
    for id in &targets {
        // Source attempts every eligible entity, including players. An
        // inaccessible target has no material consequence for the others.
        entities.with_entity(context.world, *id, |entity| {
            teleport_target(entity, context.world, position);
        });
        if let Some(effects) = EFFECTS.get() {
            effects.particles(context.world, PARTICLE, position, [2.0, 3.0, 3.0], 1.0, 10);
            effects.play_sound(
                context.world,
                position,
                TELEPORT_SOUND,
                SOUND_PLAYERS,
                1.0,
                1.0,
            );
        }
    }
    if !targets.is_empty() {
        context.cooldown(COOLDOWN_TICKS);
    }
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::entities::{ENTITY_HANGING, ENTITY_PUSH_IGNORED};

    #[test]
    fn warper_query_admits_hanging_but_preserves_internal_carrier_exclusion() {
        assert_eq!(WARP_ENTITY_EXCLUDE, ENTITY_PUSH_IGNORED);
        assert_eq!(WARP_ENTITY_EXCLUDE & ENTITY_HANGING, 0);
        assert_ne!(WARP_ENTITY_EXCLUDE & ENTITY_PUSH_IGNORED, 0);
        for kind in [
            "painting",
            "minecraft:painting",
            "item_frame",
            "minecraft:item_frame",
            "glow_item_frame",
            "minecraft:glow_item_frame",
            "minecraft:cow",
            "minecraft:player",
        ] {
            assert!(eligible_target(2, 1, kind, [0.0; 3]));
        }
    }

    #[test]
    fn warper_postfilter_still_excludes_user_items_stands_and_nonfinite_positions() {
        for kind in [
            "item",
            "minecraft:item",
            "armor_stand",
            "minecraft:armor_stand",
        ] {
            assert!(!eligible_target(2, 1, kind, [0.0; 3]));
        }
        assert!(!eligible_target(1, 1, "minecraft:player", [0.0; 3]));
        assert!(!eligible_target(
            2,
            1,
            "minecraft:item_frame",
            [0.0, f64::NAN, 0.0]
        ));
        assert!(!eligible_target(
            2,
            1,
            "minecraft:painting",
            [0.0, 0.0, f64::INFINITY]
        ));
    }
}
