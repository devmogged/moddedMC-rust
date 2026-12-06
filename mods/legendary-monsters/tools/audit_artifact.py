#!/usr/bin/env python3
"""Validate the local source-derived port against the official release JAR.

No original source files or copyrighted asset bytes are copied into git.
Usage: py -3 tools/audit_artifact.py --jar N:/.../legendary_monsters-2.2.4.jar
Optionally pass --decompiled D:/mc-ref/.../item/ModItems.java to verify constructors.
"""
import argparse
import hashlib
import json
import re
from pathlib import Path
from zipfile import ZipFile

PINNED_SHA256 = "5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136"
NAMESPACE = "legendary_monsters"
MOD = Path(__file__).resolve().parents[1]
REGISTRATION_PATTERN = re.compile(
    r'\(\s*"([a-z0-9_]+)"\s*,\s*"([^"]+)"\s*,\s*"minecraft:([^"]+)"\s*,?\s*\)'
)


def verify(jar_path: Path, java_path: Path | None) -> None:
    raw = jar_path.read_bytes()
    digest = hashlib.sha256(raw).hexdigest()
    assert digest == PINNED_SHA256, (
        "Wrong original release: expected SHA-256 " + PINNED_SHA256 + " but got " + digest
    )
    source = (MOD / "src/lib.rs").read_text(encoding="utf-8")
    initial_materials = source.split("impl Mod for LegendaryMonsters", 1)[0]
    registrations = REGISTRATION_PATTERN.findall(initial_materials)
    assert len(registrations) == 29, f"expected 29 selected items; got {len(registrations)}"
    flavor = (MOD / "src/flavor.rs").read_text(encoding="utf-8")
    flavored = re.findall(
        r'FlavorItem\s*\{\s*id:\s*"([a-z0-9_]+)",\s*name:\s*"[^"]+",\s*'
        r'carrier:\s*"minecraft:([a-z0-9_]+)",\s*lore:\s*"([^"]+)"',
        flavor,
    )
    assert {name: carrier for name, carrier, _ in flavored} == {
        "ancient_sandstone_shard": "brick",
        "corrupted_soul": "ghast_tear",
        "somber_key_ring": "iron_nugget",
        "somber_key_blade": "iron_ingot",
    }, "source custom tooltip items missing or changed"
    assert [line for _, _, line in flavored] == [
        "§7Obtainable by killing Bombers in the desert, at night",
        "I am.. free.. I'll face the final battle once again",
        "Combine with another key part to create Somber Key",
        "Combine with another key part to create Somber Key",
    ], "source tooltip content differs from English original"
    equipment = (MOD / "src/equipment.rs").read_text(encoding="utf-8")
    equipment_names = re.findall(r'register_item\(\s*defaults,\s*registry,\s*"([a-z0-9_]+)"', equipment)
    assert set(equipment_names) == {
        "void_sword", "knights_sword", "somber_key", "anchor_handle", "annihilator_upgrade_smithing_template",
        "annihilator_helmet", "annihilator_chestplate", "annihilator_leggings", "annihilator_boots",
        "atmospheric_boots", "blastproof_helmet",
        "shulker_helmet", "chorus_mask", "mossy_chestplate", "withered_ribcage",
        "enderitium_sword", "enderitium_pickaxe", "enderitium_axe",
        "enderitium_shovel", "enderitium_hoe", "enderitium_upgrade_smithing_template"
    }
    blade = (MOD / "src/chorus_blade.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:chorus_blade"' in blade
    assert 'const ATTEMPTS: u64 = 10;' in blade and 'const COOLDOWN: u32 = 60;' in blade
    assert 'const TELEPORT_SOUND: &str = "minecraft:entity.enderman.teleport"' in blade
    assert 'minecraft:lore' in blade and "§6Special Ability: §7 Teleports player to random location nearby." in blade
    assert "(unit(seed) - 0.5) * RANGE" in blade and "(unit(mix(seed)) - 0.5) * RANGE" in blade
    warper = (MOD / "src/warper.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:entity_warper"' in warper
    assert 'const RADIUS: f64 = 4.0;' in warper and 'const COOLDOWN_TICKS: u32 = 140;' in warper
    assert '"minecraft:item"' in warper and '"minecraft:armor_stand"' in warper
    assert '"minecraft:end_rod"' in warper and '"minecraft:entity.enderman.teleport"' in warper
    assert "§6Special Ability: §7Teleports all entities" in warper
    bottle = (MOD / "src/annihilation_bottle.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:bottle_of_annihilation"' in bottle
    assert 'const CARRIER: &str = "minecraft:splash_potion"' in bottle
    assert '"minecraft:max_stack_size".to_owned()' in bottle and 'Value::Int(64)' in bottle
    assert '"minecraft:rarity".to_owned()' in bottle and 'Value::String("rare".to_owned())' in bottle
    eye = (MOD / "src/wandering_eye.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:wandering_eye"' in eye
    for source_constant in [
        'const ATTACK_TICKS: u8 = 55;', 'const DASH_TICK: u8 = 19;',
        'const HIT_TICK: u8 = 22;', 'const CLEAVE_DAMAGE: f32 = 12.0;',
        'const FALL_TELEPORT_DISTANCE: f32 = 10.0;',
    ]:
        assert source_constant in eye, f"Wandering Eye source combat schedule mismatch: {source_constant}"
    fungus = (MOD / "src/warped_fungussus.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:warped_fungussus"' in fungus
    for exact in [
        'const FIRST_DELAY: u8 = 15;', 'const REPEAT_DELAY: u8 = 30;',
        'const TELEPORT_ATTEMPTS: u64 = 10;', 'const HIT_DAMAGE: f32 = 7.0;',
        'const SCRIPTED_HIT_DISTANCE: f64 = 18.0;',
    ]:
        assert exact in fungus, f"Warped Fungussus source melee timing mismatch: {exact}"
    assert '( "minecraft:fall"' not in fungus or 'minecraft:lava' in fungus
    fractured = (MOD / "src/fractured.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:fractured"' in fractured
    for exact in [
        'const ATTACK_DURATION: u8 = 35;',
        'const DASH_FRAME: u8 = 5;',
        'const IMPACT_FRAME: u8 = 11;',
        'const SWEEP_RADIUS: f64 = 1.75;',
        'const HIT_DAMAGE: f32 = 15.0;',
        'const SOURCE_SHIELD_DISABLE: u32 = 30;',
    ]:
        assert exact in fractured, f"Fractured source combat data differ: {exact}"
    warrior = (MOD / "src/flameborn_warrior.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:flameborn_warrior"' in warrior
    for exact in [
        'const SINGLE_DURATION: u8 = 49;',
        'const DOUBLE_DURATION: u8 = 62;',
        'const FIRST_DASH: u8 = 13;',
        'const FIRST_SWEEP: u8 = 16;',
        'const SECOND_DASH: u8 = 31;',
        'const SECOND_SWEEP: u8 = 34;',
        'const DAMAGE: f32 = 12.0;',
    ]:
        assert exact in warrior, f"Flameborn Warrior source attacks differ: {exact}"
    apostle = (MOD / "src/fractured_apostle.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:fractured_apostle"' in apostle
    for exact in [
        'const MELEE_DURATION: u8 = 38;',
        'const SPELL_DURATION: u8 = 40;',
        'const MELEE_DASH_FRAME: u8 = 10;',
        'const MELEE_HIT_FRAME: u8 = 13;',
        'const SPELL_RELEASE_FRAME: u8 = 18;',
        'const SWEEP_DAMAGE: f32 = 14.0;',
        'const SOURCE_SHIELD_DISABLE: u32 = 30;',
    ]:
        assert exact in apostle, f"Fractured Apostle attack mismatch: {exact}"
    dune = (MOD / "src/dune_sentinel.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:dune_sentinel"' in dune
    for exact in [
        'const MELEE_START: u8 = 9;',
        'const MELEE_RECOVERY: u8 = 18;',
        'const RANGED_COOLDOWN: u8 = 40;',
        'const SLAM_WIDTH: f64 = 4.0;',
        'const SLAM_HEIGHT: f64 = 3.0;',
        'const SLAM_DAMAGE: f32 = 16.0;',
    ]:
        assert exact in dune, f"Dune Sentinel pinned melee schedule mismatch: {exact}"
    guard = (MOD / "src/haunted_guard.rs").read_text(encoding="utf-8")
    assert 'pub const ID: &str = "legendary_monsters:haunted_guard"' in guard
    for exact in [
        'const STRAIGHT_DURATION: u8 = 53;',
        'const COMBO_DURATION: u8 = 90;',
        'const STRAIGHT_SNAPSHOT: u8 = 13;',
        'const STRAIGHT_DASH: u8 = 17;',
        'const STRAIGHT_HIT: u8 = 20;',
        'const COMBO_FIRST_DASH: u8 = 21;',
        'const COMBO_FIRST_HIT: u8 = 24;',
        'const COMBO_SECOND_DASH: u8 = 49;',
        'const COMBO_SECOND_HIT: u8 = 52;',
        'const ATTACK_DAMAGE: f32 = 14.0;',
    ]:
        assert exact in guard, f"Haunted Guard source combo drift: {exact}"
    wilds = (MOD / "src/wilds.rs").read_text(encoding="utf-8")
    assert 'id: "legendary_monsters:infected_chorus_fruit"' in wilds
    assert 'carrier: "minecraft:paper"' in wilds, "consumable must avoid vanilla chorus-fruit teleport"
    eggs_code = (MOD / "src/eggs.rs").read_text(encoding="utf-8")
    eggs_definition = eggs_code.split("const EGGS:", 1)[1].split("\n];", 1)[0]
    eggs = re.findall(
        r'Egg\s*\{\s*id:\s*"([a-z0-9_]+)",\s*label:\s*"[^"]+",\s*'
        r'carrier:\s*"minecraft:([a-z0-9_]+)",\s*kind:\s*([^,]+),\s*'
        r'height:\s*(\d+),\s*epic:\s*(true|false)',
        eggs_definition,
    )
    assert {name: (carrier, kind.strip(), height, epic) for name, carrier, kind, height, epic in eggs} == {
        "chorusling_spawn_egg": ("wither_skeleton_spawn_egg", "wilds::CHORUSLING", "3", "false"),
        "ambusher_spawn_egg": ("spider_spawn_egg", "encounters::AMBUSHER", "2", "false"),
        "spike_bug_spawn_egg": ("silverfish_spawn_egg", "encounters::SPIKY_BUG", "1", "true"),
        "bomber_spawn_egg": ("creeper_spawn_egg", "wilds::BOMBER", "1", "false"),
        "wandering_eye_spawn_egg": ("blaze_spawn_egg", "crate::wandering_eye::ID", "2", "false"),
        "warped_fungussus_spawn_egg": ("wither_skeleton_spawn_egg", "crate::warped_fungussus::ID", "3", "false"),
        "fractured_spawn_egg": ("wither_skeleton_spawn_egg", "crate::fractured::ID", "2", "false"),
        "flameborn_warrior_spawn_egg": ("wither_skeleton_spawn_egg", "crate::flameborn_warrior::ID", "3", "false"),
        "fractured_apostle_spawn_egg": ("wither_skeleton_spawn_egg", "crate::fractured_apostle::ID", "2", "false"),
        "dune_sentinel_spawn_egg": ("iron_golem_spawn_egg", "crate::dune_sentinel::ID", "4", "false"),
        "haunted_guard_spawn_egg": ("wither_skeleton_spawn_egg", "crate::haunted_guard::ID", "3", "false"),
        "haunted_knight_spawn_egg": ("wither_skeleton_spawn_egg", "crate::haunted_knight::ID", "3", "false"),
        "flameborn_guard_spawn_egg": ("wither_skeleton_spawn_egg", "crate::flameborn_guard::ID", "3", "false"),
    }, "source egg species/carriers/rarity/height mismatch"
    discs_code = (MOD / "src/discs.rs").read_text(encoding="utf-8")
    discs = re.findall(
        r'Disc\s*\{\s*item:\s*"([a-z0-9_]+)",\s*sound:\s*"([a-z0-9_]+)",'
        r'\s*seconds:\s*([0-9.]+),\s*description:\s*"([^"]+)"',
        discs_code,
    )
    assert {name: (sound, float(seconds), description) for name, sound, seconds, description in discs} == {
        "music_disc_advance": ("cloud_golem_music", 176.0, f"item.{NAMESPACE}.music_disc_advance.desc"),
        "music_disc_obliterator": ("obliterator_mono", 105.0, f"item.{NAMESPACE}.music_disc_obliterator.desc"),
        "music_disc_possessed_paladin": ("possessed_paladin_mono", 121.0, f"item.{NAMESPACE}.music_disc_possessed_paladin.desc"),
    }, "music disc IDs, source sounds, lengths or translation keys differ"
    names = (
        [part[0] for part in registrations] + [part[0] for part in flavored]
        + ["infected_chorus_fruit"] + [egg[0] for egg in eggs]
        + equipment_names + [disc[0] for disc in discs]
        + ["chorus_blade", "entity_warper", "bottle_of_annihilation"]
    )
    alloy_blocks = ["enderitium_block", "enderitium_ore"]
    dripstone_blocks = [
        "ancient_dripstone_block", "ancient_dripstone_bricks",
        "ancient_dripstone_tiles", "chiseled_ancient_dripstone_bricks",
    ]
    decorative_blocks = [
        "ancient_dripstone_brick_pillar", "cloud_block", "cloud_bricks",
        "enderstone_bricks", "chiseled_enderstone_bricks", "enderstone_pillar",
        "chiseled_enderstone_pillar", "enderstone", "cobbled_enderstone",
        "smooth_enderstone", "annihilation_lantern", "polished_diorite_pillar",
        "chiseled_diorite", "indestructible_block", "somber_trapdoor",
    ]
    no_source_loot = {"ancient_dripstone_brick_pillar", "cloud_block", "cloud_bricks", "indestructible_block", "somber_trapdoor"}
    slab_bases = {
        "ancient_dripstone_brick": "ancient_dripstone_bricks",
        "ancient_dripstone_tile": "ancient_dripstone_tiles",
        "enderstone_brick": "enderstone_bricks",
        "enderstone": "enderstone",
        "cobbled_enderstone": "cobbled_enderstone",
        "smooth_enderstone": "smooth_enderstone",
    }
    block_names = alloy_blocks + dripstone_blocks + decorative_blocks + [
        base + "_" + kind for base in slab_bases for kind in ("slab", "stairs", "wall")
    ] + ["soul_candle"]
    assert len(set(names)) == len(names), "duplicate Rust item IDs"
    assert all(carrier for _, _, carrier in registrations)
    with ZipFile(jar_path) as original:
        archive = set(original.namelist())
        models = [
            f"assets/{NAMESPACE}/models/item/{name}.json"
            for name in names + block_names
        ]
        assert set(models) <= archive, "original model reference missing: " + str(set(models) - archive)
        for name in block_names:
            if name == "soul_candle":
                variants = json.loads(original.read(f"assets/{NAMESPACE}/blockstates/{name}.json"))["variants"]
                assert variants == {
                    f"candles={count},lit={lit}": {"model": f"{NAMESPACE}:block/{name}_{count}"}
                    for count in range(1, 5) for lit in ("false", "true")
                }
                for count in range(1, 5):
                    assert f"assets/{NAMESPACE}/models/block/{name}_{count}.json" in archive
                continue
            model = name + "_post" if name.endswith("_wall") else name
            assert f"assets/{NAMESPACE}/models/block/{model}.json" in archive
        for name in ("polished_diorite_pillar", "chiseled_enderstone_pillar", "enderstone_pillar"):
            path = f"assets/{NAMESPACE}/blockstates/{name}.json"
            assert json.loads(original.read(path))["variants"] == {
                "axis=x": {"model": f"{NAMESPACE}:block/{name}", "x": 90, "y": 90},
                "axis=y": {"model": f"{NAMESPACE}:block/{name}"},
                "axis=z": {"model": f"{NAMESPACE}:block/{name}_horizontal", "x": 90},
            }
            assert f"assets/{NAMESPACE}/models/block/{name}_horizontal.json" in archive
        for base, double in slab_bases.items():
            name = base + "_slab"
            variants = json.loads(original.read(f"assets/{NAMESPACE}/blockstates/{name}.json"))["variants"]
            assert variants == {
                "type=bottom": {"model": f"{NAMESPACE}:block/{name}"},
                "type=top": {"model": f"{NAMESPACE}:block/{name}_top"},
                "type=double": {"model": f"{NAMESPACE}:block/{double}"},
            }
            assert f"assets/{NAMESPACE}/models/block/{name}_top.json" in archive
            stairs = json.loads(original.read(f"assets/{NAMESPACE}/blockstates/{base}_stairs.json"))["variants"]
            assert len(stairs) == 40
            for facing, y in (("north", 270), ("east", 0), ("south", 90), ("west", 180)):
                for half, x in (("bottom", 0), ("top", 180)):
                    for shape, suffix, left in (
                        ("straight", "", False), ("inner_left", "_inner", True),
                        ("inner_right", "_inner", False), ("outer_left", "_outer", True),
                        ("outer_right", "_outer", False),
                    ):
                        variant = stairs[f"facing={facing},half={half},shape={shape}"]
                        assert variant["model"] == f"{NAMESPACE}:block/{base}_stairs{suffix}"
                        assert variant.get("x", 0) == x
                        assert variant.get("y", 0) == (y - (90 if left else 0) + (90 if x == 180 and suffix else 0)) % 360
                        assert f"assets/{NAMESPACE}/models/block/{base}_stairs{suffix}.json" in archive
            wall = json.loads(original.read(f"assets/{NAMESPACE}/blockstates/{base}_wall.json"))["multipart"]
            assert len(wall) == 9
            assert {part["apply"]["model"] for part in wall} == {
                f"{NAMESPACE}:block/{base}_wall_{suffix}" for suffix in ("post", "side", "side_tall")
            }
            for suffix in ("post", "side", "side_tall"):
                assert f"assets/{NAMESPACE}/models/block/{base}_wall_{suffix}.json" in archive
        # The original models and textures are intentionally never copied.
        recipes = sorted((MOD / "resources/data/legendary_monsters/recipe").glob("*.json"))
        assert len(recipes) == 108, f"unexpected locally shipped recipes: {len(recipes)}"
        for recipe in recipes:
            archive_name = "data/legendary_monsters/recipe/" + recipe.name
            assert archive_name in archive, f"unknown source recipe {archive_name}"
            expected = json.loads(original.read(archive_name))
            # The 1.21.1 stonecutter format has a top-level count; 26.3
            # uses the result stack's count. Preserve the exact quantity.
            if expected["type"] == "minecraft:stonecutting":
                expected["result"]["count"] = expected.pop("count", 1)
            actual = json.loads(recipe.read_text(encoding="utf-8"))
            assert actual == expected, f"recipe mismatch: {recipe.name}"
            assert actual["type"] in ("minecraft:crafting_shaped", "minecraft:crafting_shapeless", "minecraft:smithing_transform", "minecraft:stonecutting", "minecraft:smelting")
            text = json.dumps(actual)
            for found in re.findall(r'legendary_monsters:[a-z0-9_]+', text):
                assert found.split(":", 1)[1] in names + block_names, f"recipe references unported item: {found}"
        for name in block_names:
            path = f"data/{NAMESPACE}/loot_table/blocks/{name}.json"
            actual = json.loads((MOD / "resources" / path).read_text(encoding="utf-8"))
            if name in no_source_loot:
                assert path not in archive and actual == {"type": "minecraft:block", "pools": []}
            else:
                expected = json.loads(original.read(path))
                if name == "enderstone":
                    # The release uses the legacy item predicate. 26.3
                    # requires the component subpredicate, with the same
                    # enchantment identifier and minimum level.
                    predicate = expected["pools"][0]["entries"][0]["children"][0]["conditions"][0]["predicate"]
                    enchantments = predicate.pop("enchantments")
                    predicate["predicates"] = {"minecraft:enchantments": [
                        {"enchantments": e["enchantment"], "levels": e["levels"]}
                        for e in enchantments
                    ]}
                assert actual == expected
        for name in ("candles", "mineable/pickaxe", "needs_diamond_tool", "needs_wooden_tool", "walls"):
            path = f"data/minecraft/tags/block/{name}.json"
            actual = json.loads((MOD / "resources" / path).read_text(encoding="utf-8"))
            expected = {v for v in json.loads(original.read(path))["values"] if v in {f"{NAMESPACE}:{b}" for b in block_names}}
            assert actual["replace"] is False
            assert len(actual["values"]) == len(set(actual["values"]))
            assert set(actual["values"]) == expected
        tags = sorted((MOD / "resources/data/minecraft/tags/item").glob("*.json"))
        assert len(tags) == 8, f"unexpected locally shipped tags: {len(tags)}"
        for tag in tags:
            name = "data/minecraft/tags/item/" + tag.name
            assert name in archive, f"missing source tag: {name}"
            expected = json.loads(original.read(name))
            actual = json.loads(tag.read_text(encoding="utf-8"))
            assert actual.get("replace", False) is False, "never replace base vanilla tags"
            assert set(actual["values"]) <= set(expected["values"]), f"tag differs from original: {tag.name}"
            assert all(v.split(":", 1)[1] in names for v in actual["values"])
        # Ship exact source datapack definitions; source audio bytes remain in
        # the owner's original JAR and are never placed in this port.
        songs = {
            "cloud_golem_music": ("music_disc_advance", 176.0),
            "obliterator_mono": ("music_disc_obliterator", 105.0),
            "possessed_paladin_mono": ("music_disc_possessed_paladin", 121.0),
        }
        for song, (disc_name, duration) in songs.items():
            path = f"data/{NAMESPACE}/jukebox_song/{song}.json"
            actual = json.loads((MOD / "resources" / path).read_text(encoding="utf-8"))
            expected = json.loads(original.read(path))
            # 26.3's inline jukebox component and registry matcher require a
            # direct sound-event holder. Preserve the same original sound ID.
            assert expected["sound_event"] == f"{NAMESPACE}:{song}"
            expected["sound_event"] = {"sound_id": expected["sound_event"]}
            assert actual == expected, f"source jukebox-song metadata drift: {song}"
            assert actual["sound_event"] == {"sound_id": f"{NAMESPACE}:{song}"}
            assert actual["length_in_seconds"] == duration
            assert actual["comparator_output"] == 15
            assert actual["description"]["translate"] == f"item.{NAMESPACE}.{disc_name}.desc"
        # Host resolves item defaults before custom IDs exist; this equivalent
        # synthetic singleton tag is needed to defer the repair ingredient lookup.
        repair = MOD / "resources/data/legendary_monsters/tags/item/enderitium_repair.json"
        assert json.loads(repair.read_text(encoding="utf-8")) == {
            "replace": False, "values": ["legendary_monsters:enderitium_ingot"]
        }, "repair ingredient tag must contain only the source tier's ingot"
        void_repair = MOD / "resources/data/legendary_monsters/tags/item/void_sword_repair.json"
        assert json.loads(void_repair.read_text(encoding="utf-8")) == {
            "replace": False, "values": ["legendary_monsters:dinosaur_bone"]
        }, "Void sword repair must use the source's Dinosaur Bone material"

        # Natural spawns are defined by the original NeoForge biome modifiers.
        # Do not invent an overworld spawn for the structure-only Ambusher or
        # Spiky Bug, or replace the source's rare End spawn with a generic rate.
        fixture = json.loads((MOD / "tools/fixtures/natural_spawns_2_2_4.json").read_text(encoding="utf-8"))
        assert fixture["sha256"] == PINNED_SHA256, "spawn fixture pinned to another release"
        natural = fixture["modifiers"]
        assert set(natural) == {"bomber", "chorusling"}, "unexpected source natural-spawn set"
        placements = fixture["placement_predicates"]
        assert placements == {
            "bomber": {
                "placement": "ON_GROUND",
                "heightmap": "MOTION_BLOCKING_NO_LEAVES",
                "predicate": "minecraft:check_monster_spawn_rules",
            },
            "chorusling": {
                "placement": "ON_GROUND",
                "heightmap": "MOTION_BLOCKING_NO_LEAVES",
                "predicate": "legendary_monsters:can_spawn_on_end_island",
                "min_y_exclusive_offset": 5,
                "block_below": "minecraft:end_stone",
                "block_at": "minecraft:air",
                "block_above": "minecraft:air",
                "also_requires": "minecraft:check_monster_spawn_rules",
            },
        }, "spawn-placements fixture differs from released ModSpawnPlacements bytecode"
        native_placement = MOD / "resources/data/legendary_monsters/moddedmc/spawn_placement/chorusling.json"
        assert json.loads(native_placement.read_text(encoding="utf-8")) == {
            "floor": placements["chorusling"]["block_below"],
            "clear_air": 2,
            "min_height_offset": placements["chorusling"]["min_y_exclusive_offset"],
        }, "native Chorusling placement differs from pinned End-island callback"
        # Bomber's registered predicate is the vanilla Monster rules. No
        # mod-specific placement JSON can narrow it to its unused helper method.
        assert not (MOD / "resources/data/legendary_monsters/moddedmc/spawn_placement/bomber.json").exists()
        original_placements_class = original.read(
            "net/miauczel/legendary_monsters/event/ModSpawnPlacements.class"
        )
        assert all(name in original_placements_class for name in (
            b"canSpawnOnEndIsland", b"checkMonsterSpawnRules", b"END_STONE",
            b"MOTION_BLOCKING_NO_LEAVES",
        )), "expected placement predicate symbols missing in pinned bytecode"
        assert set(fixture["structure_only"]) == {
            f"{NAMESPACE}:ambusher", f"{NAMESPACE}:spiky_bug"
        }, "structure-only encounters must not be treated as ambient mobs"
        source_biome_modifiers = {
            name for name in archive
            if name.startswith(f"data/{NAMESPACE}/neoforge/biome_modifier/")
            and name.endswith(".json")
        }
        assert source_biome_modifiers == {
            f"data/{NAMESPACE}/neoforge/biome_modifier/{name}.json"
            for name in (*natural, "add_enderitium_ore", "add_enderstone_deposit")
        }, "original biome modifier set changed; audit new natural spawning rules"
        for entity_name, rule in natural.items():
            path = f"data/{NAMESPACE}/neoforge/biome_modifier/{entity_name}.json"
            actual = json.loads((MOD / "resources" / path).read_text(encoding="utf-8"))
            source_mod = json.loads(original.read(path))
            assert actual == source_mod, f"natural spawn drift from pinned JAR: {entity_name}"
            assert source_mod["type"] == "neoforge:add_spawns"
            biomes = source_mod["biomes"]
            assert (biomes if isinstance(biomes, list) else [biomes]) == rule["biomes"]
            spawners = source_mod["spawners"]
            spawners = spawners if isinstance(spawners, list) else [spawners]
            assert spawners == rule["spawners"], f"unexpected spawn weight, group size or entity: {entity_name}"
            assert all(entry["type"] == f"{NAMESPACE}:{entity_name}"
                       and entry["weight"] > 0
                       and 1 <= entry["minCount"] <= entry["maxCount"]
                       for entry in spawners), f"invalid source spawn rule: {entity_name}"

        # The native versions use ordinary one-item entity loot tables. The
        # port adds the explicit 26.3 loot-table type, so compare drop behavior
        # instead of requiring byte-for-byte equality with the 1.21.1 files.
        for entity_name, drop_name in {
            "ambusher": "chiseled_ancient_dripstone_shard",
            "spiky_bug": "ancient_spike",
        }.items():
            path = f"data/{NAMESPACE}/loot_table/entities/{entity_name}.json"
            actual = json.loads((MOD / "resources" / path).read_text(encoding="utf-8"))
            source_loot = json.loads(original.read(path))
            assert actual["type"] == "minecraft:entity"
            assert len(actual["pools"]) == len(source_loot["pools"]) == 1
            for table in (actual, source_loot):
                pool = table["pools"][0]
                assert pool["rolls"] == 1 and len(pool["entries"]) == 1
                assert pool["entries"] == [{
                    "type": "minecraft:item",
                    "name": f"{NAMESPACE}:{drop_name}",
                }], f"unexpected entity drop, extra functions or drop quantity: {entity_name}"
        for entity_name in natural:
            path = f"data/{NAMESPACE}/loot_table/entities/{entity_name}.json"
            actual = json.loads((MOD / "resources" / path).read_text(encoding="utf-8"))
            original_loot = json.loads(original.read(path))
            assert actual.pop("type", None) == "minecraft:entity", "missing entity loot table type"
            assert actual == original_loot, f"source loot counts/functions differ: {entity_name}"
            for pool in actual.get("pools", []):
                for entry in pool["entries"]:
                    name = entry["name"]
                    if name.startswith(f"{NAMESPACE}:"):
                        assert name.split(":", 1)[1] in names, f"unregistered loot item {name}"
        dune_loot = f"data/{NAMESPACE}/loot_table/entities/dune_sentinel.json"
        actual_dune = json.loads((MOD / "resources" / dune_loot).read_text(encoding="utf-8"))
        original_dune = json.loads(original.read(dune_loot))
        assert actual_dune.pop("type", None) == "minecraft:entity"
        assert actual_dune == original_dune, "Dune Sentinel source crystal loot differs"
        assert original_dune["pools"][0]["entries"][0]["name"] == f"{NAMESPACE}:crystal_of_sandstorm"
        guard_loot = f"data/{NAMESPACE}/loot_table/entities/haunted_guard.json"
        native_guard = json.loads((MOD / "resources" / guard_loot).read_text(encoding="utf-8"))
        source_guard = json.loads(original.read(guard_loot))
        assert native_guard.pop("type", None) == "minecraft:entity"
        assert native_guard == source_guard, "Haunted Guard source long stick half drop mismatch"
        assert source_guard["pools"][0]["entries"][0]["name"] == f"{NAMESPACE}:long_stick_half"
        knight_loot = f"data/{NAMESPACE}/loot_table/entities/haunted_knight.json"
        native_knight = json.loads((MOD / "resources" / knight_loot).read_text(encoding="utf-8"))
        source_knight = json.loads(original.read(knight_loot))
        assert native_knight.pop("type", None) == "minecraft:entity"
        assert native_knight == source_knight, "Haunted Knight sword blade drop mismatch"
        assert source_knight["pools"][0]["entries"][0]["name"] == f"{NAMESPACE}:knights_sword_blade_half"
        eye_loot = f"data/{NAMESPACE}/loot_table/entities/wandering_eye.json"
        actual_eye = json.loads((MOD / "resources" / eye_loot).read_text(encoding="utf-8"))
        source_eye = json.loads(original.read(eye_loot))
        assert actual_eye.pop("type", None) == "minecraft:entity"
        assert actual_eye == source_eye, "Wandering Eye release loot quantity/item mismatch"
        assert source_eye["pools"][0]["entries"][0]["name"] == f"{NAMESPACE}:bottle_of_annihilation"
        fungus_loot = f"data/{NAMESPACE}/loot_table/entities/warped_fungussus.json"
        ported_fungus = json.loads((MOD / "resources" / fungus_loot).read_text(encoding="utf-8"))
        original_fungus = json.loads(original.read(fungus_loot))
        assert ported_fungus == original_fungus
        assert original_fungus["pools"][0]["entries"] == [{
            "type": "minecraft:item",
            "name": f"{NAMESPACE}:warped_mushroom_cap_part",
        }]
        warrior_loot = f"data/{NAMESPACE}/loot_table/entities/flameborn_warrior.json"
        assert json.loads((MOD / "resources" / warrior_loot).read_text(encoding="utf-8")) == json.loads(original.read(warrior_loot))
        assert json.loads(original.read(warrior_loot))["pools"][0]["entries"][0]["name"] == f"{NAMESPACE}:enderitium_gem"
        flameborn_guard_loot = f"data/{NAMESPACE}/loot_table/entities/flameborn_guard.json"
        native_flameborn_guard = json.loads((MOD / "resources" / flameborn_guard_loot).read_text(encoding="utf-8"))
        source_flameborn_guard = json.loads(original.read(flameborn_guard_loot))
        assert native_flameborn_guard.pop("type", None) == "minecraft:entity"
        assert native_flameborn_guard == source_flameborn_guard, "Flameborn Guard source gem drop mismatch"
        guard_entry = source_flameborn_guard["pools"][0]["entries"][0]
        assert guard_entry["name"] == f"{NAMESPACE}:enderitium_gem"
        assert guard_entry["functions"][0]["count"] == {
            "type": "minecraft:uniform", "min": 1.0, "max": 7.0
        }
        # Source has NO Fractured entity loot file, so a stock carrier must
        # not accidentally drop vanilla Wither Skeleton bones/coal. The
        # explicit empty native-kind table preserves the real release result.
        assert f"data/{NAMESPACE}/loot_table/entities/fractured.json" not in archive
        assert json.loads(
            (MOD / "resources/data/legendary_monsters/loot_table/entities/fractured.json").read_text(encoding="utf-8")
        ) == {"type": "minecraft:entity", "pools": []}
        apostle_loot = f"data/{NAMESPACE}/loot_table/entities/fractured_apostle.json"
        source_apostle = json.loads(original.read(apostle_loot))
        native_apostle = json.loads((MOD / "resources" / apostle_loot).read_text(encoding="utf-8"))
        assert native_apostle.pop("type", None) == "minecraft:entity"
        assert native_apostle == source_apostle, "Fractured Apostle original book/paper drops changed"
        assert [(p["name"], p["entries"][0]["name"], p["entries"][0]["functions"][0]["count"]["max"])
                for p in source_apostle["pools"]] == [
                    ("book", "minecraft:book", 2.0),
                    ("paper", "minecraft:paper", 4.0),
                ], "Fractured Apostle expected 0–2 books, 0–4 paper"
        team_path = f"data/{NAMESPACE}/tags/entity_type/annihilation_team.json"
        assert json.loads((MOD / "resources" / team_path).read_text(encoding="utf-8")) == json.loads(original.read(team_path))
        possessed_team = f"data/{NAMESPACE}/tags/entity_type/possessed_armor_team.json"
        assert json.loads((MOD / "resources" / possessed_team).read_text(encoding="utf-8")) == json.loads(original.read(possessed_team))
        assert original.read('net/miauczel/legendary_monsters/entity/AnimatedMonster/Mobs/SpaceStation/WanderingEyeEntity.class')
        assert not (MOD / "resources/assets").exists(), "restricted original visuals may not be bundled"
        print(f"Verified {len(names)} original standalone item model paths, {len(block_names)} block/item model pairs, {len(recipes)} recipes, {len(tags)} source tags, 3 jukebox songs, 2 biome spawn modifiers and 13 entity loot tables (twelve source plus one absent-source empty)")
    if java_path:
        java = java_path.read_text(encoding="utf-8")
        matches = list(re.finditer(r'ITEMS\.register\(\s*"([^"]+)"', java))
        entries = {
            m.group(1): java[m.end():matches[i + 1].start() if i + 1 < len(matches) else len(java)]
            for i, m in enumerate(matches)
        }
        assert len(entries) >= 132, f"expected >= 132 explicit registrations, found {len(entries)}"
        fires = []
        for name, _, carrier in registrations:
            assert name in entries, f"missing source registration: {name}"
            ctor = entries[name].split(";", 1)[0]
            # These three classes are verified below to carry only vanilla
            # Item/WritableBookItem behavior with their source properties.
            simple_subclass = {
                "lava_eaters_skin": "new LavaEatersSkinItem()",
                "molten_metal_ingot": "new MoltenMetalIngotItem()",
                "guide_book": "new WritableBookItem(new Properties())",
            }
            if name in simple_subclass:
                assert simple_subclass[name] in ctor, f"source subclass changed: {name}"
            else:
                assert "new Item(new Properties()" in ctor, f"item has custom class or constructor: {name}"
            assert not any(x in ctor for x in (".food(", ".jukeboxPlayable(")), name
            if name in ("portal_shard", "eye_crystal"):
                assert ".rarity(Rarity.EPIC)" in ctor, name
                assert ".stacksTo(" not in ctor or ".stacksTo(64)" in ctor, name
            else:
                assert not any(x in ctor for x in (".rarity(", ".stacksTo(")), name
            resistant = ".fireResistant()" in ctor or name == "lava_eaters_skin"
            assert resistant == (carrier == "netherite_ingot"), f"wrong fire-resistant carrier for {name}"
            if resistant:
                fires.append(name)
        assert len(fires) == 6, f"unexpected fire-resistant item count: {fires}"
        # Constructor bodies were checked against the separately pinned
        # upstream source checkout. The optional decompiler may emit only
        # ModItems.java, so it cannot be required to contain those classes.
        assert "new SwordItem(ModToolTiers.ENDIRITIUM" in entries["enderitium_sword"]
        assert "new PickaxeItem(ModToolTiers.ENDIRITIUM" in entries["enderitium_pickaxe"]
        assert "new AxeItem(ModToolTiers.ENDIRITIUM" in entries["enderitium_axe"]
        assert "new ShovelItem(ModToolTiers.ENDIRITIUM" in entries["enderitium_shovel"]
        assert "new HoeItem(ModToolTiers.ENDIRITIUM" in entries["enderitium_hoe"]
        assert "HoeItem.createAttributes(ModToolTiers.ENDIRITIUM, -3.0F, 0.0F)" in entries["enderitium_hoe"]
        assert "new EnderitiumSmithingTemplate" in entries["enderitium_upgrade_smithing_template"]
        for name, _, _, _, epic in eggs:
            source = entries.get(name, "").split(";", 1)[0]
            assert "new SpawnEggItem(" in source, f"{name} wasn't a SpawnEggItem in pinned source"
            assert (".rarity(Rarity.EPIC)" in source) == (epic == "true"), name
        flameborn_guard_egg = entries["flameborn_guard_spawn_egg"].split(";", 1)[0]
        assert "new SpawnEggItem(ModEntities.FLAMEBORN_GUARD.get(), 0x161616, 4354919," in flameborn_guard_egg
        for disc_name, sound, seconds, _ in discs:
            assert "new Item(new Properties().rarity(Rarity.EPIC).stacksTo(1).jukeboxPlayable(" in entries[disc_name]
            assert sound in {"cloud_golem_music", "obliterator_mono", "possessed_paladin_mono"}
            assert float(seconds) > 0
        bottle_source = entries["bottle_of_annihilation"].split(";", 1)[0]
        assert "new BottleOfAnnihilationItem(new Properties().stacksTo(64).rarity(Rarity.RARE))" in bottle_source
        print(f"Verified source registrations and vanilla property flags for {len(names)} items (6 fire-resistant)")
    print("PASS: exact 2.2.4 artifact audit")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", required=True, type=Path, help="original 2.2.4 NeoForge JAR")
    parser.add_argument("--decompiled", type=Path, help="decompiled 2.2.4 ModItems.java")
    opts = parser.parse_args()
    verify(opts.jar, opts.decompiled)
