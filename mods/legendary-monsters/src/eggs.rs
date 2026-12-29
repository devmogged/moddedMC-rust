//! Legendary Monsters 2.2.4 spawn eggs and companion summoners.
use moddedmc_api::{
    Pos, RegistrationError, Registry, content,
    interaction::{Interaction, UseOnBlock, UseResult},
    items::{Item, Items},
};

use crate::{ENTITIES, MOBS, entity_catalog, release_eggs};

// Leave these unbound until their encounter behavior is available.
const PENDING: [(&str, &str); 8] = [
    (
        "annihilation_pursuer_spawn_egg",
        "Annihilation Pursuer Spawn Egg",
    ),
    ("beheaded_knight_spawn_egg", "Beheaded Knight Spawn Egg"),
    (
        "cloud_golem_spawn_egg",
        "Cumulonimbus, The Cloud Golem Spawn Egg",
    ),
    (
        "overgrown_colossus_spawn_egg",
        "Overgrown Colossus Spawn Egg",
    ),
    ("posessed_paladin_spawn_egg", "Possessed Paladin Spawn Egg"),
    (
        "resurrected_knight_spawn_egg",
        "Resurrected Knight Spawn Egg",
    ),
    ("the_obliterator_spawn_egg", "The Obliterator Spawn Egg"),
    (
        "withered_abomination_spawn_egg",
        "Withered Abomination Spawn Egg",
    ),
];

fn next_position(clicked: Pos, face: u8) -> Option<Pos> {
    let &[dx, dy, dz] = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: clicked.x.checked_add(dx)?,
        y: clicked.y.checked_add(dy)?,
        z: clicked.z.checked_add(dz)?,
    })
}

fn open_column(world: moddedmc_api::content::World<'_>, pos: Pos, height: i32) -> bool {
    (0..height).all(|dy| {
        let Some(y) = pos.y.checked_add(dy) else {
            return false;
        };
        world
            .collision_shape(Pos { y, ..pos })
            .is_some_and(|shape| shape.is_empty())
    })
}

fn guard_egg(context: &mut UseOnBlock<'_>) -> UseResult {
    let Some(egg) = release_eggs::EGGS
        .iter()
        .find(|egg| egg.item.id == context.item)
    else {
        return UseResult::Pass;
    };
    // Configuring the spawner itself does not need room to spawn a mob.
    let mut state = [content::UNLOADED_STATE];
    if context.world.read(&[context.position], &mut state)
        && content::require()
            .ok()
            .and_then(|content| content.describe_state(state[0]))
            .is_some_and(|state| {
                matches!(
                    state.split('[').next(),
                    Some("minecraft:spawner" | "minecraft:trial_spawner")
                )
            })
    {
        return UseResult::Pass;
    }
    let Some([_, height]) = entity_catalog::dimensions(egg.kind) else {
        return UseResult::Fail;
    };
    let height = height.ceil() as i32;
    if open_column(context.world, context.position, height)
        || next_position(context.position, context.face)
            .is_some_and(|next| open_column(context.world, next, height))
    {
        UseResult::Pass
    } else {
        UseResult::Fail
    }
}

fn use_summoner(context: &mut UseOnBlock<'_>) -> UseResult {
    let Some((kind, height)) = crate::companions::summoner(context.item) else {
        return UseResult::Pass;
    };
    if context.stack.count() == 0 {
        return UseResult::Fail;
    }
    let world = context.world;
    let Some(next) = next_position(context.position, context.face) else {
        return UseResult::Fail;
    };
    let pos = if open_column(world, context.position, height) {
        context.position
    } else if open_column(world, next, height) {
        next
    } else {
        return UseResult::Fail;
    };
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    let Some(mobs) = MOBS.get() else {
        return UseResult::Fail;
    };
    let Some(id) = mobs.spawn(world, kind, at) else {
        return UseResult::Fail;
    };
    if let Some(entities) = ENTITIES.get() {
        let owner = context.player.and_then(|player| mobs.uuid(player));
        let initialized = entities.with_entity(world, id, |mob| {
            if owner.is_some_and(|owner| !crate::companions::bind_owner(mob, owner)) {
                mob.discard();
                return false;
            }
            mobs.make_persistent(mob);
            true
        });
        if initialized != Some(true) {
            return UseResult::Fail;
        }
    }
    if let Some(effects) = crate::EFFECTS.get() {
        effects.emit_game_event(
            world,
            "minecraft:entity_place",
            at,
            context.player.map(|player| player.id()),
        );
    }
    context.stack.shrink(1);
    UseResult::Consume
}

pub fn register(
    items: Items,
    interaction: Interaction,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    release_eggs::register_items(registry)?;
    for (id, display_name) in PENDING {
        items.add_item(
            registry,
            &Item {
                id: &format!("legendary_monsters:{id}"),
                display_name,
                carrier: "minecraft:paper",
                model: "minecraft:item/pig_spawn_egg",
            },
        )?;
    }
    interaction.on_pre_use_on_block(registry, guard_egg)?;
    interaction.on_use_on_block(registry, use_summoner)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::release_entities;

    #[test]
    fn active_egg_rules_match_compiled_bindings() -> Result<(), serde_json::Error> {
        let raw = include_str!("../egg-rules.json");
        let rules: BTreeMap<&str, &str> = serde_json::from_str(raw)?;
        let eggs: BTreeMap<_, _> = release_eggs::EGGS
            .iter()
            .map(|egg| (egg.kind, egg.item.carrier))
            .collect();
        assert_eq!(eggs.len(), release_eggs::EGGS.len(), "duplicate egg kind");
        assert_eq!(rules, eggs);
        for egg in release_eggs::EGGS {
            assert!(
                release_entities::SPECIES
                    .iter()
                    .any(|row| row.mob.id == egg.kind),
                "no registered species for {}",
                egg.kind
            );
        }
        Ok(())
    }

    #[test]
    fn active_and_pending_cover_palette() -> Result<(), Box<dyn std::error::Error>> {
        let raw = include_str!("../release-egg-colors.json");
        let palette: serde_json::Value = serde_json::from_str(raw)?;
        let colors = palette["colors"].as_object().ok_or("missing egg colors")?;
        let paletted: BTreeSet<_> = colors.keys().cloned().collect();
        let mut items = BTreeSet::new();
        for egg in release_eggs::EGGS {
            assert!(
                items.insert(egg.item.id.to_owned()),
                "duplicate active egg {}",
                egg.item.id
            );
        }
        for (id, _) in PENDING {
            let id = format!("legendary_monsters:{id}");
            assert!(items.insert(id.clone()), "duplicate/pending egg {id}");
        }
        assert_eq!(items, paletted);
        Ok(())
    }
}
