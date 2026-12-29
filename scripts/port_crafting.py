"""Build server scenarios from release recipes and track every skipped case."""

import json
import re
from collections import Counter
from pathlib import Path
from typing import NamedTuple

from port_cooking import cooking_steps, station

ID = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
TYPES = {"minecraft:crafting_shaped", "minecraft:crafting_shapeless"}


def item(value):
    if (not isinstance(value, str) or not ID.fullmatch(value)
            or any(not part or part.endswith(".") for part in value.replace(":", "/").split("/"))):
        raise ValueError(f"expected a namespaced item, got {value!r}")
    return value


def ordinary_ingredient_spec(value):
    """Validate one item/tag choice without resolving an unselected tag."""
    if isinstance(value, dict) and value.keys() == {"tag"}:
        return "#" + item(value["tag"])
    if isinstance(value, dict) and value.keys() == {"item"}:
        # The old object spelling denotes a literal item, never a live tag.
        # Only the standalone "#namespace:path" or explicit tag field does.
        return item(value["item"])
    if isinstance(value, str) and value.startswith("#"):
        return "#" + item(value[1:])
    return item(value)


def ingredient(value, tags, chain=(), *, avoid=()):
    if isinstance(value, list) and value:
        # The selected witness does not establish support for hidden custom
        # predicates. Refuse an unqualified union before selecting any arm.
        for index, choice in enumerate(value, 1):
            try:
                ordinary_ingredient_spec(choice)
            except ValueError as error:
                raise ValueError(f"unsupported ingredient union choice {index}: {error}") from error
        value = next((v for v in value if isinstance(v, str) and v not in avoid), value[0]) if avoid else value[0]
    value = ordinary_ingredient_spec(value)
    if not value.startswith("#"):
        return value
    tag = value[1:]
    if tag in chain or len(chain) >= 32:
        raise ValueError(f"recursive or deep item tag {tag}")
    if tag not in tags:
        raise ValueError(f"supply --ingredient {tag}=<item>")
    return ingredient(tags[tag], tags, (*chain, tag), avoid=avoid)


def crafting_grid(value):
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
        grid = {row * 3 + col: keys[symbol]
                for row, line in enumerate(rows) for col, symbol in enumerate(line) if symbol != " "}
    else:
        inputs = value.get("ingredients")
        if not isinstance(inputs, list) or not 1 <= len(inputs) <= 9:
            raise ValueError("expected up to nine crafting ingredients")
        grid = dict(enumerate(inputs))
    if not grid:
        raise ValueError("empty crafting grid")
    return grid


def recipe(value, tags):
    grid = {slot: ingredient(v, tags) for slot, v in crafting_grid(value).items()}
    return grid, *simple_result(value)


def simple_result(value):
    result = value.get("result")
    if (not isinstance(result, dict) or result.keys() - {"id", "item", "count"}
            or len(result.keys() & {"id", "item"}) != 1):
        raise ValueError("expected a single output ID without components")
    count = result.get("count", 1)
    if type(count) is not int or not 1 <= count <= 99:
        raise ValueError("invalid result count")
    return item(result.get("id", result.get("item"))), count


def stonecut_result(value):
    if not isinstance(value, dict) or value.get("type") != "minecraft:stonecutting":
        raise ValueError("choose a stonecutting recipe")
    if "count" in value:
        raise ValueError("ambiguous stonecutting counts")
    return simple_result(value)


def select_recipe(recipe_id):
    # Wait for a reply from the live menu before taking the result.
    return [
        f'bot menu-cmd polymorph transfer {{menu}} "{recipe_id}"',
        "bot cmd polymorph list",
        r"await-all 5 ^\[bot\] did: menu-cmd polymorph transfer "
        rf"&& ^\[bot\] chat: .*\({re.escape(recipe_id)}\)$",
    ]


def smithing_steps(cases, polymorph=False):
    # Three input slots and one result precede the player's inventory.
    for index, case in enumerate(cases):
        if index and polymorph:
            yield "wait 2"
        yield from ["", f'# {case["path"]}', "cmd clear crafter",
                    "cmd item replace entity crafter hotbar.8 with minecraft:barrier"]
        for slot, stack in enumerate(case["inputs"]):
            yield f"cmd item replace entity crafter inventory.{slot} with {stack}"
        if polymorph:
            yield ('await-cmd 10 ^Test passed && execute if block 4 152 3 minecraft:smithing_table '
                   'if entity @a[name=crafter,nbt={Inventory:[{Slot:8b,id:"minecraft:barrier"}]}]')
        yield "bot use 4 152 3 north"
        yield "bot expect inventory-within 10 slot 39 minecraft:barrier 1"
        for slot in range(3):
            yield f"bot inventory-click {slot + 4} left"
            yield f"bot inventory-click {slot} left"
        if polymorph:
            yield from select_recipe(case["recipe"])
        yield "bot inventory-click 3 left"
        yield "bot inventory-click 13 left"
        # Custom items look like their carriers on the wire. Ask the server for the real stack.
        result = f'{{Slot:18b,id:"{case["output"]}",count:{case["count"]}}}'
        yield f"await-cmd 5 ^Test passed && execute if entity @a[name=crafter,nbt={{Inventory:[{result}]}}]"
        for slot in range(3):
            yield f"bot expect inventory-within 5 slot {slot} minecraft:air 0"
        yield "bot inventory-close"
        yield r"await 10 \[bot\] did: inventory-close"


def cutting_steps(cases):
    groups = {}
    for case in cases:
        groups.setdefault(case["input"], []).append(case)
    # One stack feeds up to 27 choices. Each result gets its own empty player slot.
    for source, choices in groups.items():
        for start in range(0, len(choices), 27):
            batch = choices[start:start + 27]
            yield from [
                "", "cmd clear crafter",
                "cmd item replace entity crafter hotbar.8 with minecraft:barrier",
                f"cmd item replace entity crafter inventory.0 with {source} {len(batch)}",
                "bot use 4 152 3 north",
                "bot expect inventory-within 10 slot 37 minecraft:barrier 1",
                "bot inventory-click 2 shift-left",
                f"bot expect inventory-within 5 slot 0 {source} {len(batch)}",
            ]
            stacks = []
            for slot, case in enumerate(batch):
                output, count = case["output"], case["count"]
                yield from [
                    f'# {case["path"]}', f"bot stonecut {output} {count}",
                    f"bot expect inventory-within 3 slot 1 {output} {count}",
                    "bot inventory-click 1 left", f"bot inventory-click {slot + 2} left",
                ]
                stacks.append(f'{{Slot:{slot + 9}b,id:"{output}",count:{count}}}')
            yield "bot expect inventory-within 5 slot 0 minecraft:air 0"
            yield "bot inventory-close"
            yield r"await 10 \[bot\] did: inventory-close"
            yield ('await-cmd 5 ^Test passed && execute if entity @a[name=crafter,nbt={Inventory:['
                   + ",".join(stacks) + "]}]")


def tag_examples(port, registry="item", *, alternatives=False, dependencies=()):
    from port_jar import local_data, reason, resource_items, safe_path, tag_member
    # The first concrete member supplies one test input, not an assertion that
    # every variant of that tag works. Explicit examples override the defaults.
    assets = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets"
    roots = [assets / "datapack/data", assets / "conventional_tags/data"]
    tags = {}

    def add_example(tag, path):
        data = json.loads(path.read_text(encoding="utf-8-sig"))
        if isinstance(data, dict) and isinstance(data.get("values"), list) and data["values"]:
            # Loader tags often put an optional cross-mod tag before a direct fallback.
            members = [v for v in data["values"] if isinstance(v, str)]
            if registry == "fluid":
                members.sort(key=lambda v: ":flowing_" in v)
            if members:
                tags[tag] = members if alternatives else members[0]

    for root in roots:
        for directory in (registry, registry + "s"):
            for path in root.glob(f"*/tags/{directory}/**/*.json"):
                ns, _, _, *parts = path.relative_to(root).parts
                add_example(f"{ns}:{'/'.join(parts)[:-5]}", path)
    # The user-selected port may contain links/junctions. Use the same
    # guarded inventory as import and only traverse this tag registry.
    for name, path in local_data(port, tag_registry=registry).items():
        ns, _, _, tail = name[:-5].split("/", 3)
        add_example(f"{ns}:{tail}", safe_path(path))
    # Consult the exact staged dependency archives for missing examples. Never
    # copy dependency tags into the add-on or assume an optional member exists.
    for dep in dependencies:
        for name, (value, _) in resource_items(dep.data, "tags", section=registry):
            if name in dep.issues:
                continue
            if reason(name, value, set()):
                continue
            ns, _, _, path = name[:-5].split("/", 3)
            tag = f"{ns}:{path}"
            if tag in tags:
                continue
            members = [key for key, required in map(tag_member, value["values"]) if required]
            if registry == "fluid":
                members.sort(key=lambda v: ":flowing_" in v)
            if members:
                tags[tag] = members if alternatives else members[0]
    return tags


def case_inputs(commands):
    # Match both the exact input cells and the two expected result queries.
    # A retry may add Polymorph, so the selection commands can differ.
    return [line for line in commands if line.startswith(("cmd item replace", "await-cmd "))]


def previous_run(path):
    """Read scenario.ps1's console transcript, never commands to replay."""
    if path.stat().st_size > 128 << 20:
        raise ValueError("scenario transcript exceeds 128 MiB")
    raw = path.read_bytes()
    encoding = "utf-16" if raw.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig"
    log = raw.decode(encoding).replace("\r\n", "\n")
    header, *blocks = log.split("\n> cmd clear crafter\n")
    end = re.search(r"\n> bot quit\n> stop\n(\d+) check\(s\) failed; log: [^\n]+\s*\Z", log)
    if (not blocks or not end or "\n  FAIL:" in header
            or int(end[1]) != log.count("\n  FAIL:") or "no successful acknowledgement" in log):
        raise ValueError("expected a completed failed crafting run, including setup and bot acknowledgements")
    results = []
    for block in blocks:
        lines = block.splitlines()
        if "  ok: [bot] did: inventory-close" not in lines:
            raise ValueError("incomplete crafting case in transcript")
        commands = [line[2:] for line in lines if line.startswith("> ")]
        results.append((case_inputs(commands), any(line.startswith("  FAIL:") for line in lines)))
    return results


def opening(mods):
    if not all(re.fullmatch("[a-z][a-z0-9_-]*", name) for name in mods):
        raise ValueError("invalid package name")
    return [
        "mods " + " ".join(f"target/mods/{mod}.mmc" for mod in mods),
        "start", "cmd difficulty peaceful", "botstart crafter",
        r"await 60 \[bot\] joined as crafter", "bot physics manual",
        "cmd tp crafter 4.5 152 2.5 0 0", r"await 30 \[bot\] teleported to .*4\.5.*152\.0.*2\.5",
        "await-cmd 45 ^Test passed$ && execute if loaded 4 152 3",
    ]


MAX_CRAFTS = 4096


def crafting_cases(name, value, tags, loader):
    """Vary one ingredient at a time with the same choices as the release probe."""
    if loader is None:
        grid, output, count = recipe(value, tags)
        return [(grid, None)], output, count, None

    import port_recipe_shapes as shapes
    from port_recipe_probe import alternatives, ingredient_choices

    kind = value.get("type") if isinstance(value, dict) else None
    serializer = kind if isinstance(kind, str) and kind in shapes.WRAPPED else None
    layout = shapes.sample(value) if serializer else value
    specs = {slot: alternatives(spec) for slot, spec in crafting_grid(layout).items()}
    output, count = simple_result(layout)
    recolor = output if serializer == shapes.RECOLOR else None
    review = []
    choices = dict(ingredient_choices(tuple(specs.values()), loader, name, review, recolor=recolor))
    if review:
        raise ValueError(review[0]["reason"])

    # Keep local examples and explicit overrides. Loader-only tags can use
    # their first required member as the baseline.
    examples = {spec: items[0] for spec, items in choices.items() if items}
    grid = {}
    for slot, spec in specs.items():
        first = spec.split(",", 1)[0]
        if first.startswith("#") and first[1:] not in tags and spec in examples:
            stack = examples[spec]
        else:
            stack = ingredient(first, tags)
        if slot == 0 and stack == recolor:
            if spec not in examples:
                raise ValueError("recoloring needs a different input color")
            stack = examples[spec]
        grid[slot] = stack
    grids = [(grid, None)]
    for spec, items in choices.items():
        for choice in items:
            sample = {i: choice if specs[i] == spec else stack for i, stack in grid.items()}
            if sample != grid:
                grids.append((sample, {"ingredient": spec, "choice": choice}))
            if len(grids) > MAX_CRAFTS:
                raise ValueError(f"more than {MAX_CRAFTS} crafting cases, narrow the selection")
    return grids, output, count, serializer


class CraftMenu(NamedTuple):
    player: int  # first player slot in the open menu
    cells: tuple
    result: int
    open: tuple


# These are trusted native menu routes. A release supplies recipe data only.
# Install a fresh upgrade for each case so a bucket or tool left in a saved
# matrix cannot change the next recipe.
TABLE = CraftMenu(10, tuple(range(1, 10)), 0, ("bot use 4 152 3 north",))
FEEDER = CraftMenu(54, (0, 1, 2, 9, 10, 11, 18, 19, 20), 13, (
    "bot hotbar 7", "bot use 4 152 3 north",
    "bot expect inventory-within 10 slot 47 minecraft:crafting_table 1",
    "bot inventory-click 47 left", "bot expect inventory-within 10 slot 47 minecraft:lime_dye 1",
))
CRAFT_MENUS = {
    "storagenetwork-crafter": FEEDER,
    "sophisticated-storage": CraftMenu(54, (10, 11, 12, 19, 20, 21, 28, 29, 30), 14, (
        "cmd setblock 4 152 3 minecraft:air",
        "cmd setblock 4 152 3 sophisticatedstorage:barrel[facing=north]",
        "cmd item replace entity crafter hotbar.0 with sophisticatedstorage:crafting_upgrade",
        "bot expect inventory-within 10 slot 36 sophisticatedstorage:crafting_upgrade 1",
        'await-cmd 10 ^Test passed$ && execute if block 4 152 3 sophisticatedstorage:barrel if data entity crafter Inventory[{Slot:0b,id:"sophisticatedstorage:crafting_upgrade"}]',
        "bot hotbar 0", "bot use 4 152 3 north",
        'await-cmd 10 ^Test passed$ && execute if data block 4 152 3 UpgradeItems[{Slot:0b,id:"sophisticatedstorage:crafting_upgrade"}]',
        "bot use 4 152 3 north", "bot expect inventory-within 10 menu 72",
        "bot inventory-click 33 left", "bot expect inventory-within 10 menu 90",
    )),
    "sophisticated-backpacks": CraftMenu(54, (0, 1, 2, 9, 10, 11, 18, 19, 20), 13, (
        "cmd item replace entity crafter hotbar.0 with sophisticatedbackpacks:netherite_backpack",
        "cmd item replace entity crafter hotbar.1 with sophisticatedbackpacks:crafting_upgrade",
        'await-cmd 10 ^Test passed$ && execute if data entity crafter Inventory[{Slot:1b,id:"sophisticatedbackpacks:crafting_upgrade"}]',
        "bot hotbar 0", "bot use-item main", "bot expect inventory-within 10 menu 90",
        "bot inventory-click 49 left", "bot expect inventory-within 10 slot 45 minecraft:arrow 1",
        "bot inventory-click 82 shift-left", "bot expect inventory-within 10 slot 10 minecraft:crafting_table 1",
        "bot inventory-click 10 left", "bot expect inventory-within 10 slot 14 minecraft:gray_dye 1",
    )),
    "storagenetwork": CraftMenu(54, (28, 29, 30, 37, 38, 39, 46, 47, 48), 41, (
        "bot use 4 152 3 north", "bot expect inventory-within 10 menu 90",
    )),
}
CRAFT_MARKER = "minecraft:barrier"


def feeder_steps(grid, output, count, menu):
    """Keep the player's examples and spend an independent copy from network storage."""
    steps = [
        "cmd setblock 4 152 5 minecraft:air",
        "cmd setblock 4 152 3 minecraft:air",
        "cmd setblock 4 152 4 minecraft:air",
        "cmd setblock 4 153 4 minecraft:barrel",
        "cmd setblock 4 152 4 minecraft:crafter[orientation=up_north]",
        "cmd setblock 4 152 3 storagenetwork:process_kabel[south=inventory,east=cable]",
    ]
    for slot, stack in grid.items():
        steps.append(f"cmd item replace block 7 152 3 container.{slot} with {stack}")
    steps.append("await-cmd 10 ^Test passed$ && execute if block 4 152 3 storagenetwork:process_kabel "
                 "if block 4 152 4 minecraft:crafter if data block 7 152 3 Items[0]")
    steps.extend([*menu.open, f"bot expect inventory-within 10 slot {menu.player + 35} minecraft:barrier 1"])
    for slot, stack in grid.items():
        source, cell = menu.player + slot, menu.cells[slot]
        steps.extend([f"bot inventory-click {source} left", f"bot inventory-click {cell} left",
                      f"bot expect inventory-within 10 slot {cell} {stack} 1",
                      f"bot expect cursor {stack} 1", f"bot inventory-click {source} left",
                      f"bot expect inventory-within 10 slot {source} {stack} 1"])
    steps.extend([f"bot expect inventory-within 10 slot {menu.result} {output} {count}",
                  "bot inventory-click 41 left", "bot inventory-close", r"await 15 \[bot\] did: inventory-close",
                  r"await-cmd 20 following block data: \[\]$ && data get block 7 152 3 Items"])
    for slot in range(9):
        if slot in grid:
            match = f'Slot:{slot}b,id:"{grid[slot]}",count:1'
            test = f'if data block 4 152 4 Items[{{{match}}}] if data entity crafter Inventory[{{Slot:{slot+9}b,id:"{grid[slot]}",count:1}}]'
        else:
            test = f'unless data block 4 152 4 Items[{{Slot:{slot}b}}]'
        steps.append(f"await-cmd 10 ^Test passed$ && execute {test}")
    steps.extend([
        "await-cmd 10 ^Test passed$ && execute unless data block 4 153 4 Items[0]",
        "cmd setblock 4 152 5 minecraft:redstone_block",
        f'await-cmd 10 ^Test passed$ && execute if data block 4 153 4 Items[{{Slot:0b,id:"{output}",count:{count}}}]',
        "await-cmd 10 following block data: 0$ && data get block 4 152 3 storagenetwork_filter.process.pending",
        "cmd item replace block 4 153 4 container.0 with minecraft:air",
    ])
    return steps


def crafting_steps(name, grid, output, count, recipe_id, polymorph, menu=TABLE, *, debit=None):
    steps = ["", f"# {name}", "cmd clear crafter",
             f"cmd item replace entity crafter hotbar.8 with {CRAFT_MARKER}"]
    for slot, stack in grid.items():
        steps.append(f"cmd item replace entity crafter inventory.{slot} with {stack}")
    if menu is FEEDER:
        return steps + feeder_steps(grid, output, count, menu)
    steps.extend(menu.open)
    steps.append(f"bot expect inventory-within 10 slot {menu.player + 35} minecraft:barrier 1")
    for slot in grid:
        steps.extend([f"bot inventory-click {menu.player + slot} left",
                      f"bot inventory-click {menu.cells[slot]} left"])
    if polymorph:
        steps.extend(select_recipe(recipe_id))
    if menu is not TABLE:
        steps.append(f"bot expect inventory-within 10 slot {menu.result} {output} {count}")
    steps.append(f"bot inventory-click {menu.result} left")
    if menu is not TABLE:
        # One copy per cell, no refill source. Wait for the server's result
        # action to clear the preview as well as delivering the cursor.
        steps.extend([f"bot expect inventory-within 10 cursor {output} {count}",
                      f"bot expect inventory-within 10 slot {menu.result} minecraft:air 0",
                      rf"await 15 ^\[bot\] expect inventory ok slot {menu.result} air 0$"])
    steps.append(f"bot inventory-click {menu.player + 9} left")
    if menu is not TABLE:
        steps.extend([f"bot expect inventory-within 10 slot {menu.player + 9} {output} {count}",
                      rf"await 15 ^\[bot\] expect inventory ok slot {menu.player + 9} "])
    # A stock client sees a carrier for custom items. Query the real stack on
    # the server and require it in a slot that held none of the ingredients.
    steps.extend([
        'await-cmd 10 ^Test passed && execute if entity @a[name=crafter,nbt={Inventory:['
        f'{{Slot:18b,id:"{output}"}}]}}]',
        f"await-cmd 10 ^Found {count} matching item && clear crafter {output} 0",
        "bot inventory-close", r"await 10 \[bot\] did: inventory-close",
    ])
    if debit is not None:
        # Closing the menu returns the remaining grid contents to the player.
        # Count them after the server acknowledges the close, not in a carrier slot.
        from port_craft_debit import checks
        steps.extend(checks(debit, marker=CRAFT_MARKER))
    return steps


def missing_ingredient_steps(name, grid, output, missing):
    """Omit one cell, then require refusal and conservation in an isolated stock table."""
    slots = [slot for slot, stack in grid.items() if stack == missing]
    if not slots:
        return None, []
    if CRAFT_MARKER in grid.values() or output == CRAFT_MARKER:
        raise ValueError("missing-input controls cannot use the harness marker")
    if output in grid.values() or any(not key.startswith("minecraft:") for key in grid.values()):
        raise ValueError("missing-input controls need vanilla ingredients and a distinct result")
    omitted = slots[0]
    incomplete = {slot: key for slot, key in grid.items() if slot != omitted}
    if not incomplete:
        raise ValueError("missing-input control needs at least one remaining ingredient")
    count = dict(Counter(incomplete.values()))
    count.setdefault(missing, 0)
    count[output] = 0
    steps = ["", f"# {name} missing {missing} from cell {omitted}", "cmd clear crafter",
             f"cmd item replace entity crafter hotbar.8 with {CRAFT_MARKER}"]
    for slot, stack in incomplete.items():
        steps.append(f"cmd item replace entity crafter inventory.{slot} with {stack}")
    steps.extend(TABLE.open)
    steps.append(f"bot expect inventory-within 10 slot {TABLE.player + 35} minecraft:barrier 1")
    for slot, stack in incomplete.items():
        steps.extend([f"bot inventory-click {TABLE.player + slot} left",
                      f"bot inventory-click {TABLE.cells[slot]} left",
                      f"bot expect inventory-within 10 slot {TABLE.cells[slot]} {stack} 1"])
    steps.extend([f"bot expect inventory-within 10 slot {TABLE.cells[omitted]} minecraft:air 0",
                  f"bot expect inventory-within 10 slot {TABLE.result} minecraft:air 0",
                  f"bot inventory-click {TABLE.result} left",
                  "bot expect inventory-within 10 cursor minecraft:air 0",
                  "bot inventory-close", r"await 10 \[bot\] did: inventory-close"])
    from port_craft_debit import checks
    steps.extend(checks(dict(inventory_after=count), marker=CRAFT_MARKER))
    return dict(omitted=omitted, ingredient=missing, inputs=incomplete, inventory_after=count,
                scope="isolated incomplete grid; a competing result is a review failure"), steps


def scenario(args, release, names, conditions, *, body_only=False, loader=None):
    mods = [*args.mod, args.port.name]
    target = getattr(args, "craft_at", None)
    menu = CRAFT_MENUS[target] if target else TABLE
    debit_policy = None
    missing = getattr(args, "craft_missing", None)
    if missing:
        missing = item(missing)
    refusal_count = 0
    if getattr(args, "craft_debit", False):
        from port_craft_debit import Remainders
        debit_policy = Remainders(release, args.craft_remainder)
    package = "storagenetwork" if menu is FEEDER else target
    if package and package not in mods:
        mods.insert(0, package)
    pot = getattr(args, "pot", False)
    board = getattr(args, "board", False)
    if pot:
        import port_pot
    if board:
        import port_board
    if (pot or board) and "farmersdelight" not in mods:
        if body_only:
            raise ValueError("Farmer's Delight recipes require farmersdelight.mmc")
        mods.insert(0, "farmersdelight")
    bottling = getattr(args, "bottling", False)
    if bottling:
        import port_bottling
    apply_block = getattr(args, "apply_block", False)
    depot = getattr(args, "depot", False) or apply_block
    mechanical = getattr(args, "mechanical", False)
    smith = getattr(args, "smith", False)
    if (args.basin or bottling or args.grind or args.fan or depot or mechanical) and "create" not in mods:
        mods.insert(0, "create")
    if args.polymorph and "polymorph" not in mods:
        mods.append("polymorph")
    active = None
    if args.filtered_pack:
        root = args.filtered_pack
        if not (root / ".filtered-v1").is_file() or not (root / "data").is_dir():
            raise ValueError("--filtered-pack expects a completed host-filtered pack directory")
        active = root / "data"
    dependencies = getattr(args, "tag_sources", ())
    tags = tag_examples(args.port, alternatives=bool(args.fan or depot or pot or board), dependencies=dependencies)
    if depot:
        import port_depot
    if mechanical:
        import port_mechanical
    if args.grind or args.fan:
        from port_processing import case_for as processing_case
    if args.basin or bottling:
        from port_basin import basin_steps, case_for
        fluid_tags = tag_examples(args.port, "fluid", dependencies=dependencies)
        block_tags = tag_examples(args.port, "block", dependencies=dependencies)
        for assignment in args.fluid:
            key, _, example = assignment.partition("=")
            fluid_tags[item(key)] = item(example)
    for assignment in args.ingredient:
        key, _, example = assignment.partition("=")
        tags[item(key)] = item(example)
        if args.basin:
            block_tags[key] = example
    if board:
        competing = port_board.dependency_inputs(dependencies, tags)
    aliases = {}
    for assignment in args.item_alias:
        key, _, mapped = assignment.partition("=")
        if key in aliases or key == mapped:
            raise ValueError(f"duplicate or redundant input alias: {key}")
        aliases[item(key)] = item(mapped)
    used = set()
    lines = [] if body_only else opening(mods)
    lines.extend([
        "cmd fill 3 151 1 5 151 4 minecraft:stone",
        "cmd fill 3 152 1 5 154 4 minecraft:air",
    ])
    if menu is FEEDER:
        lines.extend(["cmd fill 4 152 3 7 154 5 minecraft:air",
                      "cmd setblock 7 152 3 minecraft:barrel",
                      "cmd setblock 6 152 3 storagenetwork:storage_kabel[east=inventory,west=cable]",
                      "cmd setblock 5 152 3 storagenetwork:master"])
    elif target == "storagenetwork":
        lines.extend(["cmd setblock 4 152 3 storagenetwork:request",
                      "cmd setblock 5 152 3 storagenetwork:master",
                      "await-cmd 10 ^Test passed$ && execute if block 5 152 3 storagenetwork:master"])
    elif not (target or args.cook or args.basin or bottling or args.grind or args.fan or depot or mechanical or pot or board):
        table = "smithing_table" if smith else "stonecutter" if args.stonecut else "crafting_table"
        lines.append("cmd setblock 4 152 3 minecraft:" + table)
    lines.append("cmd gamemode survival crafter")
    prior = previous_run(args.retry_failed) if args.retry_failed else None
    cases, skipped, matched = [], [], []
    for name in names:
        try:
            if name not in release.data or name.split("/")[1] != "recipe":
                raise ValueError("expected a current recipe")
            if name in release.issues:
                raise ValueError(release.issues[name])
            value = release.data[name][0]
            ns, _, path = name.split("/", 2)
            recipe_id = f"{ns}:{path.removesuffix('.json')}"
            if args.polymorph and len(f'polymorph transfer 255 "{recipe_id}"') > 256:
                raise ValueError("recipe ID is too long for the transfer command")
            if active:
                if not any((active / ns / folder / path).is_file() for folder in ("recipe", "recipes")):
                    raise ValueError("absent from filtered pack")
            elif isinstance(value, dict) and value.keys() & conditions:
                raise ValueError("loader conditions")
            if board or pot or args.basin or bottling or depot or mechanical or args.grind or args.fan:
                if board:
                    case = port_board.case_for(value, tags, competing,
                                               random_outputs=getattr(args, "board_random", False))
                elif pot:
                    case = port_pot.case_for(value, tags)
                    case["recipe"] = item(recipe_id)
                elif args.basin:
                    case = case_for(value, tags, fluid_tags, block_tags,
                                    thermal=getattr(args, "basin_thermal_sources", None))
                elif bottling:
                    case = port_bottling.case_for(value, tags, fluid_tags)
                elif depot:
                    case = port_depot.case_for(value, tags)
                    if apply_block and case["machine"] != "create:item_application":
                        raise ValueError("expected a Create item application")
                elif mechanical:
                    case = port_mechanical.case_for(value, tags)
                else:
                    case = processing_case(value, tags, fan=bool(args.fan))
                if check := getattr(args, "check_item", None):
                    if pot:
                        for key in case["inputs"]:
                            check(key)
                    for field in ("input", "output", "tool", "container"):
                        if field in case:
                            check(case[field])
                    for key in case.get("items", {}):
                        check(key)
                    for product in case.get("products", []):
                        check(product["id"])
                cases.append(dict(path=name, **case))
                continue
            if smith:
                if not isinstance(value, dict) or value.get("type") != "minecraft:smithing_transform":
                    raise ValueError("choose a smithing transform")
                inputs = [ingredient(value.get(k), tags) for k in ("template", "base", "addition")]
                output, count = simple_result(value)
                case = dict(path=name, inputs=inputs, output=output, count=count)
                if args.polymorph:
                    case["recipe"] = recipe_id
                cases.append(case)
                continue
            if args.stonecut or args.cook:
                case = {"path": name}
                if args.cook:
                    block, ticks = station(value)
                    if args.polymorph and block == "campfire":
                        raise ValueError("campfires have no Polymorph menu")
                    case.update(recipe=recipe_id, station=block, ticks=ticks)
                    output, count = simple_result(value)
                else:
                    output, count = stonecut_result(value)
                source = ingredient(value.get("ingredient"), tags)
                case.update(input=source, output=output, count=count)
                if source in aliases:
                    used.add(source)
                    case.update(original_input=source, input=aliases[source])
                cases.append(case)
                continue
            grids, output, count, serializer = crafting_cases(name, value, tags, loader)
            if debit_policy is not None and serializer:
                raise ValueError("crafting debit requires a plain shaped or shapeless recipe")
            if missing and serializer and any(missing in grid.values() for grid, _ in grids):
                raise ValueError("missing-input controls require a plain shaped or shapeless recipe")
            grids = [(grid, variation, debit_policy.expectations(grid, output, count) if debit_policy else None)
                     for grid, variation in grids]
        except ValueError as error:
            if not args.partial:
                raise ValueError(f"{name}: {error}") from error
            skipped.append({"path": name, "reason": str(error)})
            continue
        for grid, variation, debit in grids:
            if loader and len(cases) + len(matched) >= MAX_CRAFTS:
                raise ValueError(f"more than {MAX_CRAFTS} crafting cases, narrow the selection")
            steps = crafting_steps(name, grid, output, count, recipe_id, args.polymorph, menu, debit=debit)
            if prior is not None:
                index = len(cases) + len(matched)
                if index >= len(prior) or prior[index][0] != case_inputs(steps):
                    raise ValueError(f"{name}: inputs or expected results differ from the previous run")
                if not prior[index][1]:
                    matched.append(name)
                    continue
            if args.polymorph and cases:
                # The two player commands each cost 20 ticks on a default server.
                lines.append("wait 2")
            entry = {"path": name, "inputs": grid, "output": output, "count": count}
            if debit is not None:
                entry.update(debit)
            if missing and variation is None:
                refusal, control = missing_ingredient_steps(name, grid, output, missing)
                if refusal is not None:
                    entry["missing_input_control"] = refusal
                    lines.extend(control)
                    refusal_count += 1
            if target:
                entry["menu"] = target
            if variation:
                entry["variation"] = variation
            if serializer:
                entry.update(serializer=serializer, scope="base inputs and output only")
            cases.append(entry)
            lines.extend(steps)
    if missing and not refusal_count:
        raise ValueError(f"no selected stock recipe uses {missing} as a baseline input")
    if prior is not None and len(cases) + len(matched) != len(prior):
        raise ValueError("selection omits cases from the previous run")
    if not cases:
        if body_only:
            return "", [], skipped, matched
        raise ValueError("no supported recipes in selection")
    if unused := aliases.keys() - used:
        raise ValueError(f"unused input aliases: {', '.join(sorted(unused))}")
    if debit_policy:
        debit_policy.check_used(cases)
    if smith:
        lines.extend(smithing_steps(cases, args.polymorph))
    if args.stonecut:
        lines.extend(cutting_steps(cases))
    if args.cook:
        lines.extend(cooking_steps(cases, args.polymorph))
    if pot:
        lines.extend(port_pot.pot_steps(cases))
    if board:
        lines.extend(port_board.board_steps(cases))
    if args.basin:
        lines.extend(basin_steps(cases))
    if bottling:
        lines.extend(port_bottling.steps(cases))
    if apply_block:
        lines.extend(port_depot.application_steps(cases, args.shared_state))
    elif depot:
        lines.extend(port_depot.depot_steps(cases))
    if mechanical:
        lines.extend(port_mechanical.mechanical_steps(cases))
    if args.grind:
        from port_grinding import grinding_steps
        lines.extend(grinding_steps(cases))
    if args.fan:
        from port_fan import fan_steps
        lines.extend(fan_steps(cases))
    if not body_only:
        lines.extend(["bot quit", "stop"])
    return "\n".join(lines) + "\n", cases, skipped, matched
