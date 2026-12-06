//! Spawn eggs registered by AMItemRegistry in the 1.22.9 release.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, WorldExtension},
    interaction::{self, InteractionExtension, UseOnBlock, UseResult},
    items::{self, Item},
    mobs,
};

const EGGS: &[(&str, &str, &str, &str)] = &[
    (
        "alexsmobs:spawn_egg_mimicube",
        super::mimicube::KIND,
        "Mimicube Spawn Egg",
        "minecraft:item/slime_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_centipede",
        super::centipede::KIND,
        "Cave Centipede Spawn Egg",
        "minecraft:item/spider_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_moose",
        super::moose::KIND,
        "Moose Spawn Egg",
        "minecraft:item/cow_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_blobfish",
        super::blobfish::KIND,
        "Blobfish Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_murmur",
        super::murmur::KIND,
        "Murmur Spawn Egg",
        "minecraft:item/husk_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_skreecher",
        super::skreecher::KIND,
        "Skreecher Spawn Egg",
        "minecraft:item/warden_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_triops",
        super::triops::KIND,
        "Triops Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_sugar_glider",
        super::sugar_glider::KIND,
        "Sugar Glider Spawn Egg",
        "minecraft:item/cat_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_skunk",
        super::skunk::KIND,
        "Skunk Spawn Egg",
        "minecraft:item/sheep_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_farseer",
        super::farseer::KIND,
        "Farseer Spawn Egg",
        "minecraft:item/husk_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_caiman",
        super::caiman::KIND,
        "Caiman Spawn Egg",
        "minecraft:item/turtle_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_blue_jay",
        super::blue_jay::KIND,
        "Blue Jay Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_banana_slug",
        super::banana_slug::KIND,
        "Banana Slug Spawn Egg",
        "minecraft:item/pig_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_flying_fish",
        super::flying_fish::KIND,
        "Flying Fish Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_rain_frog",
        super::rain_frog::KIND,
        "Rain Frog Spawn Egg",
        "minecraft:item/frog_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_potoo",
        super::potoo::KIND,
        "Potoo Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_mudskipper",
        super::mudskipper::KIND,
        "Mudskipper Spawn Egg",
        "minecraft:item/frog_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_rhinoceros",
        super::rhinoceros::KIND,
        "Rhinoceros Spawn Egg",
        "minecraft:item/cow_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_skelewag",
        super::skelewag::KIND,
        "Skelewag Spawn Egg",
        "minecraft:item/drowned_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_underminer",
        super::underminer::KIND,
        "Underminer Spawn Egg",
        "minecraft:item/husk_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_devils_hole_pupfish",
        super::devils_hole_pupfish::KIND,
        "Devil's Hole Pupfish Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_catfish",
        super::catfish::KIND,
        "Catfish Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_rocky_roller",
        super::rocky_roller::KIND,
        "Rocky Roller Spawn Egg",
        "minecraft:item/husk_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_gelada_monkey",
        super::gelada_monkey::KIND,
        "Gelada Monkey Spawn Egg",
        "minecraft:item/pig_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_giant_squid",
        super::giant_squid::KIND,
        "Giant Squid Spawn Egg",
        "minecraft:item/squid_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_toucan",
        super::toucan::KIND,
        "Toucan Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_anteater",
        super::anteater::KIND,
        "Anteater Spawn Egg",
        "minecraft:item/pig_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_bunfungus",
        super::bunfungus::KIND,
        "Bunfungus Spawn Egg",
        "minecraft:item/iron_golem_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_comb_jelly",
        super::comb_jelly::KIND,
        "Comb Jelly Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_cosmic_cod",
        super::cosmic_cod::KIND,
        "Cosmic Cod Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_maned_wolf",
        super::maned_wolf::KIND,
        "Maned Wolf Spawn Egg",
        "minecraft:item/wolf_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_bison",
        super::bison::KIND,
        "Bison Spawn Egg",
        "minecraft:item/cow_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_laviathan",
        super::laviathan::KIND,
        "Laviathan Spawn Egg",
        "minecraft:item/strider_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_cosmaw",
        super::cosmaw::KIND,
        "Cosmaw Spawn Egg",
        "minecraft:item/phantom_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_tusklin",
        super::tusklin::KIND,
        "Tusklin Spawn Egg",
        "minecraft:item/pig_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_froststalker",
        super::froststalker::KIND,
        "Froststalker Spawn Egg",
        "minecraft:item/wolf_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_seagull",
        super::seagull::KIND,
        "Seagull Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_cachalot_whale",
        super::cachalot_whale::KIND,
        "Cachalot Whale Spawn Egg",
        "minecraft:item/dolphin_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_enderiophage",
        super::enderiophage::KIND,
        "Enderiophage Spawn Egg",
        "minecraft:item/endermite_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_tiger",
        super::tiger::KIND,
        "Tiger Spawn Egg",
        "minecraft:item/cat_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_bald_eagle",
        super::bald_eagle::KIND,
        "Bald Eagle Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_frilled_shark",
        super::frilled_shark::KIND,
        "Frilled Shark Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_void_worm",
        super::void_worm::KIND,
        "Void Worm Spawn Egg",
        "minecraft:item/phantom_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_tasmanian_devil",
        super::tasmanian_devil::KIND,
        "Tasmanian Devil Spawn Egg",
        "minecraft:item/wolf_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_dropbear",
        super::dropbear::KIND,
        "Dropbear Spawn Egg",
        "minecraft:item/husk_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_terrapin",
        super::terrapin::KIND,
        "Terrapin Spawn Egg",
        "minecraft:item/turtle_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_platypus",
        super::platypus::KIND,
        "Platypus Spawn Egg",
        "minecraft:item/axolotl_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_seal",
        super::seal::KIND,
        "Seal Spawn Egg",
        "minecraft:item/frog_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_stradpole",
        super::stradpole::KIND,
        "Stradpole Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_straddler",
        super::straddler::KIND,
        "Straddler Spawn Egg",
        "minecraft:item/strider_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_warped_mosco",
        super::warped_mosco::KIND,
        "Warped Mosco Spawn Egg",
        "minecraft:item/husk_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_guster",
        super::guster::KIND,
        "Guster Spawn Egg",
        "minecraft:item/husk_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_mantis_shrimp",
        super::mantis_shrimp::KIND,
        "Mantis Shrimp Spawn Egg",
        "minecraft:item/axolotl_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_mungus",
        super::mungus::KIND,
        "Mungus Spawn Egg",
        "minecraft:item/mooshroom_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_alligator_snapping_turtle",
        super::alligator_snapping_turtle::KIND,
        "Alligator Snapping Turtle Spawn Egg",
        "minecraft:item/turtle_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_snow_leopard",
        super::snow_leopard::KIND,
        "Snow Leopard Spawn Egg",
        "minecraft:item/cat_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_shoebill",
        super::shoebill::KIND,
        "Shoebill Spawn Egg",
        "minecraft:item/chicken_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_soul_vulture",
        super::soul_vulture::KIND,
        "Soul Vulture Spawn Egg",
        "minecraft:item/phantom_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_spectre",
        super::spectre::KIND,
        "Spectre Spawn Egg",
        "minecraft:item/phantom_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_elephant",
        "alexsmobs:elephant",
        "Elephant Spawn Egg",
        "minecraft:item/cow_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_gorilla",
        "alexsmobs:gorilla",
        "Gorilla Spawn Egg",
        "minecraft:item/polar_bear_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_kangaroo",
        "alexsmobs:kangaroo",
        "Kangaroo Spawn Egg",
        "minecraft:item/horse_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_emu",
        "alexsmobs:emu",
        "Emu Spawn Egg",
        "minecraft:item/chicken_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_capuchin_monkey",
        "alexsmobs:capuchin_monkey",
        "Capuchin Monkey Spawn Egg",
        "minecraft:item/wolf_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_orca",
        super::pack6a::ORCA,
        "Orca Spawn Egg",
        "minecraft:item/dolphin_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_sunbird",
        super::pack6a::SUNBIRD,
        "Sunbird Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_endergrade",
        super::pack6a::ENDERGRADE,
        "Endergrade Spawn Egg",
        "minecraft:item/pig_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_hammerhead_shark",
        super::pack6a::SHARK,
        "Hammerhead Shark Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_lobster",
        super::pack6a::LOBSTER,
        "Lobster Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_jerboa",
        super::jerboa::JERBOA,
        "Jerboa Spawn Egg",
        "minecraft:item/rabbit_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_gazelle",
        super::GAZELLE,
        "Gazelle Spawn Egg",
        "minecraft:item/sheep_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_roadrunner",
        super::desert::ROADRUNNER,
        "Roadrunner Spawn Egg",
        "minecraft:item/chicken_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_rattlesnake",
        super::desert::RATTLESNAKE,
        "Rattlesnake Spawn Egg",
        "minecraft:item/rabbit_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_crocodile",
        super::pack2::CROCODILE,
        "Crocodile Spawn Egg",
        "minecraft:item/wolf_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_mimic_octopus",
        super::pack2::OCTOPUS,
        "Mimic Octopus Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_grizzly_bear",
        super::pack2::BEAR,
        "Grizzly Bear Spawn Egg",
        "minecraft:item/polar_bear_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_raccoon",
        super::pack2::RACCOON,
        "Raccoon Spawn Egg",
        "minecraft:item/fox_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_crow",
        super::pack2::CROW,
        "Crow Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_hummingbird",
        "alexsmobs:hummingbird",
        "Hummingbird Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_fly",
        "alexsmobs:fly",
        "Fly Spawn Egg",
        "minecraft:item/bat_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_crimson_mosquito",
        "alexsmobs:crimson_mosquito",
        "Crimson Mosquito Spawn Egg",
        "minecraft:item/spider_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_cockroach",
        "alexsmobs:cockroach",
        "Cockroach Spawn Egg",
        "minecraft:item/rabbit_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_leafcutter_ant",
        "alexsmobs:leafcutter_ant",
        "Leafcutter Ant Spawn Egg",
        "minecraft:item/rabbit_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_anaconda",
        super::pack5::ANACONDA,
        "Anaconda Spawn Egg",
        "minecraft:item/ocelot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_komodo_dragon",
        super::pack5::KOMODO,
        "Komodo Dragon Spawn Egg",
        "minecraft:item/wolf_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_warped_toad",
        super::pack5::TOAD,
        "Warped Toad Spawn Egg",
        "minecraft:item/frog_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_tarantula_hawk",
        super::pack5::HAWK,
        "Tarantula Hawk Spawn Egg",
        "minecraft:item/bee_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_bone_serpent",
        super::pack5::SERPENT,
        "Bone Serpent Spawn Egg",
        "minecraft:item/strider_spawn_egg",
    ),
];

fn is_desert_egg(kind: &str) -> bool {
    matches!(
        kind,
        super::GAZELLE | super::desert::ROADRUNNER | super::desert::RATTLESNAKE
    )
}

fn uses_native_spawn_egg(kind: &str) -> bool {
    is_desert_egg(kind)
        || super::pack2::owns(kind)
        || matches!(
            kind,
            super::catfish::KIND
                | super::snow_leopard::KIND
                | super::soul_vulture::KIND
                | super::tiger::KIND
                | super::froststalker::KIND
                | super::centipede::KIND
        )
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
    mobs::require_spawn_eggs()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let items = items::require().map_err(missing)?;
    let native = mobs::require_spawn_eggs().map_err(missing)?;
    for &(id, kind, display_name, model) in EGGS {
        let carrier = if uses_native_spawn_egg(kind) {
            model
                .strip_prefix("minecraft:item/")
                .map(|path| format!("minecraft:{path}"))
                .ok_or(RegistrationError::InvalidDefinition)?
        } else {
            "minecraft:paper".to_owned()
        };
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: &carrier,
                model,
            },
        )?;
        if uses_native_spawn_egg(kind) {
            native.bind(reg, id, kind)?;
        }
    }
    let interaction = interaction::require().map_err(missing)?;
    interaction.on_pre_use_on_block(reg, guard_desert_egg_placement)?;
    interaction.on_use_on_block(reg, use_egg)
}

fn use_egg(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item == super::anthill::PUPA {
        return super::anthill::use_pupa(context);
    }
    if context.item == super::skunk_spray::BOTTLE {
        return super::skunk_spray::bottle_place(context);
    }
    if context.item == super::flutter::POT {
        return super::flutter::empty_pot(context);
    }
    if context.item == super::mudskipper::BUCKET {
        return super::mudskipper::empty_bucket(context);
    }
    if super::catfish::is_bucket(context.item) {
        return super::catfish::empty_bucket(context);
    }
    if context.item == super::cosmic_cod::BUCKET {
        return super::cosmic_cod::empty_bucket(context);
    }
    if context.item == super::enderiophage_rocket::ITEM {
        return super::enderiophage_rocket::use_on_block(context);
    }
    if context.item == super::platypus::BUCKET {
        return super::platypus::empty_bucket(context);
    }
    if context.item == super::terrapin::BUCKET {
        return super::terrapin::empty_bucket(context);
    }
    if context.item == super::straddleboard::ITEM {
        return super::straddleboard::use_on_block(context);
    }
    let Some(&(_, kind, _, _)) = EGGS.iter().find(|egg| egg.0 == context.item) else {
        return UseResult::Pass;
    };
    if uses_native_spawn_egg(kind) {
        return UseResult::Pass;
    }
    if context.stack.count() == 0 {
        return UseResult::Fail;
    }
    let Some(pos) = egg_position(context) else {
        return UseResult::Fail;
    };
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    if mobs::require()
        .ok()
        .and_then(|mobs| mobs.spawn(context.world, kind, at))
        .is_none()
    {
        return UseResult::Fail;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    UseResult::Success
}

fn guard_desert_egg_placement(context: &mut UseOnBlock<'_>) -> UseResult {
    if !EGGS
        .iter()
        .any(|&(id, kind, _, _)| id == context.item && is_desert_egg(kind))
        || egg_position(context).is_some()
    {
        return UseResult::Pass;
    }
    // Native block use skips clearance, but reconfiguring a spawner needs no free space.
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
    UseResult::Fail
}

fn egg_position(context: &UseOnBlock<'_>) -> Option<Pos> {
    let &[dx, dy, dz] = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(context.face))?;
    let clicked = context.position;
    let adjacent = Pos {
        x: clicked.x + dx,
        y: clicked.y + dy,
        z: clicked.z + dz,
    };
    let empty = |pos| {
        context
            .world
            .collision_shape(pos)
            .is_some_and(|shape| shape.is_empty())
    };
    if context.world.collision_shape(clicked)?.is_empty() {
        Some(clicked)
    } else {
        empty(adjacent).then_some(adjacent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desert_eggs_bind_to_the_matching_native_carriers() {
        for (id, kind, model) in [
            (
                "alexsmobs:spawn_egg_gazelle",
                super::super::GAZELLE,
                "minecraft:item/sheep_spawn_egg",
            ),
            (
                "alexsmobs:spawn_egg_roadrunner",
                super::super::desert::ROADRUNNER,
                "minecraft:item/chicken_spawn_egg",
            ),
            (
                "alexsmobs:spawn_egg_rattlesnake",
                super::super::desert::RATTLESNAKE,
                "minecraft:item/rabbit_spawn_egg",
            ),
        ] {
            let egg = EGGS.iter().find(|egg| egg.0 == id).unwrap();
            assert_eq!((egg.1, egg.3), (kind, model));
            assert!(uses_native_spawn_egg(egg.1));
        }
    }

    #[test]
    fn catfish_egg_uses_the_native_spawn_context() {
        assert!(uses_native_spawn_egg(super::super::catfish::KIND));
    }
}
