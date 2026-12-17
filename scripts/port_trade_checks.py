"""Generate an ordinary Survival payment and restart for a fixed item-for-emerald offer."""

import re

from port_jar import identifier

VILLAGER = "@e[tag=trade_probe,limit=1]"
JOIN = r"""cmd forceload add 128 128
await-cmd 30 ^Test passed && execute if loaded 134 150 132
botstart tester
await 30 \[bot\] joined as tester"""
END = r"""bot quit
reject-log (?i)panicked|\btrapped\b|failed to register|\[bot\] error
stop"""


def slot(index, item, count):
    check = f"expect inventory-within 10 slot {index} minecraft:{item} {count}"
    return f"bot {check}\n" + rf"await 15 \[bot\] did: {check}$"


def validated(row):
    name, mods, trade = row.get("name"), row.get("mods"), row.get("trade")
    if (row.keys() != {"name", "mods", "trade"} or not isinstance(name, str)
            or not re.fullmatch("[a-z][a-z0-9_-]{0,63}", name) or not identifier(name)
            or not isinstance(mods, list) or len(mods) != 1 or not isinstance(mods[0], str)
            or not re.fullmatch("[a-z][a-z0-9_-]{0,62}", mods[0]) or not identifier(mods[0])
            or not isinstance(trade, dict)
            or trade.keys() - {"config"} != {"profession", "level", "item", "carrier", "count", "max_uses", "xp"}):
        raise ValueError("expected one package and an item-for-emerald trade")
    for key, pattern in (("profession", "[a-z_]+"), ("carrier", "minecraft:[a-z0-9_]+"),
                         ("item", "[a-z0-9_.-]+:[a-z0-9_./-]+"), ("config", r"[a-z][a-z0-9_-]*\.json")):
        if key in trade and (not isinstance(trade[key], str) or len(trade[key]) > 256
                             or not re.fullmatch(pattern, trade[key])):
            raise ValueError(f"invalid trade {key}")
    for key, limit in (("count", 64), ("level", 5), ("max_uses", 2**31 - 1), ("xp", 2**31 - 1)):
        if type(trade[key]) is not int or not 1 <= trade[key] <= limit:
            raise ValueError(f"invalid trade {key}")
    item, carrier = trade["item"], trade["carrier"]
    if (item.startswith("minecraft:") or not all(map(identifier, re.split("[:/]", item)))
            or not identifier(trade.get("config", "default.json"))
            or carrier in {"minecraft:air", "minecraft:emerald", "minecraft:bread"}):
        raise ValueError("expected a custom item with a distinct vanilla carrier")
    return name, mods[0], trade


def trade_checks(row, player_item_checks):
    """The datapack narrows the vanilla sample; it must not supply the mod's offer."""
    name, mod, trade = validated(row)
    item, carrier, count = trade["item"], trade["carrier"], trade["count"]
    model = carrier.split(":")[1]
    header = [f"mods target/mods/{mod}.mmc", f"datapack tests/fixtures/{name}/pool trade-probe"]
    setup = ["start", "cmd gamerule minecraft:spawn_mobs false", JOIN, "cmd gamemode survival tester",
             "bot physics manual", "cmd fill 128 149 128 143 149 143 minecraft:stone",
             "cmd fill 128 150 128 143 164 143 minecraft:air", "cmd tp tester 134.5 150 132.5 0 0",
             r"await 10 \[bot\] teleported to", f"cmd item replace entity tester hotbar.0 with {carrier} {count}",
             f"cmd item replace entity tester hotbar.1 with {item} {count}",
             f"await-cmd 10 ^Found {count} matching item && clear tester {item} 0",
             'cmd summon minecraft:villager 134.5 150 134.5 {NoAI:1b,VillagerData:{type:"minecraft:plains",'
             f'profession:"minecraft:{trade["profession"]}",level:{trade["level"]}}},Tags:["trade_probe"]}}',
             "bot expect entity-within 15 minecraft:villager near 134.5 150 134.5 within 0.25 count 1",
             r"await 18 \[bot\] did: expect entity-within",
             "bot interact minecraft:villager 134.5 150 134.5 main"]
    recipes = f"data entity {VILLAGER} Offers.Recipes"
    test = "await-cmd 15 ^Test passed && execute "
    control = test + f'if {recipes}[{{sell:{{id:"minecraft:bread"}}}}] unless {recipes}'
    inventory = player_item_checks([
        dict(slot=0, item=carrier, before=count, after=count),
        dict(slot=1, item=item, before=count, after=0),
        dict(slot=2, item="minecraft:emerald", before=0, after=1),
    ])
    clean = test + "positioned 134.5 150 132.5 unless entity @e[type=minecraft:item,distance=..5]"

    def offer(uses):
        return (test + f'if {recipes}[{{buy:{{id:"{item}",count:{count}}},sell:{{id:"minecraft:emerald",count:1}},'
                f'uses:{uses},maxUses:{trade["max_uses"]},xp:{trade["xp"]},priceMultiplier:0.05f}}]')

    # Wait for the visible input before testing the result: both payments look identical on the wire.
    pay = [slot(30, model, count), "bot inventory-click 30 left", "bot inventory-click 0 left",
           slot(0, model, count), slot(2, "air", 0), "bot inventory-click 2 left", slot(0, model, count),
           "bot inventory-click 0 left", "bot inventory-click 30 left",
           slot(0, "air", 0), offer(0), slot(31, model, count), "bot inventory-click 31 left", "bot inventory-click 0 left",
           slot(2, "emerald", 1), "bot inventory-click 2 left", "bot inventory-click 32 left", slot(32, "emerald", 1)]
    paid = [inventory["after"], clean, control + "[2]", offer(1)]
    cases = {f"{name}.txt": [*header, *setup, control + "[2]", offer(0), *pay, "bot inventory-close",
                             *paid, END, "", "start", JOIN, *paid, END]}
    if "config" in trade:
        disabled = f"config-file ../fixtures/{name}/disabled.json {mod}/{trade['config']}"
        unchanged = [inventory["before"], clean, control + "[1]"]
        cases[f"{name}-disabled.txt"] = [*header, disabled, *setup, control + "[1]", "bot inventory-close",
                                         *unchanged, END, "", "start", JOIN, *unchanged, END]
    return cases
