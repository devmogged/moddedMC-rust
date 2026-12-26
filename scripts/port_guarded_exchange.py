"""Generate a one-click guarded exchange test with inventory and overflow controls."""

import re


def vent_exchange(package, block, source, empty, filled):
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package")
    for item in (block, source, empty, filled):
        if not re.fullmatch(r"[a-z0-9_-]+:[a-z0-9_/-]+", item) or item == "minecraft:air":
            raise ValueError("expected nonair resource IDs")
    if len({block, source, empty, filled}) != 4:
        raise ValueError("target, source and exchange items must be distinct")

    target, cap, supply = "1031 201 1026", "1031 202 1026", "1031 200 1026"
    nearby = "@e[type=minecraft:item,x=1031,y=201,z=1026,distance=..6]"
    product = f'{{Item:{{id:"{filled}",count:1}}}}'
    drops = nearby[:-1] + f",nbt={product}]"
    def vent(smoke, opened):
        return f"{block}[smoke_type={smoke},spawning_particles={opened},waterlogged=false]"
    def rounds(item, count):
        reply = "^Found " + str(count) + " matching item" if count else "No items were found on player tester"
        return f"await-cmd 10 {reply} && clear tester {item} 0"
    def click(label, hand="main", ack=False):
        use = f"bot use {target} south {hand} 0.5 0.62 1.0"
        receipt = [rf"await 12 ^\[bot\] did: use {target} south {hand} 0.5 0.62 1.0$"] if ack else []
        return [use, *receipt, f"bot cmd say EXCHANGE_{label}",
                f"await 10 executed command /say EXCHANGE_{label}"]
    def block_guard(selector):
        return f"if block {target} {selector}"
    def state(selector):
        return f"await-cmd 10 ^Test passed$ && execute {block_guard(selector)}"
    def held_guard(slot, item, count, marker):
        return ('if data entity tester Inventory'
                f'[{{Slot:{slot}b,id:"{item}",count:{count},components:{{"minecraft:custom_data":{{Marker:{marker}}}}}}}]')
    def held(slot, item, count, marker):
        return f"await-cmd 10 ^Test passed$ && execute {held_guard(slot, item, count, marker)}"
    def mode_guard(mode):
        return f"if entity @a[name=tester,gamemode={mode},limit=1]"
    def no_item(item, slot=None):
        selected = "" if slot is None else f"Slot:{slot}b,"
        return f'unless data entity tester Inventory[{{{selected}id:"{item}"}}]'
    def named(label, *guards):
        return f"await-cmd 10 {label}$ && execute {' '.join(guards)} run say {label}"
    def uuid():
        return r"await-cmd 8 following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+,\s*-?\d+\]$ && data get entity tester UUID"
    def marked(slot, item, marker, count):
        return f"cmd item replace entity tester {slot} with {item}[minecraft:custom_data={{Marker:{marker}}}] {count}"

    result = [
        f"mods target/mods/{package}.mmc", "start",
        "cmd gamerule minecraft:spawn_mobs false", "cmd forceload add 1024 1024 1039 1039",
        f"await-cmd 30 ^Test passed$ && execute if loaded {target}",
        "cmd fill 1028 199 1023 1034 205 1030 minecraft:smooth_stone",
        "cmd fill 1029 200 1024 1033 204 1029 minecraft:air",
        "cmd setblock 1030 200 1026 minecraft:stone",
        "cmd setblock 1032 200 1026 minecraft:stone",
        "cmd setblock 1031 200 1025 minecraft:stone",
        "cmd setblock 1031 200 1027 minecraft:stone",
        f"cmd setblock {supply} {source}", f"cmd setblock {cap} minecraft:stone",
        f"cmd setblock {target} {vent(3, 'false')}", state(vent(3, "false")),
        "botstart tester", r"await 30 \[bot\] joined as tester", "bot physics manual",
        "cmd gamemode survival tester", "cmd tp tester 1031.5 200 1028.5 180 0",
        r"await 15 \[bot\] teleported to .*1031\.5.*1028\.5",
        "cmd clear tester", "bot hotbar 0",
        marked("hotbar.0", empty, 81, 2), marked("weapon.offhand", empty, 82, 2),
        *click("CLOSED"), rounds(empty, 4), rounds(filled, 0),
        f"cmd setblock {cap} minecraft:air", f"cmd setblock {supply} minecraft:smooth_stone",
        state(vent(0, "true")), *click("WRONG_SMOKE"), rounds(empty, 4), rounds(filled, 0),
        f"cmd setblock {target} minecraft:stone", state("minecraft:stone"),
        *click("UNRELATED"), rounds(empty, 4), rounds(filled, 0),
        f"cmd setblock {supply} {source}", f"cmd setblock {target} {vent(3, 'true')}", state(vent(3, "true")),
        marked("hotbar.0", "minecraft:stick", 83, 1), *click("WRONG_ITEM"),
        held(0, "minecraft:stick", 1, 83), held(-106, empty, 2, 82), rounds(filled, 0),
        marked("hotbar.0", empty, 81, 2),
        "# Adventure block interaction is an inventory exchange, not building.",
        "cmd gamemode adventure tester",
        named("VENT_ADVENTURE_REAL_READY", mode_guard("adventure"),
              "if data entity tester {SelectedItemSlot:0}", held_guard(0, empty, 2, 81),
              held_guard(-106, empty, 2, 82), block_guard(vent(3, "true")), no_item(filled)),
        uuid(), *click("ADVENTURE_PAID", ack=True),
        named("VENT_ADVENTURE_REAL_PAID", mode_guard("adventure"), held_guard(0, empty, 1, 81),
              held_guard(-106, empty, 2, 82), block_guard(vent(3, "true")), f"unless entity {nearby}"),
        rounds(empty, 3), rounds(filled, 1), uuid(), "bot quit", "await 15 tester left the game", "stop", "",
        "start", "cmd forceload add 1024 1024 1039 1039",
        f"await-cmd 30 ^Test passed$ && execute if loaded {target}",
        "botstart tester", r"await 30 \[bot\] joined as tester", "bot physics manual", uuid(),
        named("VENT_ADVENTURE_COLD_PAID", mode_guard("adventure"), held_guard(0, empty, 1, 81),
              held_guard(-106, empty, 2, 82), block_guard(vent(3, "true")), f"unless entity {nearby}"),
        rounds(empty, 3), rounds(filled, 1),
        "cmd gamemode survival tester", *click("SURVIVAL"),
        f"await-cmd 10 ^Test passed$ && execute {no_item(empty, 0)}", held(-106, empty, 2, 82),
        rounds(empty, 2), rounds(filled, 2),
        "cmd gamemode creative tester", *click("CREATIVE", "off"),
        f"await-cmd 10 ^Test passed$ && execute {no_item(empty, 0)}", held(-106, empty, 2, 82),
        rounds(empty, 2), rounds(filled, 3),
        state(vent(3, "true")), f"await-cmd 5 ^Test passed$ && execute unless entity {nearby}",
        "cmd gamemode survival tester", "cmd clear tester",
        marked("weapon.offhand", empty, 84, 2), "cmd give tester minecraft:cobblestone 2304",
        rounds("minecraft:cobblestone", 2304), held(-106, empty, 2, 84),
        f"await-cmd 5 ^Test passed$ && execute unless entity {nearby}",
        *click("OVERFLOW", "off"), held(-106, empty, 1, 84), rounds(empty, 1), rounds(filled, 0),
        rounds("minecraft:cobblestone", 2304),
        rf"await-cmd 10 ^Test passed\. Count: 1$ && execute if entity {drops}",
        rf"await-cmd 10 ^Test passed\. Count: 1$ && execute if entity {nearby}",
        state(vent(3, "true")), uuid(), "bot quit", "await 15 tester left the game", "stop", "",
        "start", "cmd forceload add 1024 1024 1039 1039",
        f"await-cmd 30 ^Test passed$ && execute if loaded {target}",
        rf"await-cmd 15 ^Test passed\. Count: 1$ && execute if entity {drops}",
        rf"await-cmd 15 ^Test passed\. Count: 1$ && execute if entity {nearby}",
        "botstart tester", r"await 30 \[bot\] joined as tester", uuid(),
        named("VENT_OVERFLOW_COLD_PAID", mode_guard("survival"), block_guard(vent(3, "true")),
              held_guard(-106, empty, 1, 84), no_item(filled)),
        rounds(empty, 1), rounds("minecraft:cobblestone", 2304),
        rf"await-cmd 10 ^Test passed\. Count: 1$ && execute if entity {drops}",
        rf"await-cmd 10 ^Test passed\. Count: 1$ && execute if entity {nearby}",
        r"reject-log (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit", "stop",
    ]
    return "\n".join(result) + "\n"
