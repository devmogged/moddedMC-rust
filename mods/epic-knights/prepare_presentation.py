"""Translate the local 10.18 client assets into the host's resource pack format."""

import json
import re


NAMESPACE = "magistuarmory"
ASSETS = f"assets/{NAMESPACE}"
MODEL = f"{NAMESPACE}:item/"

# These 10.18 keys are global. Give the server pack private copies so that
# installing another mod with e.g. "kgweight" cannot change either tooltip.
TRAITS = (
    "silvertools.hurt", "flamebladed.hurt", "halberd.hurt", "bonusattackreach",
    "slowmovementspeed", "lance.rideronly", "lance.leftclick", "lance.bonusdamage",
    "medieval_bag.rightclick", "armorpiercing", "twohandedi", "twohandedii",
    "kgweight", "maxdamageblock", "twohandedpenalty_1", "twohandedpenalty_2",
    "canbeplacedonground",
)


def write(output, path, contents):
    destination = output / path
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(contents)


def write_json(output, path, value):
    write(output, path, json.dumps(value, separators=(",", ":")).encode("utf-8"))


def status_and_banner_assets(archive, output, extra_textures, equipment_overlays):
    textures = set(extra_textures)
    translations = {"effect.magistuarmory.laceration"}
    for path in archive.namelist():
        if re.fullmatch(r"data/magistuarmory/banner_pattern/[a-z0-9_]+\.json", path):
            translations.add(json.loads(archive.read(path))["translation_key"])
        if path == f"{ASSETS}/textures/mob_effect/laceration.png" or re.fullmatch(
            rf"{ASSETS}/textures/entity/(?:banner|shield)/[a-z0-9_]+\.png", path
        ):
            write(output, path, archive.read(path))
            textures.add(path.removeprefix(ASSETS + "/"))
        if re.fullmatch(rf"{ASSETS}/lang/[a-z_]+\.json", path):
            entries = json.loads(archive.read(path))
            for key in TRAITS:
                if key in entries:
                    entries[f"{NAMESPACE}.{key}"] = entries[key]
            if "effect.laceration" in entries:
                entries["effect.magistuarmory.laceration"] = entries["effect.laceration"]
            if path == f"{ASSETS}/lang/en_us.json":
                # The release registers this decoration without an English name.
                entries.setdefault("item.magistuarmory.cat_ears_decoration", "Cat Ears Decoration")
                translations.update(key for key in entries if key.startswith(f"{NAMESPACE}."))
            write_json(output, path, entries)
    if textures:
        write_json(output, f"{ASSETS}/moddedmc/local_client_assets.json", {
            "textures": sorted(textures),
            "translations": sorted(translations),
            "item_translations": True,
            "equipment_overlays": equipment_overlays,
        })


def baked(path, dye=False):
    result = {"type": "minecraft:model", "model": MODEL + path}
    if dye:
        # ItemTint.calculate returns opaque white (-1) on undyed stacks.
        # 26.3 uses the entire fallback ARGB value, including its alpha.
        result["tints"] = [{"type": "minecraft:dye", "default": -1}]
    return result


def condition(prop, yes, no, **extra):
    return {"type": "minecraft:condition", "property": "minecraft:" + prop,
            "on_true": yes, "on_false": no, **extra}


def ranged_model(item):
    # Release pull thresholds are expressed as a fraction of the native draw.
    bow = item == "longbow"
    prop = "moddedmc:configured_draw" if bow else "minecraft:crossbow/pull"
    charge = {"type": "minecraft:range_dispatch", "property": prop,
              "scale": 1, "fallback": baked(item + "_pulling_0"),
              "entries": [{"threshold": threshold, "model": baked(f"{item}_pulling_{index}")}
                          for index, threshold in enumerate((.65, .9) if bow else (.58, 1), 1)]}
    model = condition("using_item", charge, baked(item))
    if bow:
        return model
    return {"type": "minecraft:select", "property": "minecraft:charge_type", "fallback": model,
            "cases": [{"when": projectile, "model": baked(f"{item}_{suffix}")}
                      for projectile, suffix in (("arrow", "arrow"), ("rocket", "firework"))]}


def item_assets(archive, output, known, decoration_colors):
    available = set(archive.namelist())

    def has_model(path):
        return f"{ASSETS}/models/item/{path}.json" in available

    for identifier in sorted(known):
        item = identifier.removeprefix(NAMESPACE + ":")
        if not has_model(item):
            continue
        source = f"{ASSETS}/items/{item}.json"
        release = json.loads(archive.read(source))["model"] if source in available else {}
        # Vanilla dye handles the release's tint index 0 from the saved stack.
        model = baked(item, bool(release.get("tints")))
        if item in decoration_colors and "tints" in model:
            # A signed opaque ARGB tint keeps fresh decorations free of a
            # synthetic dyed_color component and its extra tooltip.
            model["tints"][0]["default"] = (decoration_colors[item] & 0xffffff) - 0x1000000
        if item in ("longbow", "heavy_crossbow"):
            model = ranged_model(item)
        elif release.get("name") == "magistuarmory:has_plume":
            # KnightItem.getPlumeDecorationInfo selects only the big plume.
            # The alternate model has the same metal overlay on layer 1.
            model = baked(item + "_with_plume")
            model["tints"] = [{"type": "moddedmc:decoration", "decoration": "magistuarmory:big_plume"}]
        elif has_model(item + "_raised"):
            model = condition("custom_model_data", baked(item + "_raised"), model, index=0)
        elif has_model(item + "_blocking"):
            # The layered model importer handles the release shields.
            if release.get("fallback", {}).get("type") == "minecraft:special":
                continue
            model = condition("using_item", baked(item + "_blocking"), model)
        write_json(output, f"{ASSETS}/moddedmc/item_definitions/{item}.json", {"model": model})

    # The host resolves parent and texture dependencies from these local files.
    for path in sorted(available):
        if re.fullmatch(rf"{ASSETS}/(?:models/item/[a-z0-9_/]+\.json|textures/item/[a-z0-9_/]+\.png)", path):
            write(output, path, archive.read(path))


def equipment_assets(archive, output):
    equipment = []
    for path in archive.namelist():
        if match := re.fullmatch(rf"{ASSETS}/equipment/([a-z0-9_]+)\.json", path):
            equipment.append(match[1])
            write(output, path, archive.read(path))
        elif re.fullmatch(rf"{ASSETS}/textures/entity/equipment/[a-z0-9_/]+\.png", path):
            write(output, path, archive.read(path))
    if equipment:
        write_json(output, f"{ASSETS}/moddedmc/local_equipment.json", sorted(equipment))
