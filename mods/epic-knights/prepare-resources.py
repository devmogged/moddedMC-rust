"""Prepare local datapack resources from the exact 26.3 Epic Knights release.

The original mod is ARR; no original files are committed. Run with a local jar.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
SHA1 = "aed63d2119d26ca6d6a7b8a77de033217a4cb3e1"


def registered_ids(profiles=None):
    catalog = (ROOT / "src/catalog.rs").read_text(encoding="utf-8")
    armor = (ROOT / "src/armor_catalog.rs").read_text(encoding="utf-8")
    def ids(start, end):
        return re.findall(r'id:\s*"([^"]+)"', catalog.split(start, 1)[1].split(end, 1)[0])
    tiers = ids("pub const TIERS", "pub struct Weapon")
    weapons = ids("pub const WEAPONS", "pub const SPECIAL_WEAPONS")
    shields = ids("pub const SHIELDS", "pub const CORRUPTED")
    special = ids("pub const SPECIAL_WEAPONS", "pub struct Shield")
    material = re.findall(r'\(\s*"([^"]+)"\s*,\s*"[^"]+"', catalog.split("pub const MATERIALS", 1)[1])
    names = {f"{tier}_{kind}" for tier in tiers for kind in weapons + shields}
    names.update(special + material + re.findall(r'id:\s*"([^"]+)"', armor))
    names.update(re.findall(r'"([^"]+)"', catalog.split("pub const DECORATIONS", 1)[1]))
    heraldry = (ROOT / "src/heraldry.rs").read_text(encoding="utf-8")
    names.update(re.findall(r'"([^"]+)"', heraldry.split("pub const PATTERN_ITEMS", 1)[1].split("];", 1)[0]))
    names.update(["corruptedroundshield", "longbow", "heavy_crossbow", "medieval_bag"])
    if profiles is not None:
        flags = {}
        for line in profiles.read_text(encoding="utf-8").splitlines():
            key, sep, value = line.partition("=")
            key = key.strip()
            if sep and not key.startswith("#") and key.endswith(".enabled"):
                flags[key[:-len(".enabled")]] = value.strip()
        families = {name: name for name in names if name != "medieval_bag"}
        families.update({f"{tier}_{kind}": kind for tier in tiers for kind in weapons + shields})
        families.update({name: name for name in special + ["corruptedroundshield", "longbow", "heavy_crossbow"]})
        for name in re.findall(r'id:\s*"([^"]+)"', armor):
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
    armor = (ROOT / "src/armor_catalog.rs").read_text(encoding="utf-8")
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
    for name, values in (("native_decoration_items", decoration_ids), ("native_decoration_targets", armor_ids)):
        resources[f"data/magistuarmory/tags/item/{name}.json"] = {
            "replace": False, "values": sorted(item for item in values if not item.startswith("magistuarmory:") or item in known)
        }
    resources["data/epic-knights/recipe/armor_decoration_recipes.json"] = {
        "type": "minecraft:crafting_shapeless",
        "ingredients": [{"tag": "magistuarmory:native_decoration_targets"}, {"tag": "magistuarmory:native_decoration_items"}],
        "result": {"id": "magistuarmory:medieval_bag", "count": 1},
    }
    catalog = (ROOT / "src/catalog.rs").read_text(encoding="utf-8")
    shields = set(re.findall(r'id:\s*"([^"]+)"', catalog.split("pub const SHIELDS", 1)[1].split("pub const CORRUPTED", 1)[0]))
    remove_targets = targets | armor_ids | {"minecraft:shield", "minecraft:turtle_helmet", "magistuarmory:corruptedroundshield"}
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


def main(jar, profiles=None):
    if hashlib.sha1(jar.read_bytes()).hexdigest() != SHA1:
        raise SystemExit("Expected the exact NeoForge 26.3 Epic Knights 10.18 jar")
    known = registered_ids(profiles)
    output = ROOT / "resources"
    resources = {}
    with ZipFile(jar) as archive:
        for entry in archive.namelist():
            if not re.fullmatch(r"data/(?:magistuarmory|c|minecraft)/(?:recipe|loot_table|tags/item|banner_pattern|tags/banner_pattern)/[a-z0-9_/]+\.json", entry):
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
            # Pattern definitions and their tags refer to a separate registry.
            elif "/banner_pattern/" not in entry and any(s.startswith("magistuarmory:") and s not in known for s in strings(data)):
                continue
            resources[entry] = data
    add_heraldry(resources, known)
    # 10.18 armor references the singular tag, but ships only the plural tag.
    # Keep the singular tag empty by default; a datapack can supply its values.
    resources.setdefault("data/magistuarmory/tags/item/woolen_fabric.json", {"replace": False, "values": []})
    resources.setdefault("data/magistuarmory/tags/item/unrepairable.json", {"replace": False, "values": []})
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
    # Never emit recipes requiring conventional tags that this local pack does not provide.
    tags = {
        entry.split("/")[1] + ":" + entry.split("/tags/item/", 1)[1][:-5]
        for entry, data in resources.items()
        if "/tags/item/" in entry and data["values"]
    }
    for entry in list(resources):
        if "/recipe/" in entry and any(
            s.startswith(("c:", "magistuarmory:")) and s not in tags
            for s in recipe_tags(resources[entry])
        ):
            del resources[entry]
        elif "/recipe/" in entry:
            normalize_recipe_tags(resources[entry])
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
    for category in ("recipe", "loot_table", "tags/item"):
        print(f"{category}: {sum('/' + category + '/' in name for name in resources)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--profiles", type=Path, help="The server's Epic Knights profiles.txt")
    args = parser.parse_args()
    main(args.jar, args.profiles)
