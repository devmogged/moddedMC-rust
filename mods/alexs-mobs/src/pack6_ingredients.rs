//! Plain Item(new Item.Properties()) entries owned by pack 6.
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

// Names are the released en_us translations. Models are vanilla placeholders
// until the original assets can be imported locally.
const INGREDIENTS: &[(&str, &str, &str)] = &[
    (
        "alexsmobs:straddlite",
        "Straddlite",
        "minecraft:item/nether_brick",
    ),
    (
        "alexsmobs:shark_tooth",
        "Shark Tooth",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:centipede_leg",
        "Cave Centipede Leg",
        "minecraft:item/stick",
    ),
    (
        "alexsmobs:moose_antler",
        "Moose Antler",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:mimicream",
        "Mimicream",
        "minecraft:item/magma_cream",
    ),
    (
        "alexsmobs:soul_heart",
        "Soul Heart",
        "minecraft:item/ghast_tear",
    ),
    (
        "alexsmobs:spiked_scute",
        "Spiked Scute",
        "minecraft:item/turtle_scute",
    ),
    (
        "alexsmobs:guster_eye",
        "Guster Eye",
        "minecraft:item/ender_eye",
    ),
    (
        "alexsmobs:warped_muscle",
        "Warped Muscle",
        "minecraft:item/warped_fungus",
    ),
    (
        "alexsmobs:hemolymph_sac",
        "Hemolymph Sac",
        "minecraft:item/slime_ball",
    ),
    (
        "alexsmobs:dropbear_claw",
        "Dropbear Claw",
        "minecraft:item/rabbit_foot",
    ),
    (
        "alexsmobs:cachalot_whale_tooth",
        "Cachalot Whale Tooth",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:falconry_hood",
        "Falconry Hood",
        "minecraft:item/leather_helmet",
    ),
    (
        "alexsmobs:void_worm_mandible",
        "Void Worm Mandible",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:serrated_shark_tooth",
        "Serrated Shark Tooth",
        "minecraft:item/flint",
    ),
    (
        "alexsmobs:froststalker_horn",
        "Froststalker Horn",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:rocky_shell",
        "Rocky Shell",
        "minecraft:item/turtle_scute",
    ),
    (
        "alexsmobs:mungal_spores",
        "Mungal Spores",
        "minecraft:item/red_mushroom",
    ),
    ("alexsmobs:bison_fur", "Bison Fur", "minecraft:item/leather"),
    (
        "alexsmobs:lost_tentacle",
        "Lost Tentacle",
        "minecraft:item/ink_sac",
    ),
    ("alexsmobs:fish_bones", "Fish Bones", "minecraft:item/bone"),
    (
        "alexsmobs:skreecher_soul",
        "Skreecher Soul",
        "minecraft:item/ghast_tear",
    ),
    (
        "alexsmobs:elastic_tendon",
        "Elastic Tendon",
        "minecraft:item/string",
    ),
    (
        "alexsmobs:banana_slug_slime",
        "Banana Slug Slime",
        "minecraft:item/slime_ball",
    ),
];

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, model) in INGREDIENTS {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    Ok(())
}
