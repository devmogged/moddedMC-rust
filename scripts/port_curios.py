"""Exercise a single player slot in an isolated Curios and add-on installation."""

from port_crafting import item, opening


def scenario(package, release, names):
    declarations = [name for name in names if "/curios/entities/" in name]
    if len(declarations) != 1:
        raise ValueError("select one Curios player declaration and its item tag")
    declaration = declarations[0]
    slots = release.data[declaration][0]["slots"]
    if len(slots) != 1:
        raise ValueError("multi-slot layouts need a reviewed scenario")
    slot = slots[0]
    tag = f"curios/tags/item/{slot}.json"
    if set(names) != {declaration, tag}:
        raise ValueError(f"select only {declaration} and {tag}")
    items = [item(value) for value in release.data[tag][0]["values"]]
    if not items:
        raise ValueError("empty accessory tag")
    lines = opening(["curios", package])
    lines.extend(["cmd gamemode survival crafter", "cmd clear crafter"])
    for name in items:
        # One Curios row places hotbar slot zero at 9 + 27. Check the server's
        # real item ID on both sides of closing and reopening the menu.
        lines.extend([
            f"# {slot} {name}", f"cmd item replace entity crafter hotbar.0 with {name}",
            f"await-cmd 5 Found 1 matching item && clear crafter {name} 0",
            "bot action curios:open_curios pressed", "wait 0.5",
            "bot inventory-click 36 shift-left", "wait 0.25", "bot inventory-close",
            f"await-cmd 5 No items were found on player crafter && clear crafter {name} 0",
            "bot action curios:open_curios pressed", "wait 0.5",
            "bot inventory-click 0 shift-left", "wait 0.25", "bot inventory-close",
            f"await-cmd 5 Found 1 matching item && clear crafter {name} 0",
            "cmd clear crafter",
        ])
    lines.extend(["bot quit", r"reject (?i)panicked|failed to register|\[bot\] error", "stop"])
    return "\n".join(lines) + "\n", [{"slot": slot, "item": name} for name in items]
