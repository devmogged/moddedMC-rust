"""Turn original shaped and shapeless recipes into Survival bot checks."""

import json
import re
from pathlib import Path

ID = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
TYPES = {"minecraft:crafting_shaped", "minecraft:crafting_shapeless"}


def item(value):
    if (not isinstance(value, str) or not ID.fullmatch(value)
            or any(not part or part.endswith(".") for part in value.replace(":", "/").split("/"))):
        raise ValueError(f"expected a namespaced item, got {value!r}")
    return value


def ingredient(value, tags, chain=()):
    if isinstance(value, list) and value:
        value = value[0]
    if isinstance(value, dict) and value.keys() == {"item"}:
        value = value["item"]
    if isinstance(value, dict) and value.keys() == {"tag"}:
        value = "#" + item(value["tag"])
    if not isinstance(value, str) or not value.startswith("#"):
        return item(value)
    tag = item(value[1:])
    if tag in chain or len(chain) >= 32:
        raise ValueError(f"recursive or deep item tag {tag}")
    if tag not in tags:
        raise ValueError(f"supply --ingredient {tag}=<item>")
    return ingredient(tags[tag], tags, (*chain, tag))


def recipe(value, tags):
    if (not isinstance(value, dict) or not isinstance(value.get("type"), str)
            or value["type"] not in TYPES):
        raise ValueError("choose a shaped or shapeless recipe")
    if value["type"] == "minecraft:crafting_shaped":
        rows, keys = value.get("pattern"), value.get("key")
        if (not isinstance(keys, dict) or not isinstance(rows, list) or not 1 <= len(rows) <= 3
                or not all(isinstance(row, str) and 1 <= len(row) <= 3 for row in rows)
                or len({len(row) for row in rows}) != 1 or " " in keys
                or set("".join(rows)) - {" "} != keys.keys()):
            raise ValueError("invalid 3x3 crafting pattern")
        grid = {row * 3 + col: ingredient(keys[symbol], tags)
                for row, line in enumerate(rows) for col, symbol in enumerate(line) if symbol != " "}
    else:
        inputs = value.get("ingredients")
        if not isinstance(inputs, list) or not 1 <= len(inputs) <= 9:
            raise ValueError("expected up to nine crafting ingredients")
        grid = {slot: ingredient(v, tags) for slot, v in enumerate(inputs)}
    result = value.get("result")
    if not grid or not isinstance(result, dict) or result.keys() - {"id", "item", "count"}:
        raise ValueError("expected ingredients and a simple output without components")
    count = result.get("count", 1)
    if type(count) is not int or not 1 <= count <= 99:
        raise ValueError("invalid crafting result count")
    return grid, item(result.get("id", result.get("item"))), count


def tag_examples(port):
    # The first concrete member supplies one test input, not an assertion that
    # every variant of that tag works. Explicit examples override the defaults.
    assets = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets"
    roots = [assets / "datapack/data", assets / "conventional_tags/data", port / "resources/data"]
    tags = {}
    for root in roots:
        for directory in ("item", "items"):
            for path in root.glob(f"*/tags/{directory}/**/*.json"):
                ns, _, _, *parts = path.relative_to(root).parts
                tag = f"{ns}:{'/'.join(parts)[:-5]}"
                data = json.loads(path.read_text(encoding="utf-8-sig"))
                if isinstance(data, dict) and isinstance(data.get("values"), list) and data["values"]:
                    tags[tag] = data["values"]
    return tags


def scenario(args, release, names, conditions):
    mods = [*args.mod, args.port.name]
    if not all(re.fullmatch("[a-z][a-z0-9_-]*", name) for name in mods):
        raise ValueError("invalid package name")
    active = None
    if args.filtered_pack:
        root = args.filtered_pack
        if not (root / ".filtered-v1").is_file() or not (root / "data").is_dir():
            raise ValueError("--filtered-pack expects a completed host-filtered pack directory")
        active = root / "data"
    tags = tag_examples(args.port)
    for assignment in args.ingredient:
        key, _, example = assignment.partition("=")
        tags[item(key)] = item(example)
    lines = [
        "mods " + " ".join(f"target/mods/{mod}.mmc" for mod in mods),
        "start", "cmd difficulty peaceful", "botstart crafter",
        r"await 60 \[bot\] joined as crafter", "bot physics manual",
        "cmd tp crafter 4.5 152 2.5 0 0", r"await 30 \[bot\] teleported to .*4\.5.*152\.0.*2\.5",
        "await-cmd 45 ^Test passed$ && execute if loaded 4 152 3",
        "cmd fill 3 151 1 5 151 4 minecraft:stone",
        "cmd fill 3 152 1 5 154 4 minecraft:air",
        "cmd setblock 4 152 3 minecraft:crafting_table",
        "cmd gamemode survival crafter",
    ]
    cases, skipped = [], []
    for name in names:
        try:
            if name not in release.data or name.split("/")[1] != "recipe":
                raise ValueError("expected a current crafting recipe")
            if name in release.issues:
                raise ValueError(release.issues[name])
            value = release.data[name][0]
            if active:
                ns, _, path = name.split("/", 2)
                if not any((active / ns / folder / path).is_file() for folder in ("recipe", "recipes")):
                    raise ValueError("absent from filtered pack")
            elif isinstance(value, dict) and value.keys() & conditions:
                raise ValueError("loader conditions")
            grid, output, count = recipe(value, tags)
        except ValueError as error:
            if not args.partial:
                raise ValueError(f"{name}: {error}") from error
            skipped.append({"path": name, "reason": str(error)})
            continue
        cases.append({"path": name, "inputs": grid, "output": output, "count": count})
        # One real stack per cell works for unstackable ingredients too. Hotbar slot
        # eight moves to menu slot 45 when the table opens, replacing the offhand.
        lines.extend(["", f"# {name}", "cmd clear crafter",
                      "cmd item replace entity crafter hotbar.8 with minecraft:barrier"])
        for slot, stack in grid.items():
            lines.append(f"cmd item replace entity crafter inventory.{slot} with {stack}")
        lines.extend(["bot use 4 152 3 north",
                      "bot expect inventory-within 10 slot 45 minecraft:barrier 1"])
        for slot in grid:
            lines.extend([f"bot inventory-click {10 + slot} left", f"bot inventory-click {1 + slot} left"])
        # A stock client sees a carrier for custom items. Query the real stack on
        # the server and require it in a slot that held none of the ingredients.
        lines.extend([
            "bot inventory-click 0 left", "bot inventory-click 19 left",
            'await-cmd 10 ^Test passed && execute if entity @a[name=crafter,nbt={Inventory:['
            f'{{Slot:18b,id:"{output}"}}]}}]',
            f"await-cmd 10 ^Found {count} matching item && clear crafter {output} 0",
            "bot inventory-close", r"await 10 \[bot\] did: inventory-close",
        ])
    if not cases:
        raise ValueError("no supported crafting recipes in selection")
    lines.extend(["bot quit", "stop"])
    return "\n".join(lines) + "\n", cases, skipped
