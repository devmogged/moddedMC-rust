"""Build render definitions from the local release's original model layers."""

import json
import os
import re
from pathlib import Path
import subprocess

from prepare_presentation import ASSETS, NAMESPACE, condition, write, write_json


SHIELDS = {
    "buckler": "Buckler", "corruptedroundshield": "CorruptedRoundShield",
    "ellipticalshield": "EllipticalShield", "heatershield": "HeaterShield",
    "kiteshield": "KiteShield", "pavese": "Pavise", "rondache": "Rondache",
    "roundshield": "RoundShield", "target": "Targe", "tartsche": "Tartsche",
}
DECORATIONS = {
    "antlers": "TopDecoration", "bear": "TopDecoration", "big_plume": "BigPlume",
    "bullhorns": "TopDecoration", "cat_ears": "CatEars", "crown": "Crown",
    "demon_horns": "TopDecoration2", "dragon": "TopDecoration", "duck": "TopDecoration",
    "ecranche": "Ecranche", "feathers": "TopDecoration2", "flowercrown": "Flowercrown",
    "gazelle_horns": "TopDecoration", "griffin": "TopDecoration2", "hood": "Hood",
    "horse": "TopDecoration", "lily": "TopDecoration", "lion": "TopDecoration",
    "minicrown": "MiniCrown", "plume_left": "PlumeLeft", "plume_middle": "PlumeMiddle",
    "plume_right": "PlumeRight", "rondel": "Rondel", "spike": "TopDecoration",
    "torse": "Torse", "torse_and_mantle": "TorseAndMantle",
    "two_plumes": "TopDecoration", "unicorn": "TopDecoration", "viking_horns": "TopDecoration",
}
GARMENTS = {"surcoat": "Surcoat", "caparison": "Caparison"}
SPECIAL_ARMOR = {
    "armet": "armor.Armet", "ceremonialarmet": "armor.Armet", "gold_armet": "armor.Armet",
    "barbute": "armor.Barbute", "rustedbarbute": "armor.Barbute",
    "bascinet": "armor.Bascinet", "grand_bascinet": "armor.GrandBascinet",
    "chainmail_helmet": "armor.ConicHelmet", "norman_helmet": "armor.ConicHelmet",
    "rustedchainmail_helmet": "armor.ConicHelmet", "rustednorman_helmet": "armor.ConicHelmet",
    "shishak": "armor.ConicHelmet", "greathelm": "armor.Crusader",
    "rustedgreathelm": "armor.Crusader", "kettlehat": "armor.Kettlehat",
    "rustedkettlehat": "armor.Kettlehat", "maximilian_helmet": "armor.MaximilianHelmet",
    "sallet": "armor.Sallet", "stechhelm": "armor.Stechhelm",
    "wingedhussar_chestplate": "armor.WingedHussarChestplate",
    "crown_decoration": "armor.CrownArmor", "flowercrown_decoration": "decoration.Flowercrown",
    "minicrown_decoration": "decoration.MiniCrown",
}


def armor_slots():
    source = Path(__file__).with_name("src")
    catalog = (source / "armor_catalog.rs").read_text(encoding="utf-8")
    profiles = (source / "release_tool_properties.rs").read_text(encoding="utf-8")
    slots = dict(re.findall(
        r'const ([A-Z][A-Z_0-9]+): \(Piece, &str\) = \(Piece \{ slot: (Head|Chest|Legs|Feet),',
        profiles,
    ))
    entries = re.findall(
        r'Armor::released\("([a-z_0-9]+)",\s*"[^"]+",\s*"[^"]+",\s*armor_pieces::([A-Z_0-9]+)\)',
        catalog,
    )
    if len(entries) != catalog.count("Armor::released(") or len(entries) != len(slots):
        raise ValueError("Epic Knights armor bindings and generated slots do not match")
    if len({item for item, _ in entries}) != len(entries) or {key for _, key in entries} != slots.keys():
        raise ValueError("Epic Knights armor slots must bind each registered item once")
    return {item: slots[key].lower() for item, key in entries}


def client_cache():
    return Path(os.environ.get("MMC_CLIENT_CACHE", Path(__file__).resolve().parents[2] / "cache/client-26.3"))


def export_layers(jar, game):
    metadata = json.loads((game / "26.3.json").read_text(encoding="utf-8"))
    if metadata.get("id") != "26.3":
        raise ValueError("Expected an isolated 26.3 client cache")
    dependencies = [game / "libraries" / entry["downloads"]["artifact"]["path"]
                    for entry in metadata["libraries"] if "artifact" in entry.get("downloads", {})]
    classpath = os.pathsep.join(map(str, [game / "client.jar", jar, *filter(Path.is_file, dependencies)]))
    java_home = os.getenv("JAVA_HOME")
    java = str(Path(java_home) / "bin/java") if java_home else "java"
    classes = {f"item.{name}Model" for name in SHIELDS.values()}
    classes.update(f"decoration.{name}Model" for name in (*DECORATIONS.values(), *GARMENTS.values()))
    classes.update(f"{name}Model" for name in SPECIAL_ARMOR.values())
    classes.update(("armor.DefaultArmorModel", "armor.DefaultLeggingsModel"))
    exporter = Path(__file__).with_name("ExportModelLayers.java")
    return json.loads(subprocess.check_output(
        [java, "-cp", classpath, str(exporter), *sorted(classes)], encoding="utf-8"
    ))


def layered_assets(archive, output, known, layers):
    available = set(archive.namelist())
    textures = set()

    def texture(path):
        filename = f"textures/{path}.png"
        full = f"{ASSETS}/{filename}"
        if full not in available:
            return None
        if filename not in textures:
            write(output, full, archive.read(full))
            textures.add(filename)
        return f"{NAMESPACE}:{filename}"

    def surfaces(plain, painted, masks):
        result = {"plain": texture(plain)}
        if painted and (surface := texture(painted)):
            result["painted"] = surface
        if base := texture(f"{masks}/base"):
            result["base"] = base
            result["patterns"] = {
                path[len(f"{ASSETS}/textures/{masks}/"):-4]: texture(path[len(f"{ASSETS}/textures/"):-4])
                for path in sorted(available)
                if path.startswith(f"{ASSETS}/textures/{masks}/")
                and path.endswith(".png") and not path.endswith("/base.png")
            }
        return result

    def shield(node):
        description = node["model"]
        sprite = description["id"]
        shape = description["location"].split(":")[1]
        material = surfaces(f"entity/{sprite}_nopattern", f"entity/{sprite}_pattern", f"entity/{shape}")
        return {
            "type": "minecraft:special",
            "base": node["base"],
            "model": {"type": "moddedmc:layered_shield",
                      "definition": {"mesh": layers[f"item.{SHIELDS[shape]}Model"], **material}},
        }

    model_blocking_pose = []
    for identifier in sorted(known):
        item = identifier.split(":")[1]
        source = f"{ASSETS}/items/{item}.json"
        if source not in available:
            continue
        release = json.loads(archive.read(source))["model"]
        idle = release.get("fallback", {})
        if idle.get("type") == "minecraft:special" and idle["model"]["type"] == "magistuarmory:heraldry":
            model = condition("using_item", shield(release["entries"][0]["model"]), shield(idle))
            write_json(output, f"{ASSETS}/moddedmc/item_definitions/{item}.json", {"model": model})
        elif release.get("name") == "minecraft:blocking":
            model_blocking_pose.append(identifier)

    worn_meshes = {name: layers[f"decoration.{name}Model"]
                   for name in sorted(set((*DECORATIONS.values(), *GARMENTS.values())))}
    decorations = {}
    for name, model in DECORATIONS.items():
        if f"{NAMESPACE}:{name}_decoration" not in known:
            continue
        entry = {"mesh": model, "texture": texture(f"models/armor/{name}")}
        if overlay := texture(f"models/armor/{name}_overlay"):
            entry["overlay"] = overlay
        decorations[f"{NAMESPACE}:{name}"] = entry

    armor = {}
    for item, slot in armor_slots().items():
        identifier = f"{NAMESPACE}:{item}"
        if identifier in known:
            fallback = "armor.DefaultLeggings" if slot == "legs" else "armor.DefaultArmor"
            name = SPECIAL_ARMOR.get(item, fallback) + "Model"
            worn_meshes[name] = layers[name]
            armor[identifier] = name

    wear = {
        "decoration_key": f"{NAMESPACE}:armor_decoration",
        "meshes": worn_meshes,
        "decorations": decorations,
        "armor": armor,
        "model_blocking_pose": model_blocking_pose,
        "ranged_draw_ticks": {f"{NAMESPACE}:{item}": ticks for item, ticks in (("longbow", 36), ("heavy_crossbow", 50))
                              if f"{NAMESPACE}:{item}" in known},
        "humanoid": {"mesh": GARMENTS["surcoat"], **surfaces(
            "models/armor/surcoat", None, "models/armor/surcoat"
        )},
        "horse": {"mesh": GARMENTS["caparison"], **surfaces(
            "entity/horse/armor/caparison", None, "entity/horse/armor/caparison"
        )},
    }
    write_json(output, f"{ASSETS}/moddedmc/equipment_overlays.json", wear)
    return textures
