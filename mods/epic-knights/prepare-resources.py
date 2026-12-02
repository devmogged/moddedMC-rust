"""Prepare local datapack resources from the exact 26.3 Epic Knights release.

The original mod is ARR; no original files are committed. Run with a local jar.
"""

import hashlib
import json
from pathlib import Path
import re
import sys
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
SHA1 = "aed63d2119d26ca6d6a7b8a77de033217a4cb3e1"


def registered_ids():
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
    names.update(name + "_pattern" for name in re.findall(
        r'"([^"]+)"', catalog.split("pub const BANNER_PATTERNS", 1)[1].split("];", 1)[0]))
    names.update(["corruptedroundshield", "longbow", "heavy_crossbow", "medieval_bag"])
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
                   ("leather", "iron", "golden", "diamond"))
    resources["data/magistuarmory/tags/item/native_heraldry_targets.json"] = {
        "replace": False, "values": sorted(targets)
    }
    resources["data/epic-knights/recipe/heraldry_recipes.json"] = {
        "type": "minecraft:crafting_shapeless",
        "ingredients": [{"tag": "magistuarmory:native_heraldry_targets"}, {"tag": "minecraft:banners"}],
        "result": {"id": "magistuarmory:wood_heatershield", "count": 1},
    }
    decoration_ids = {item for item in known if item.endswith("_decoration")}
    armor_ids = {"magistuarmory:" + name for name in re.findall(r'id:\s*"([^"]+)",\s*slot:\s*"(?:head|chest)"', armor)}
    armor_ids.update("minecraft:" + material + "_" + piece for material in
                     ("leather", "chainmail", "copper", "iron", "golden", "diamond", "netherite")
                     for piece in ("helmet", "chestplate"))
    for name, values in (("native_decoration_items", decoration_ids), ("native_decoration_targets", armor_ids)):
        resources[f"data/magistuarmory/tags/item/{name}.json"] = {"replace": False, "values": sorted(values)}
    resources["data/epic-knights/recipe/armor_decoration_recipes.json"] = {
        "type": "minecraft:crafting_shapeless",
        "ingredients": [{"tag": "magistuarmory:native_decoration_targets"}, {"tag": "magistuarmory:native_decoration_items"}],
        "result": {"id": "magistuarmory:stechhelm", "count": 1},
    }
    removable = armor_ids | targets | {"minecraft:shield", "magistuarmory:corruptedroundshield"}
    removable.update("magistuarmory:" + name for name in re.findall(r'id:\s*"([^"]+)"', armor))
    removable.update(item for item in known if item.split(":", 1)[1].split("_", 1)[-1] in
                     {"heatershield", "target", "buckler", "rondache", "tartsche", "ellipticalshield", "roundshield", "pavese", "kiteshield"})
    removable.update("minecraft:" + material + "_" + piece for material in
                     ("leather", "chainmail", "copper", "iron", "golden", "diamond", "netherite")
                     for piece in ("leggings", "boots"))
    resources["data/magistuarmory/tags/item/native_decoration_removal_targets.json"] = {
        "replace": False, "values": sorted(removable)
    }
    resources["data/epic-knights/recipe/decoration_remove_recipes.json"] = {
        "type": "minecraft:crafting_shapeless",
        "ingredients": [{"tag": "magistuarmory:native_decoration_removal_targets"}],
        "result": {"id": "magistuarmory:medieval_bag", "count": 1},
    }


def main(jar):
    if hashlib.sha1(jar.read_bytes()).hexdigest() != SHA1:
        raise SystemExit("Expected the exact NeoForge 26.3 Epic Knights 10.18 jar")
    known = registered_ids()
    output = ROOT / "resources"
    resources = {}
    with ZipFile(jar) as archive:
        for entry in archive.namelist():
            if not re.fullmatch(r"data/(?:magistuarmory|c|minecraft)/(?:recipe|loot_table|tags/item|banner_pattern|tags/banner_pattern|villager_trade|tags/villager_trade)/[a-z0-9_/]+\.json", entry):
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
            elif "/villager_trade/" in entry and "/tags/" not in entry:
                if any(s.startswith("magistuarmory:") and s not in known for s in strings(data)):
                    continue
            elif "/banner_pattern/" in entry or "/tags/villager_trade/" in entry:
                # These IDs refer to their own registries rather than items.
                pass
            elif any(s.startswith("magistuarmory:") and s not in known for s in strings(data)):
                continue
            resources[entry] = data
    add_heraldry(resources, known)
    pattern_items = sorted(item for item in known if item.endswith("_pattern"))
    loom_tag = resources.setdefault("data/minecraft/tags/item/loom_patterns.json",
                                    {"replace": False, "values": []})
    loom_tag["values"] = sorted(set(loom_tag["values"]) | set(pattern_items))
    # Preserve only trade tag references whose definitions were imported.
    trade_ids = {entry.split("/")[1] + ":" + entry.split("/villager_trade/", 1)[1][:-5]
                 for entry in resources if "/villager_trade/" in entry and "/tags/" not in entry}
    for entry, data in resources.items():
        if "/tags/villager_trade/" in entry:
            data["values"] = [v for v in data["values"] if v in trade_ids]
    # Forge conventional aliases are absent from a standalone vanilla-compatible server.
    for tag, item in {
        "ingots/iron": "iron_ingot", "ingots/gold": "gold_ingot",
        "ingots/copper": "copper_ingot", "gems/diamond": "diamond",
        "ingots/netherite": "netherite_ingot",
    }.items():
        resources.setdefault(f"data/c/tags/item/{tag}.json", {"replace": False, "values": ["minecraft:" + item]})
    # Never emit recipes requiring conventional tags that this local pack does not provide.
    tags = {
        "#" + entry.split("/")[1] + ":" + entry.split("/tags/item/", 1)[1][:-5]
        for entry, data in resources.items()
        if "/tags/item/" in entry and data["values"]
    }
    for entry in list(resources):
        if "/recipe/" in entry and any(
            s.startswith(("#c:", "#magistuarmory:")) and s not in tags
            for s in strings(resources[entry])
        ):
            del resources[entry]
        elif "/recipe/" in entry:
            normalize_recipe_tags(resources[entry])
    for entry, data in resources.items():
        dest = output / entry
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    for category in ("recipe", "loot_table", "tags/item", "banner_pattern", "tags/banner_pattern",
                     "villager_trade", "tags/villager_trade"):
        print(f"{category}: {sum('/' + category + '/' in name for name in resources)}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python prepare-resources.py <Epic Knights 10.18 NeoForge jar>")
    main(Path(sys.argv[1]))
