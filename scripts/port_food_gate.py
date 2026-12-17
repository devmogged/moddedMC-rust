"""Generate a main-hand consumable gate probe across ordinary server restart."""

import argparse
from pathlib import Path
import re

from port_jar import identifier


TEMPLATE = r"""mods @PACKAGES@
start
expect registered content item @ITEM@
cmd difficulty easy
cmd gamerule minecraft:natural_health_regeneration false
cmd gamerule minecraft:spawn_mobs false
cmd tick rate 20
botstart tester
await 35 \[bot\] joined as tester
bot physics manual
cmd tp tester 4.5 152 2.5 0 0
await 30 \[bot\] teleported to .*4\.5.*152\.0.*2\.5
await-cmd 45 ^Test passed$ && execute if loaded 4 152 3
cmd fill 3 151 1 5 151 4 minecraft:stone
cmd fill 3 152 1 5 154 4 minecraft:air
cmd gamemode survival tester
cmd clear tester
cmd effect clear tester
cmd effect give tester minecraft:saturation 1 20 true
await-cmd 8 tester has the following entity data: 20$ && data get entity tester foodLevel
cmd effect clear tester minecraft:saturation
# Main-hand food is refused without the gate effect
cmd item replace entity tester hotbar.0 with @ITEM@ 2
bot hotbar 0
await-cmd 8 ^Test passed$ && execute if data entity tester Inventory[{Slot:0b,id:"@ITEM@",count:2}]
await-cmd 8 ^Test passed$ && execute unless data entity tester active_effects[{id:"@EFFECT@"}]
bot use-item main
await 8 ^\[bot\] did: use-item main$
wait @WAIT@
await-cmd 8 ^Test passed$ && execute if data entity tester Inventory[{Slot:0b,id:"@ITEM@",count:2}]
await-cmd 6 No items were found && clear tester @REMAINDER@ 0
# Acquire the effect by eating a separate copy while hungry
cmd tick rate 100
cmd effect give tester minecraft:hunger 30 255 true
await-cmd 20 tester has the following entity data: 0$ && data get entity tester foodLevel
cmd effect clear tester minecraft:hunger
cmd tick rate 20
cmd item replace entity tester hotbar.1 with @ITEM@ 1
bot hotbar 1
await-cmd 8 ^Test passed$ && execute if data entity tester Inventory[{Slot:1b,id:"@ITEM@",count:1}]
bot use-item main
await-cmd 10 ^Test passed$ && execute if data entity tester active_effects[{id:"@EFFECT@"}]
await-cmd 8 Found 1 matching item && clear tester @REMAINDER@ 0
cmd clear tester @REMAINDER@
cmd effect give tester minecraft:saturation 1 20 true
await-cmd 8 tester has the following entity data: 20$ && data get entity tester foodLevel
cmd effect clear tester minecraft:saturation
await-cmd 8 ^Test passed$ && execute if data entity tester Inventory[{Slot:0b,id:"@ITEM@",count:2}]
await-cmd 8 Found 2 matching item && clear tester * 0
bot quit
stop
# Ordinary reboot: do not regenerate the stack or effect
start
botstart tester
await 35 \[bot\] joined as tester
bot physics manual
cmd tick rate 20
bot hotbar 0
await-cmd 8 ^Test passed$ && execute if data entity tester active_effects[{id:"@EFFECT@"}]
await-cmd 8 tester has the following entity data: 20$ && data get entity tester foodLevel
await-cmd 8 ^Test passed$ && execute if data entity tester Inventory[{Slot:0b,id:"@ITEM@",count:2}]
await-cmd 8 No items were found && clear tester @REMAINDER@ 0
bot use-item main
await-cmd 10 ^Test passed$ && execute if data entity tester Inventory[{Slot:0b,id:"@ITEM@",count:1}]
await-cmd 8 Found 1 matching item && clear tester @REMAINDER@ 0
await-cmd 8 Found 2 matching item && clear tester * 0
await-cmd 8 tester has the following entity data: 20$ && data get entity tester foodLevel
# Same held item is refused again when the actual gate is removed
cmd effect clear tester @EFFECT@
await-cmd 8 ^Test passed$ && execute unless data entity tester active_effects[{id:"@EFFECT@"}]
bot use-item main
await 8 ^\[bot\] did: use-item main$
wait @WAIT@
await-cmd 8 ^Test passed$ && execute if data entity tester Inventory[{Slot:0b,id:"@ITEM@",count:1}]
await-cmd 8 Found 1 matching item && clear tester @REMAINDER@ 0
await-cmd 8 Found 2 matching item && clear tester * 0
await-cmd 8 tester has the following entity data: 20$ && data get entity tester foodLevel
reject (?i)panicked|trapped|failed to register|\[bot\] error
bot quit
stop
"""


def resource_id(value):
    if not isinstance(value, str) or len(value) > 256 or value.count(":") != 1:
        raise ValueError("expected a namespace-qualified resource ID")
    namespace, leaf = value.split(":")
    if not identifier(namespace) or not all(map(identifier, leaf.split("/"))):
        raise ValueError("invalid resource ID")
    return value


def scenario(packages, item, effect, remainder, consume_seconds=1.6):
    """Test a returning food that naturally grants its own full-hunger gate."""
    if (not isinstance(packages, (list, tuple)) or not 1 <= len(packages) <= 8
            or any(not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", name)
                   for name in packages) or len(set(packages)) != len(packages)):
        raise ValueError("expected one to eight distinct native package names")
    item, effect, remainder = map(resource_id, (item, effect, remainder))
    if item == remainder or "minecraft:air" in {item, remainder}:
        raise ValueError("food and returned item must be distinct non-air stacks")
    if effect in {"minecraft:hunger", "minecraft:saturation"}:
        raise ValueError("gate effect conflicts with the hunger setup effects")
    if type(consume_seconds) not in (int, float) or not 0 < consume_seconds <= 30:
        raise ValueError("consume duration must be positive and at most 30 seconds")

    values = {
        "PACKAGES": " ".join(f"target/mods/{name}.mmc" for name in packages),
        "ITEM": item,
        "EFFECT": effect,
        "REMAINDER": remainder,
        "WAIT": f"{max(2.0, consume_seconds + 1):.2f}",
    }
    return re.sub(r"@([A-Z]+)@", lambda match: values[match[1]], TEMPLATE)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mod", action="append", required=True)
    parser.add_argument("--item", required=True)
    parser.add_argument("--effect", required=True)
    parser.add_argument("--remainder", required=True)
    parser.add_argument("--consume-seconds", type=float, default=1.6)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        content = scenario(args.mod, args.item, args.effect, args.remainder, args.consume_seconds)
        with args.out.open("x", encoding="utf-8", newline="\n") as output:
            output.write(content)
    except (ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
