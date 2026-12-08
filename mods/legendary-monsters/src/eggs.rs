//! Spawn egg registrations from Legendary Monsters 2.2.4.
//! Registered native species keep their original 2.2.4 item IDs.
//! The Spike Bug egg has epic rarity. The other eggs are ordinary stack-64
//! SpawnEggItem registrations in the pinned NeoForge JAR.
//! Flameborn Guard's source tint pair (0x161616 / 4354919) is retained in the
//! release audit; the current Item ABI cannot apply custom spawn-egg colors.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    interaction::{Interaction, UseOnBlock, UseResult},
    items::{Item, ItemDefaults, Items},
};

use crate::{ENTITIES, MOBS, encounters, wilds};

struct Egg {
    id: &'static str,
    label: &'static str,
    carrier: &'static str,
    kind: &'static str,
    height: i32,
    epic: bool,
}

const EGGS: [Egg; 23] = [
    Egg {
        id: "chorusling_spawn_egg",
        label: "Chorusling Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: wilds::CHORUSLING,
        height: 3,
        epic: false,
    },
    Egg {
        id: "endersent_spawn_egg",
        label: "Chorusent Spawn Egg",
        carrier: "minecraft:enderman_spawn_egg",
        kind: crate::endersent::ID,
        height: 6,
        epic: false,
    },
    Egg {
        id: "lava_eater_spawn_egg",
        label: "Lava Eater Spawn Egg",
        carrier: "minecraft:iron_golem_spawn_egg",
        kind: crate::lava_eater::ID,
        height: 2,
        epic: false,
    },
    Egg {
        id: "frostbitten_golem_spawn_egg",
        label: "Frostbitten Golem Spawn Egg",
        carrier: "minecraft:iron_golem_spawn_egg",
        kind: crate::frostbitten_golem::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "shulker_mimic_spawn_egg",
        label: "Shulker Mimic Spawn Egg",
        carrier: "minecraft:iron_golem_spawn_egg",
        kind: crate::shulker_mimic::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "ancient_guardian_spawn_egg",
        label: "Ancient Guardian Spawn Egg",
        carrier: "minecraft:iron_golem_spawn_egg",
        kind: crate::ancient_guardian::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "skeletosaurus_spawn_egg",
        label: "Skeletosaurus Spawn Egg",
        carrier: "minecraft:ravager_spawn_egg",
        kind: crate::skeletosaurus::ID,
        height: 4,
        epic: false,
    },
    Egg {
        id: "hovering_hurricane_spawn_egg",
        label: "Hovering Hurricane Spawn Egg",
        carrier: "minecraft:breeze_spawn_egg",
        kind: crate::hovering_hurricane::ID,
        height: 2,
        epic: false,
    },
    Egg {
        id: "stratling_spawn_egg",
        label: "Stratling Spawn Egg",
        carrier: "minecraft:breeze_spawn_egg",
        kind: crate::stratling::ID,
        height: 2,
        epic: false,
    },
    Egg {
        id: "ambusher_spawn_egg",
        label: "Ambusher Spawn Egg",
        carrier: "minecraft:spider_spawn_egg",
        kind: encounters::AMBUSHER,
        height: 2,
        epic: false,
    },
    Egg {
        id: "spike_bug_spawn_egg",
        label: "Spike Bug Spawn Egg",
        carrier: "minecraft:silverfish_spawn_egg",
        kind: encounters::SPIKY_BUG,
        height: 1,
        epic: true,
    },
    Egg {
        id: "bomber_spawn_egg",
        label: "Bomber Spawn Egg",
        carrier: "minecraft:creeper_spawn_egg",
        kind: wilds::BOMBER,
        height: 1,
        epic: false,
    },
    Egg {
        id: "wandering_eye_spawn_egg",
        label: "Wandering Eye Spawn Egg",
        carrier: "minecraft:blaze_spawn_egg",
        kind: crate::wandering_eye::ID,
        height: 2,
        epic: false,
    },
    Egg {
        id: "warped_fungussus_spawn_egg",
        label: "Warped Fungussus Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: crate::warped_fungussus::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "fractured_spawn_egg",
        label: "Fractured Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: crate::fractured::ID,
        height: 2,
        epic: false,
    },
    Egg {
        id: "flameborn_warrior_spawn_egg",
        label: "Flameborn Warrior Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: crate::flameborn_warrior::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "fractured_apostle_spawn_egg",
        label: "Fractured Apostle Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: crate::fractured_apostle::ID,
        height: 2,
        epic: false,
    },
    Egg {
        id: "dune_sentinel_spawn_egg",
        label: "Dune Sentinel Spawn Egg",
        carrier: "minecraft:iron_golem_spawn_egg",
        kind: crate::dune_sentinel::ID,
        height: 4,
        epic: false,
    },
    Egg {
        id: "haunted_guard_spawn_egg",
        label: "Haunted Guard Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: crate::haunted_guard::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "haunted_knight_spawn_egg",
        label: "Haunted Knight Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: crate::haunted_knight::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "flameborn_guard_spawn_egg",
        label: "Flameborn Guard Spawn Egg",
        carrier: "minecraft:wither_skeleton_spawn_egg",
        kind: crate::flameborn_guard::ID,
        height: 3,
        epic: false,
    },
    Egg {
        id: "skeloraptor_spawn_egg",
        label: "Skeloraptor Spawn Egg",
        carrier: "minecraft:wolf_spawn_egg",
        kind: crate::companions::SKELORAPTOR,
        height: 3,
        epic: false,
    },
    Egg {
        id: "mossy_golem_spawn_egg",
        label: "Mossy Golem Spawn Egg",
        carrier: "minecraft:paper",
        kind: crate::companions::MOSSY_GOLEM,
        height: 2,
        epic: false,
    },
];

// Released eggs whose mob registrations are still pending.
const PENDING: [(&str, &str); 9] = [
    (
        "annihilation_pursuer_spawn_egg",
        "Annihilation Pursuer Spawn Egg",
    ),
    ("beheaded_knight_spawn_egg", "Beheaded Knight Spawn Egg"),
    (
        "cloud_golem_spawn_egg",
        "Cumulonimbus, The Cloud Golem Spawn Egg",
    ),
    ("flame_drifter_spawn_egg", "Flame Drifter Spawn Egg"),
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

fn egg(item: &str) -> Option<&'static Egg> {
    let name = item.strip_prefix("legendary_monsters:")?;
    EGGS.iter().find(|egg| egg.id == name)
}

fn epic_egg_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&HashMap::from([
        (
            "id".to_owned(),
            Value::String("minecraft:silverfish_spawn_egg".to_owned()),
        ),
        (
            "components".to_owned(),
            Value::Compound(HashMap::from([(
                "minecraft:rarity".to_owned(),
                Value::String("epic".to_owned()),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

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

fn use_egg(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item == crate::terrain_attacks::DINOSAUR_BONE_CLUB {
        return crate::terrain_attacks::use_club(context);
    }
    let summoned = crate::companions::summoner(context.item);
    let Some((kind, height)) =
        summoned.or_else(|| egg(context.item).map(|egg| (egg.kind, egg.height)))
    else {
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
    // Vanilla spawn eggs mark the spawned mob as persistent. This also
    // prevents it from vanishing before its saved native state is initialized.
    if let Some(entities) = ENTITIES.get() {
        let owner = summoned
            .and(context.player)
            .and_then(|player| mobs.uuid(player));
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
    if summoned.is_some() {
        if let Some(effects) = crate::EFFECTS.get() {
            effects.emit_game_event(
                world,
                "minecraft:entity_place",
                at,
                context.player.map(|player| player.id()),
            );
        }
        context.stack.shrink(1);
        return UseResult::Consume;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    UseResult::Success
}

pub fn register(
    items: Items,
    defaults: ItemDefaults,
    interaction: Interaction,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let epic = epic_egg_defaults()?;
    for egg in EGGS {
        let item = Item {
            id: &format!("legendary_monsters:{}", egg.id),
            display_name: egg.label,
            carrier: egg.carrier,
            model: &format!("legendary_monsters:item/{}", egg.id),
        };
        if egg.epic {
            defaults.add_item(registry, &item, &epic)?;
        } else {
            items.add_item(registry, &item)?;
        }
    }
    for (id, display_name) in PENDING {
        items.add_item(
            registry,
            &Item {
                id: &format!("legendary_monsters:{id}"),
                display_name,
                carrier: "minecraft:paper",
                model: &format!("legendary_monsters:item/{id}"),
            },
        )?;
    }
    interaction.on_use_on_block(registry, use_egg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encounter_eggs_resolve_to_correct_native_species() {
        for (id, kind) in [
            ("chorusling_spawn_egg", wilds::CHORUSLING),
            ("endersent_spawn_egg", crate::endersent::ID),
            ("lava_eater_spawn_egg", crate::lava_eater::ID),
            ("frostbitten_golem_spawn_egg", crate::frostbitten_golem::ID),
            ("shulker_mimic_spawn_egg", crate::shulker_mimic::ID),
            ("ancient_guardian_spawn_egg", crate::ancient_guardian::ID),
            ("ambusher_spawn_egg", encounters::AMBUSHER),
            ("spike_bug_spawn_egg", encounters::SPIKY_BUG),
            ("bomber_spawn_egg", wilds::BOMBER),
            ("wandering_eye_spawn_egg", crate::wandering_eye::ID),
            ("warped_fungussus_spawn_egg", crate::warped_fungussus::ID),
            ("fractured_spawn_egg", crate::fractured::ID),
            ("flameborn_warrior_spawn_egg", crate::flameborn_warrior::ID),
            ("fractured_apostle_spawn_egg", crate::fractured_apostle::ID),
            ("dune_sentinel_spawn_egg", crate::dune_sentinel::ID),
            ("haunted_guard_spawn_egg", crate::haunted_guard::ID),
            ("haunted_knight_spawn_egg", crate::haunted_knight::ID),
            ("flameborn_guard_spawn_egg", crate::flameborn_guard::ID),
        ] {
            assert_eq!(
                egg(&format!("legendary_monsters:{id}")).map(|e| e.kind),
                Some(kind)
            );
        }
        assert!(egg("legendary_monsters:the_obliterator_spawn_egg").is_none());
        assert!(egg("minecraft:creeper_spawn_egg").is_none());
        assert!(egg("legendary_monsters:spiky_bug_spawn_egg").is_none());
    }

    #[test]
    fn spawn_egg_never_overflows_world_coordinates_or_spawns_in_wrong_face() {
        assert_eq!(
            next_position(Pos { x: 1, y: 2, z: 3 }, 1),
            Some(Pos { x: 1, y: 3, z: 3 })
        );
        assert_eq!(
            next_position(Pos { x: 1, y: 2, z: 3 }, 0),
            Some(Pos { x: 1, y: 1, z: 3 })
        );
        assert!(next_position(Pos { x: 1, y: 2, z: 3 }, 6).is_none());
        assert!(
            next_position(
                Pos {
                    x: i32::MAX,
                    y: 2,
                    z: 3
                },
                5
            )
            .is_none()
        );
    }

    #[test]
    fn spike_bug_egg_is_the_only_epic_source_egg() {
        assert_eq!(
            EGGS.iter()
                .filter(|egg| egg.epic)
                .map(|egg| egg.id)
                .collect::<Vec<_>>(),
            ["spike_bug_spawn_egg"]
        );
        let decoded: HashMap<String, Value> =
            fastnbt::from_bytes(&epic_egg_defaults().unwrap()).unwrap();
        assert_eq!(
            decoded.get("id"),
            Some(&Value::String("minecraft:silverfish_spawn_egg".into()))
        );
        let Some(Value::Compound(components)) = decoded.get("components") else {
            panic!("components")
        };
        assert_eq!(
            components.get("minecraft:rarity"),
            Some(&Value::String("epic".into()))
        );
    }
}
