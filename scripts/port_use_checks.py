"""Generate an ordinary vanilla-item use with an exact hand debit and world assertions."""

import re

import port_recovery as recovery
from port_jar import identifier


def use_checks(row):
    """Use the same player, stack and aim for positive, disabled and forced-restart cases."""
    if (row.keys() != {"name", "mods", "load", "prepare", "cells", "use_item"}
            or not all(isinstance(row[k], str) and row[k].strip() for k in ("load", "prepare"))):
        raise ValueError("expected use_item load, preparation and cells")
    mods = recovery.package_line(row)
    name, use = row["name"], row["use_item"]
    if (len(row["mods"]) != 1 or not all(map(identifier, [name, *row["mods"]]))
            or not isinstance(use, dict)
            or use.keys() != {"item", "count", "slot", "marker", "aim", "config", "disabled"}):
        raise ValueError("expected a use_item hand and disabled controls for one package")
    item, count, slot, marker = (use[k] for k in ("item", "count", "slot", "marker"))
    if (not isinstance(item, str) or not re.fullmatch("minecraft:[a-z0-9_]+", item)
            or type(count) is not int or not 1 <= count <= 64
            or type(slot) is not int or not (0 <= slot <= 8 or slot == -106)):
        raise ValueError("expected a vanilla hand stack, hotbar or offhand")
    aim = use["aim"]
    if (not isinstance(aim, list) or len(aim) != 5
            or not all(type(v) in (int, float) and -30_000_000 <= v <= 30_000_000 for v in aim)
            or abs(aim[3]) > 180 or abs(aim[4]) > 90):
        raise ValueError("expected finite xyz, yaw and pitch")
    config, disabled = use["config"], use["disabled"]
    if (not isinstance(config, str) or not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}\.json", config)
            or not identifier(config) or not isinstance(disabled, list) or not 1 <= len(disabled) <= 8
            or not all(isinstance(s, str) and re.fullmatch("[a-z][a-z0-9_-]{0,48}", s)
                       and identifier(s) for s in disabled) or len(set(disabled)) != len(disabled)):
        raise ValueError("expected a config filename and distinct disabled fixture slugs")

    cells = recovery.cell_checks(row["cells"])
    items = [dict(item=item, before=count, after=count - 1, marker=marker, slot=slot)]
    inventory = recovery.player_item_checks(items)
    load = recovery.fixture_steps("load", row["load"])
    setup = recovery.fixture_steps("prepare", row["prepare"])
    x, y, z, yaw, pitch = aim
    move = (f"bot physics manual\ncmd tp tester {x} {y} {z} {yaw} {pitch}\n"
            r"await 10 \[bot\] teleported to")
    target = "weapon.offhand" if slot == -106 else f"hotbar.{slot}"
    give = f"cmd item replace entity tester {target} with {item}[minecraft:custom_data={{Marker:{marker}}}] {count}"
    prepare = f"cmd gamemode survival tester\n{setup}\n{move}\n{give}"
    hand = "off" if slot == -106 else "main"
    trigger = (f"{move}\nbot hotbar {max(slot, 0)}\nbot look {yaw} {pitch}\nbot use-item {hand}")
    delivered = rf"await 10 \[bot\] did: use-item {hand}"
    clean = f"await-cmd 10 ^Test passed && execute positioned {x} {y} {z} unless entity @e[type=minecraft:item,distance=..6]"
    cases = recovery.render(dict(name=name, mods=row["mods"], load=load, prepare=prepare, trigger=trigger,
                                 cells=row["cells"], player_items=items, before=clean, after=clean,
                                 success=f"{delivered}\n{clean}"))
    for control in disabled:
        path = f"{name}-{control}.txt"
        if path in cases:
            raise ValueError("disabled control overlaps a recovery case")
        config_line = f"config-file ../fixtures/{name}/{control}.json {row['mods'][0]}/{config}"
        baseline = [cells["before"], inventory["before"], clean]
        cases[path] = recovery.encode_steps([
            mods, config_line, "start", load, "botstart tester", r"await 30 \[bot\] joined as tester",
            prepare, *baseline, trigger, delivered, "wait 0.5", *baseline, "bot quit", "stop",
            r"reject-log (?i)panicked|failed to commit|failed.*recovery|\[bot\] error:"])
    return cases
