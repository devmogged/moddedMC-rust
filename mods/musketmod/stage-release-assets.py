"""Stage Musket Mod 1.5.4 assets and translate its legacy item overrides for 26.3."""

import argparse
import json
import re
import subprocess
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

PREFIX = "assets/musketmod/"
SOURCE_HEAD = "3b2c268798491182d4da6fdad6a772542d5cfaa4"
GUNS = ("musket", "musket_with_bayonet", "musket_with_scope", "blunderbuss", "pistol")
ITEMS = (*GUNS, "cartridge", "musket_upgrade_smithing_template")
PROPERTIES = tuple(f"musketmod:{name}" for name in ("aiming", "loading", "loaded"))


def read_assets(source):
    if source.is_dir():
        head = subprocess.check_output(
            ["git", "-C", str(source), "rev-parse", "HEAD"], text=True
        ).strip()
        if head != SOURCE_HEAD:
            raise ValueError("expected the cached NeoForge 1.5.4 source commit")
        # Read committed assets, so local source edits cannot leak into the pack.
        directory = "src/main/resources/" + PREFIX
        names = subprocess.check_output(
            ["git", "-C", str(source), "ls-tree", "-r", "--name-only", head, directory], text=True
        ).splitlines()
        return {
            name.removeprefix("src/main/resources/"): subprocess.check_output(
                ["git", "-C", str(source), "show", f"{head}:{name}"]
            )
            for name in names
        }
    with ZipFile(source) as archive:
        assets = {}
        for entry in archive.infolist():
            if entry.is_dir() or not entry.filename.startswith(PREFIX):
                continue
            if entry.filename in assets or entry.file_size > 8 * 1024 * 1024:
                raise ValueError(f"duplicate or oversized release asset: {entry.filename}")
            assets[entry.filename] = archive.read(entry)
        return assets


def model_node(model):
    return {"type": "minecraft:model", "model": model}


def item_model(name, overrides):
    """Legacy overrides select the last matching rule; preserve that precedence."""
    for rule in overrides:
        if (not rule["predicate"] or set(rule["predicate"]) - set(PROPERTIES)
                or any(value != 1 for value in rule["predicate"].values())
                or not rule["model"].startswith("musketmod:item/")):
            raise ValueError(f"unexpected 1.5.4 item override: {rule}")

    def branch(index, active):
        if index == len(PROPERTIES):
            selected = f"musketmod:item/{name}"
            for rule in overrides:
                if set(rule["predicate"]).issubset(active):
                    selected = rule["model"]
            return model_node(selected)
        prop = PROPERTIES[index]
        yes = branch(index + 1, active | {prop})
        no = branch(index + 1, active)
        if yes == no:
            return yes
        return {"type": "minecraft:condition", "property": prop, "on_true": yes, "on_false": no}

    return {"model": branch(0, set())}


def convert(assets):
    for name in assets:
        if not re.fullmatch(r"assets/musketmod/[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*", name) or any(
            part in (".", "..") for part in name.split("/")
        ):
            raise ValueError(f"invalid release asset: {name}")
    output = dict(assets)
    for name in ITEMS:
        path = PREFIX + f"models/item/{name}.json"
        model = json.loads(assets[path])
        overrides = model.pop("overrides", [])
        if bool(overrides) != (name in GUNS):
            raise ValueError(f"unexpected 1.5.4 model catalog: {name}")
        for rule in overrides:
            target = rule["model"].removeprefix("musketmod:")
            if PREFIX + f"models/{target}.json" not in assets:
                raise ValueError(f"missing override model: {target}")
        output[path] = json.dumps(model, separators=(",", ":")).encode()
        output[PREFIX + f"moddedmc/item_definitions/{name}.json"] = json.dumps(
            item_model(name, overrides), separators=(",", ":")
        ).encode()

    # Do not silently package broken model references or incomplete audio.
    for path, data in assets.items():
        if path.startswith(PREFIX + "models/") and path.endswith(".json"):
            model = json.loads(data)
            parent = model.get("parent", "")
            if parent.startswith("musketmod:") and PREFIX + "models/" + parent.split(":", 1)[1] + ".json" not in assets:
                raise ValueError(f"missing parent: {parent}")
            for texture in model.get("textures", {}).values():
                if texture.startswith("musketmod:") and PREFIX + "textures/" + texture.split(":", 1)[1] + ".png" not in assets:
                    raise ValueError(f"missing texture: {texture}")
    sounds = json.loads(assets[PREFIX + "sounds.json"])
    aliases = json.loads((Path(__file__).parent / "resources" / PREFIX / "sounds.json").read_text(encoding="utf-8"))
    if sounds.keys() != aliases.keys():
        raise ValueError("expected the 1.5.4 sound event catalog")
    for event in sounds.values():
        for sample in event["sounds"]:
            if not isinstance(sample, str) or not sample.startswith("musketmod:"):
                raise ValueError(f"unexpected sound reference: {sample}")
            if PREFIX + "sounds/" + sample.split(":", 1)[1] + ".ogg" not in assets:
                raise ValueError(f"missing audio sample: {sample}")
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="cached NeoForge 1.5.4 JAR or exact release source")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        assets = convert(read_assets(args.source))
        args.output.parent.mkdir(parents=True, exist_ok=True)
        with ZipFile(args.output, "w", compression=ZIP_DEFLATED) as archive:
            for name, data in sorted(assets.items()):
                archive.writestr(name, data)
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
