"""Prepare local datapack resources from the stable Epic Knights 10.18 release.

The original mod is ARR; no original files are committed. Run with a local jar.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re
from zipfile import ZipFile

from prepare_layers import export_layers, layered_assets, client_cache
from prepare_presentation import equipment_assets, item_assets, status_and_banner_assets

ROOT = Path(__file__).resolve().parent
SOURCE = ROOT / "src"
SHA512 = "8cf8a58c6688906687e412968a9af70b1187734185083704df09cbb7385627e21602186e2f74444735da40950a4da9274beb3298228e8e1411c5fd7abafff970"
ARMOR_IDS = set(re.findall(r'id:\s*"([^"]+)"', (SOURCE / "armor_catalog.rs").read_text(encoding="utf-8")))


def catalog_groups():
    catalog = (SOURCE / "catalog.rs").read_text(encoding="utf-8")
    def ids(start, end):
        return re.findall(r'id:\s*"([^"]+)"', catalog.split(start, 1)[1].split(end, 1)[0])
    tiers = ids("pub const TIERS", "pub struct Weapon")
    weapons = ids("pub const WEAPONS", "pub const SPECIAL_WEAPONS")
    shields = ids("pub const SHIELDS", "pub const CORRUPTED")
    special = ids("pub const SPECIAL_WEAPONS", "pub struct Shield")
    material = re.findall(r'\(\s*"([^"]+)"\s*,\s*"[^"]+"', catalog.split("pub const MATERIALS", 1)[1])
    decorations = re.findall(r'"([^"]+)"', catalog.split("pub const DECORATIONS", 1)[1])
    heraldry = (SOURCE / "heraldry.rs").read_text(encoding="utf-8")
    patterns = re.findall(r'"([^"]+)"', heraldry.split("pub const PATTERN_ITEMS", 1)[1].split("];", 1)[0])
    return tiers, weapons, shields, special, material, decorations, patterns


def decoration_colors():
    source = (SOURCE / "heraldry.rs").read_text(encoding="utf-8")
    table = source.split("const DECORATION_COLORS:", 1)[1].split("];", 1)[0]
    return {name: int(value, 0) for name, value in re.findall(r'\("([^"]+)",\s*(-?[\da-fx]+)\)', table)}


def creative_items(known):
    """Flatten the release's seven groups in Creative search order."""
    _, weapons, shields, special, material, decorations, patterns = catalog_groups()
    tiers = "iron wood stone gold diamond copper steel silver netherite tin bronze".split()
    armor = """
        armet knight_chestplate knight_leggings knight_boots
        stechhelm jousting_chestplate jousting_leggings jousting_boots
        sallet gothic_chestplate gothic_leggings gothic_boots
        maximilian_helmet maximilian_chestplate maximilian_leggings maximilian_boots
        chainmail_helmet chainmail_chestplate chainmail_leggings chainmail_boots
        kettlehat platemail_chestplate platemail_leggings platemail_boots
        barbute halfarmor_chestplate greathelm crusader_chestplate crusader_leggings crusader_boots
        ceremonialarmet ceremonial_chestplate ceremonial_boots
        coif gambeson_chestplate pantyhose gambeson_boots brigandine_chestplate norman_helmet shishak
        bascinet xivcenturyknight_chestplate xivcenturyknight_leggings xivcenturyknight_boots
        wingedhussar_chestplate cuirassier_helmet cuirassier_chestplate cuirassier_leggings cuirassier_boots
        grand_bascinet kastenbrust_chestplate kastenbrust_leggings kastenbrust_boots
        face_helmet lamellar_chestplate lamellar_boots barding chainmail_horse_armor
    """.split()
    rusted = """
        rusted_bastardsword rusted_heavymace corruptedroundshield rustedbarbute rustedhalfarmor_chestplate
        rustedgreathelm rustedcrusader_chestplate rustedcrusader_boots rustednorman_helmet
        rustedchainmail_helmet rustedchainmail_chestplate rustedchainmail_leggings rustedchainmail_boots
        rustedkettlehat
    """.split()
    # Three wearable crowns are registered with armor but listed with decorations.
    at = decorations.index("unicorn_decoration")
    decorations[at:at] = ["crown_decoration", "flowercrown_decoration"]
    decorations.insert(decorations.index("torse_decoration"), "minicrown_decoration")
    entries = patterns + [item for item in material if item not in armor] + armor
    entries.extend(f"{tier}_{kind}" for kind in weapons for tier in tiers)
    entries.extend(item for item in special if item not in rusted)
    entries.extend(["longbow", "heavy_crossbow"])
    entries.extend(f"{tier}_{kind}" for kind in shields for tier in tiers)
    entries.extend(rusted)
    entries.extend(item for item in decorations if item != "cat_ears_decoration")
    return [item for item in entries if "magistuarmory:" + item in known]


def registered_ids(profiles=None):
    tiers, weapons, shields, special, material, decorations, patterns = catalog_groups()
    names = {f"{tier}_{kind}" for tier in tiers for kind in weapons + shields}
    names.update(special + material + decorations + patterns)
    names.update(ARMOR_IDS)
    names.update(["corruptedroundshield", "longbow", "heavy_crossbow", "medieval_bag"])
    if profiles is not None:
        flags = {}
        for line in profiles.read_text(encoding="utf-8-sig").splitlines():
            key, sep, value = line.partition("=")
            key = key.strip()
            if sep and not key.startswith("#") and key.endswith(".enabled"):
                flags[key[:-len(".enabled")]] = value.strip()
        families = {name: name for name in names if name != "medieval_bag"}
        families.update({f"{tier}_{kind}": kind for tier in tiers for kind in weapons + shields})
        families.update({name: name for name in special + ["corruptedroundshield", "longbow", "heavy_crossbow"]})
        for name in ARMOR_IDS:
            family = {"coif": "gambeson", "pantyhose": "gambeson", "face_helmet": "lamellar",
                      "maximilian_helmet": "maximilian_helmet", "greathelm": "crusader",
                      "rustedgreathelm": "rustedcrusader"}.get(name)
            if family is None:
                family = re.sub(r"_(boots|leggings|chestplate|helmet|decoration)$", "", name)
            families[name] = family
        aliases = {
            "stylet": "stiletto", "shortsword": "shortSword",
            "chivalrylance": "giantLance", "bastardsword": "bastardSword",
            "flamebladedsword": "flameBladedSword", "lochaberaxe": "lochaberAxe",
            "concavehalberd": "concaveEdgedHalberd", "heavymace": "heavyMace",
            "heavywarhammer": "heavyWarHammer", "lucernhammer": "lucerneHammer",
            "morgenstern": "morningstar", "chainmorgenstern": "flail",
            "blacksmith_hammer": "blacksmithHammer", "barbedclub": "barbedClub",
            "noble_sword": "nobleSword", "rusted_bastardsword": "rustedBastardSword",
            "rusted_heavymace": "rustedHeavyMace", "messer_sword": "messerSword",
            "heatershield": "heaterShield", "ellipticalshield": "ellipticalShield",
            "roundshield": "roundShield", "pavese": "pavise", "kiteshield": "kiteShield",
            "corruptedroundshield": "corruptedRoundShield", "heavy_crossbow": "heavyCrossbow",
            "maximilian_helmet": "maximilianHelmet", "ceremonialarmet": "ceremonialArmet",
            "rustedbarbute": "rustedBarbute", "rustedhalfarmor": "rustedHalfarmor",
            "rustedchainmail": "rustedChainmail", "rustedkettlehat": "rustedKettlehat",
            "rustednorman": "rustedNorman", "rustedcrusader": "rustedCrusader",
            "xivcenturyknight": "xivCenturyKnight", "wingedhussar": "wingedHussarChestplate",
            "grand_bascinet": "grandBascinet",
        }
        def enabled(name, family):
            value = flags.get(name)
            if value not in ("true", "false"):
                value = flags.get(family)
            if value not in ("true", "false"):
                value = flags.get(aliases.get(family, family))
            return value != "false"
        names.difference_update(name for name, family in families.items() if not enabled(name, family))
    return {"magistuarmory:" + name for name in names}


def strings(value):
    if isinstance(value, str):
        yield value
    elif isinstance(value, list):
        for child in value:
            yield from strings(child)
    elif isinstance(value, dict):
        for child in value.values():
            yield from strings(child)

def recipe_tags(value):
    if isinstance(value, str) and value.startswith("#"):
        yield value[1:]
    elif isinstance(value, list):
        for child in value:
            yield from recipe_tags(child)
    elif isinstance(value, dict):
        if isinstance(value.get("tag"), str):
            yield value["tag"]
        for child in value.values():
            yield from recipe_tags(child)


def filter_loot(table, known):
    # All eight 10.18 tables have flat weighted item/empty alternatives.
    # A disabled item's weight becomes an empty roll, preserving the odds of
    # the remaining entries and the original number of RNG selections.
    for pool in table.get("pools", []):
        entries = pool.get("entries", [])
        for index, entry in enumerate(entries):
            name = entry.get("name", "")
            if entry.get("type") in ("minecraft:item", "item") and name.startswith("magistuarmory:") and name not in known:
                entries[index] = {
                    key: value for key, value in entry.items()
                    if key in ("weight", "quality", "conditions")
                }
                entries[index]["type"] = "minecraft:empty"


def normalize_recipe_tags(recipe):
    # Pumpkin's dynamic recipe loader accepts tag ingredients in object form.
    def ingredient(value):
        if isinstance(value, str) and value.startswith("#"):
            return {"tag": value[1:]}
        return value

    if "key" in recipe:
        recipe["key"] = {key: ingredient(value) for key, value in recipe["key"].items()}
    if "ingredients" in recipe:
        recipe["ingredients"] = [ingredient(value) for value in recipe["ingredients"]]
    for key in ("ingredient", "template", "base", "addition", "target", "dye"):
        if key in recipe:
            recipe[key] = ingredient(recipe[key])


def add_heraldry(resources, known):
    """A native shapeless match followed by our stack-preserving finisher."""
    paintable = {"heatershield", "tartsche", "ellipticalshield", "roundshield", "pavese", "kiteshield"}
    armor = (SOURCE / "armor_catalog.rs").read_text(encoding="utf-8")
    targets = {"magistuarmory:" + name for name in re.findall(r'id:\s*"([^"]+)",\s*slot:\s*"chest"', armor)}
    targets.update(item for item in known if item.split(":", 1)[1].split("_", 1)[-1] in paintable)
    targets.update({"magistuarmory:barding", "magistuarmory:chainmail_horse_armor"})
    targets.update("minecraft:" + material + "_chestplate" for material in
                   ("leather", "chainmail", "copper", "iron", "golden", "diamond", "netherite"))
    targets.update("minecraft:" + material + "_horse_armor" for material in
                   ("leather", "copper", "iron", "golden", "diamond", "netherite"))
    targets.update("minecraft:" + material + "_nautilus_armor" for material in
                   ("copper", "iron", "golden", "diamond", "netherite"))
    targets.update({"minecraft:elytra", "minecraft:wolf_armor"})
    colors = ("white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
              "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black")
    targets.update(f"minecraft:{color}_{piece}" for color in colors for piece in ("carpet", "harness"))
    # Other mods can supply equipment after this archive is built. Keep the
    # standalone targets for hosts predating the registered slot tags.
    targets.update({"#moddedmc:equippable/chest", "#moddedmc:equippable/body"})
    resources["data/magistuarmory/tags/item/native_heraldry_targets.json"] = {
        "replace": False, "values": sorted(item for item in targets if not item.startswith("magistuarmory:") or item in known)
    }
    resources["data/epic-knights/recipe/heraldry_recipes.json"] = {
        "type": "minecraft:crafting_shapeless",
        "ingredients": [{"tag": "magistuarmory:native_heraldry_targets"}, {"tag": "minecraft:banners"}],
        "result": {"id": "magistuarmory:medieval_bag", "count": 1},
    }
    decoration_ids = {item for item in known if item.endswith("_decoration")}
    armor_ids = {"magistuarmory:" + name for name in re.findall(r'id:\s*"([^"]+)",\s*slot:\s*"(?:head|chest)"', armor)}
    armor_ids.update("minecraft:" + material + "_" + piece for material in
                     ("leather", "chainmail", "copper", "iron", "golden", "diamond", "netherite")
                     for piece in ("helmet", "chestplate"))
    # ArmorComponents.java:11-22; ArmorDecorationItem.java:86-90 (10.18).
    armor_ids.update({"minecraft:turtle_helmet", "minecraft:elytra", "minecraft:carved_pumpkin"})
    # Wearable skulls also use the head slot (ArmorComponents.java:11-22).
    armor_ids.update({"minecraft:skeleton_skull", "minecraft:wither_skeleton_skull",
                      "minecraft:player_head", "minecraft:zombie_head", "minecraft:creeper_head",
                      "minecraft:dragon_head", "minecraft:piglin_head"})
    armor_ids.update({"#moddedmc:equippable/head", "#moddedmc:equippable/chest"})
    for name, values in (("native_decoration_items", decoration_ids), ("native_decoration_targets", armor_ids)):
        resources[f"data/magistuarmory/tags/item/{name}.json"] = {
            "replace": False, "values": sorted(item for item in values if not item.startswith("magistuarmory:") or item in known)
        }
    resources["data/epic-knights/recipe/armor_decoration_recipes.json"] = {
        "type": "minecraft:crafting_shapeless",
        "ingredients": [{"tag": "magistuarmory:native_decoration_targets"}, {"tag": "magistuarmory:native_decoration_items"}],
        "result": {"id": "magistuarmory:medieval_bag", "count": 1},
    }
    catalog = (SOURCE / "catalog.rs").read_text(encoding="utf-8")
    shields = set(re.findall(r'id:\s*"([^"]+)"', catalog.split("pub const SHIELDS", 1)[1].split("pub const CORRUPTED", 1)[0]))
    remove_targets = targets | armor_ids | {"minecraft:shield", "minecraft:turtle_helmet", "magistuarmory:corruptedroundshield"}
    remove_targets.update({"#moddedmc:equippable/legs", "#moddedmc:equippable/feet"})
    remove_targets.update(item for item in known if item.split(":", 1)[1].split("_", 1)[-1] in shields)
    remove_targets.update("magistuarmory:" + name for name in re.findall(r'id:\s*"([^"]+)"', armor))
    remove_targets.update(f"minecraft:{material}_{piece}" for material in
                          ("leather", "chainmail", "copper", "iron", "golden", "diamond", "netherite")
                          for piece in ("leggings", "boots"))
    resources["data/magistuarmory/tags/item/native_decoration_remove_targets.json"] = {
        "replace": False, "values": sorted(item for item in remove_targets if not item.startswith("magistuarmory:") or item in known)}
    resources["data/epic-knights/recipe/decoration_remove_recipes.json"] = {
        "type": "minecraft:crafting_shapeless",
        "ingredients": [{"tag": "magistuarmory:native_decoration_remove_targets"}],
        "result": {"id": "magistuarmory:medieval_bag", "count": 1},
    }


def pavise_assets(archive, output):
    """Build stock item-model layers from locally supplied release textures."""
    prefix = "assets/magistuarmory/textures/entity/"
    names = set(archive.namelist())
    materials = sorted(
        match[1] for name in names
        if (match := re.fullmatch(prefix + r"([a-z]+)_pavese_nopattern\.png", name))
        and prefix + match[1] + "_pavese_pattern.png" in names
    )
    patterns = sorted(
        match[1] for name in names
        if (match := re.fullmatch(prefix + r"pavese/([a-z0-9_]+)\.png", name))
    )
    if not materials or "base" not in patterns:
        return
    root = output / "assets/magistuarmory"
    model_prefix = "item/moddedmc/pavise/"
    texture_prefix = "block/moddedmc/pavise/"
    parts = {}

    def write(path, data):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(data, separators=(",", ":")), encoding="utf-8")

    def texture(source, name):
        path = root / "textures" / (texture_prefix + name + ".png")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(archive.read(prefix + source + ".png"))
        return "magistuarmory:" + texture_prefix + name

    # Convert the release's pixel dimensions into centered item geometry.
    # UVs describe the standard 64x64 unfolded cuboid texture.
    def box(x, y, z, w, h, d, u, v, angle, inflation=0, tinted=False, mirror=False):
        lo = [15 + x, 6 - y - h, 8 - z - d]
        hi = [15 + x + w, 6 - y, 8 - z]
        # ModelPart.Cube uses a 64x64 unfolded texture. The release renderer
        # flips Y and Z (a half-turn around X), so the north/south and
        # up/down source faces exchange places, but east/west do not.
        uv = {
            "north": (u + 2*d + w, v+d, u + 2*d + 2*w, v+d+h),
            "south": (u+d, v+d, u+d+w, v+d+h),
            "east": (u+d+w, v+d, u+2*d+w, v+d+h),
            "west": (u, v+d, u+d, v+d+h),
            "up": (u+d, v, u+d+w, v+d),
            "down": (u+d+w, v+d, u+d+2*w, v),
        }
        if mirror:
            uv["east"], uv["west"] = uv["west"], uv["east"]
            uv = {face: (u1, v0, u0, v1)
                  for face, (u0, v0, u1, v1) in uv.items()}
        return {
            "from": [round(a-inflation, 4) for a in lo],
            "to": [round(a+inflation, 4) for a in hi],
            "rotation": {"origin": [15, 6, 8], "axis": "x", "angle": angle},
            "faces": {
                face: {"texture": "#surface", "uv": [a / 4 for a in bounds],
                       **({"tintindex": 0} if tinted else {})}
                for face, bounds in uv.items()
            },
        }

    plate = [
        (-9.5, 7, -5, 5, 1, 1, 52, 35),
        (-9.5, -18, -5, 5, 1, 1, 52, 33),
        (-14.5, 7, -4, 15, 1, 1, 0, 58),
        (-15.5, 6, -4, 17, 1, 1, 0, 56),
        (-16.5, -16, -4, 19, 22, 1, 0, 33),
        (-15.5, -17, -4, 17, 1, 1, 0, 60),
        (-14.5, -18, -4, 15, 1, 1, 0, 62),
        (-9.5, -21, -5, 5, 32, 1, 13, 0),
        (-22.5, -21, -4, 31, 32, 1, 0, 0),
    ]
    supports = [
        box(-15, -8, 3, 2, 16, 1, 41, 6, 22.5, mirror=True),
        box(-1, -8, 3, 2, 16, 1, 41, 6, 22.5),
        box(-8, -9, -3, 2, 6, 6, 48, 52, -22.5),
    ]

    def model(name, data, alias=True):
        location = "magistuarmory:" + model_prefix + name
        write(root / "models" / (model_prefix + name + ".json"), data)
        if alias:
            # String display parts load the model and its texture dependencies.
            parts["pavise/assets/" + name] = location
        return location

    empty = {"type": "minecraft:empty"}

    def baked(location, color=None):
        return {"type": "minecraft:model", "model": location,
                **({"tints": [{"type": "minecraft:custom_model_data", "index": color,
                              "default": 16777215}]} if color is not None else {})}

    def painted(yes, no):
        return {"type": "minecraft:condition", "property": "minecraft:custom_model_data",
                "index": 0, "on_true": yes, "on_false": no}

    def select(index, cases):
        return {"type": "minecraft:select", "property": "minecraft:custom_model_data",
                "index": index, "cases": cases, "fallback": empty}

    geometry = model("material_geometry", {
        "gui_light": "front", "ambientocclusion": False,
        "elements": [box(*dims, -22.5) for dims in plate] + supports,
    }, alias=False)
    material_cases = []
    for material in materials:
        variants = []
        for mode in ("nopattern", "pattern"):
            name = material + "_" + mode
            surface = texture(material + "_pavese_" + mode, name)
            variants.append(baked(model(name, {"parent": geometry, "textures": {"surface": surface}})))
        material_cases.append({"when": material, "model": painted(variants[1], variants[0])})

    textures = {name: texture("pavese/" + name, "patterns/" + name) for name in patterns}
    layers = [select(0, material_cases)]
    for layer in range(18):
        # Separate the coplanar masks enough for ordinary baked depth testing.
        parent = model("layer_" + str(layer), {
            "gui_light": "front", "ambientocclusion": False,
            "elements": [box(*dims, -22.5, inflation=(layer + 1)*0.01, tinted=True)
                         for dims in plate],
        }, alias=False)
        cases = []
        for pattern in (["base"] if layer == 0 else patterns):
            location = model(f"layers/{layer}/{pattern}",
                             {"parent": parent, "textures": {"surface": textures[pattern]}})
            cases.append({"when": pattern, "model": baked(location, layer)})
        layers.append(painted(cases[0]["model"], empty) if layer == 0 else select(layer, cases))
    parts["pavise"] = {"model": {"type": "minecraft:composite", "models": layers}}
    write(root / "moddedmc/display_parts.json", parts)


def main(jar, profiles=None, game=None):
    if hashlib.sha512(jar.read_bytes()).hexdigest() != SHA512:
        raise SystemExit("Expected the exact NeoForge Epic Knights 10.18 release (Modrinth Vdzcp58k)")
    layers = export_layers(jar, game) if game is not None else None
    known = registered_ids(profiles)
    output = ROOT / "resources"
    resources = {"assets/magistuarmory/moddedmc/creative.json": creative_items(known)}
    with ZipFile(jar) as archive:
        pavise_assets(archive, output)
        item_assets(archive, output, known, decoration_colors())
        textures = layered_assets(archive, output, known, layers) if layers is not None else set()
        status_and_banner_assets(archive, output, textures, layers is not None)
        equipment_assets(archive, output)
        for entry in archive.namelist():
            if not re.fullmatch(r"data/(?:magistuarmory|c|minecraft)/(?:recipe|loot_table|tags/item|banner_pattern|tags/banner_pattern|damage_type|tags/damage_type)/[a-z0-9_/]+\.json", entry):
                continue
            data = json.loads(archive.read(entry))
            if "/tags/item/" in entry:
                data["values"] = [
                    value for value in data["values"]
                    if not any(s.startswith("magistuarmory:") and s not in known for s in strings(value))
                ]
            elif "/recipe/" in entry:
                if data.get("type") not in {"minecraft:crafting_shaped", "minecraft:crafting_shapeless", "minecraft:blasting", "minecraft:smelting", "minecraft:smithing_transform", "minecraft:crafting_dye"}:
                    continue
                if "neoforge:conditions" in data or "fabric:load_conditions" in data:
                    continue
                refs = [s for key, value in data.items() if key != "group" for s in strings(value) if s.startswith("magistuarmory:")]
                if any(s not in known for s in refs):
                    continue
            elif "/loot_table/" in entry:
                filter_loot(data, known)
            # Pattern and damage definitions/tags use independent registries.
            elif not any(registry in entry for registry in ("/banner_pattern/", "/damage_type/")) and any(s.startswith("magistuarmory:") and s not in known for s in strings(data)):
                continue
            resources[entry] = data
    add_heraldry(resources, known)
    # 10.18 armor references the singular tag, but ships only the plural tag.
    # Keep the singular tag empty by default; a datapack can supply its values.
    resources.setdefault("data/magistuarmory/tags/item/woolen_fabric.json", {"replace": False, "values": []})
    resources.setdefault("data/magistuarmory/tags/item/unrepairable.json", {"replace": False, "values": []})
    # Recipe-book results send named repair sets. A 26.3 client must resolve
    # these keys even when no other pack supplies the optional ingots.
    for metal in ("silver", "tin", "bronze"):
        resources.setdefault(f"data/c/tags/item/ingots/{metal}.json", {"replace": False, "values": []})
    # Forge conventional aliases are absent from a standalone vanilla-compatible server.
    for tag, item in {
        "ingots/iron": "iron_ingot", "ingots/gold": "gold_ingot",
        "ingots/copper": "copper_ingot", "gems/diamond": "diamond",
        "ingots/netherite": "netherite_ingot",
        # 10.18 data/magistuarmory/recipe/messer_sword.json:8 requires this tag.
        "nuggets/iron": "iron_nugget",
    }.items():
        resources.setdefault(f"data/c/tags/item/{tag}.json", {"replace": False, "values": ["minecraft:" + item]})
    # Epic Knights 10.18: recipe/stone_ahlspiess.json:9 and the other stone recipes
    # require c:cobblestones, including all four vanilla NeoForge variants.
    resources.setdefault("data/c/tags/item/cobblestones.json", {
        "replace": False,
        "values": ["minecraft:" + item for item in (
            "cobblestone", "mossy_cobblestone", "cobbled_deepslate", "infested_cobblestone"
        )],
    })
    # Conventional tags can come from other installed mods. Preserve the release's
    # tin, bronze and silver ingredients even when this pack has no provider.
    # Only drop recipes whose own local inputs were disabled by the profile.
    tags = {
        entry.split("/")[1] + ":" + entry.split("/tags/item/", 1)[1][:-5]
        for entry, data in resources.items()
        if "/tags/item/" in entry and data["values"]
    }
    for entry in list(resources):
        if "/recipe/" in entry and any(
            s.startswith("magistuarmory:") and s not in tags
            for s in recipe_tags(resources[entry])
        ):
            del resources[entry]
        elif "/recipe/" in entry:
            normalize_recipe_tags(resources[entry])
    # A second run may disable a family that was present in the previous package.
    # Restrict cleanup to definitions owned by the catalog, preserving local additions.
    if profiles is not None:
        definitions = output / "assets/magistuarmory/moddedmc/item_definitions"
        for identifier in registered_ids() - known:
            item = identifier.removeprefix("magistuarmory:")
            (definitions / f"{item}.json").unlink(missing_ok=True)
    # Remove stale generated recipes when switching profiles, including the
    # three native finishers whose input tags can become empty.
    for name in ("heraldry_recipes", "armor_decoration_recipes", "decoration_remove_recipes"):
        entry = f"data/epic-knights/recipe/{name}.json"
        if entry not in resources:
            (output / entry).unlink(missing_ok=True)
    # Only remove original JAR recipe paths, never arbitrary local resources.
    with ZipFile(jar) as archive:
        for entry in archive.namelist():
            if re.fullmatch(r"data/magistuarmory/recipe/[a-z0-9_/]+\.json", entry) and entry not in resources:
                (output / entry).unlink(missing_ok=True)
    for entry, data in resources.items():
        dest = output / entry
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    for category in ("recipe", "loot_table", "tags/item", "damage_type"):
        print(f"{category}: {sum('/' + category + '/' in name for name in resources)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--profiles", type=Path, help="The server's Epic Knights profiles.txt")
    parser.add_argument("--client-cache", type=Path, default=client_cache(),
                        help="Isolated 26.3 cache with client.jar, 26.3.json and libraries")
    args = parser.parse_args()
    main(args.jar, args.profiles, args.client_cache)
