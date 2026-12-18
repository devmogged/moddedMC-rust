"""Exact saved-bank observations for sided, one-slot item handlers."""

from dataclasses import dataclass
import re


@dataclass(frozen=True)
class SidedBanks:
    position: tuple
    block: str
    item: str
    marker: int
    vertical: str
    horizontal: str
    slot_type: str

    @classmethod
    def parse(cls, pos, block, item, marker, sides):
        if not isinstance(sides, dict) or set(sides) != {"vertical", "horizontal", "slot_type"}:
            raise ValueError("expected both hopper bank paths and their slot type")
        paths = (sides["vertical"], sides["horizontal"])
        if (any(not isinstance(path, str) or len(path) > 128
                or not re.fullmatch(r"[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*", path, re.ASCII)
                for path in paths)
                or paths[0] == paths[1] or paths[0].startswith(paths[1] + ".")
                or paths[1].startswith(paths[0] + ".") or sides["slot_type"] not in ("int", "byte")):
            raise ValueError("expected distinct dotted hopper paths and an int or byte slot")
        if item == "minecraft:air" or block == "minecraft:air":
            raise ValueError("sided transfers need a real block and item")
        return cls(tuple(pos), block, item, marker, *paths, sides["slot_type"])

    def match(self, slot, marker):
        return (f'{{Slot:{slot},id:"{self.item}",count:1,components:'
                f'{{"minecraft:custom_data":{{Marker:{marker}}}}}}}')

    def inspect(self, vertical, horizontal):
        machine = " ".join(map(str, self.position))
        slot = "0" if self.slot_type == "int" else "0b"
        checks = []
        for path, full, marker in ((self.vertical, vertical, self.marker),
                                   (self.horizontal, horizontal, self.marker ^ 1)):
            target = f"block {machine} {path}"
            if full:
                checks.append(f"if data {target}[{self.match(slot, marker)}]")
            checks.append(f"unless data {target}[{int(full)}]")
        return " ".join(checks)

    def cases(self, row, render):
        """Protect the opposite bank during a side insertion and a cart extraction."""
        x, y, z = self.position
        machine, top = f"{x} {y} {z}", f"{x} {y+1} {z}"
        dropper, power = f"{x-1} {y} {z}", f"{x-2} {y} {z}"
        carts = "@e[type=minecraft:hopper_minecart,tag=port_sided]"
        cart = carts[:-1] + ",limit=1]"
        load = (f"cmd forceload add {x-2} {z} {x} {z}\n"
                f"await-cmd 30 ^Test passed$ && execute if loaded {machine} if loaded {power}")
        check_cart = rf"await-cmd 15 ^Test passed\. Count: 1$ && execute if entity {carts}"
        side = self.match("4b", self.marker ^ 1)
        carried = self.match("0b", self.marker)

        def observe(sent, taken):
            checks = [f"if block {machine} {self.block}", f"if block {dropper} minecraft:dropper",
                      f"if block {top} minecraft:hopper", f"unless data block {top} Items[0]",
                      self.inspect(not taken, sent)]
            if not sent:
                checks.append(f"if data block {dropper} Items[{side}]")
            checks.append(f"unless data block {dropper} Items[{int(not sent)}]")
            if taken:
                checks.append(f"if data entity {cart} Items[{carried}]")
            checks.append(f"unless data entity {cart} Items[{int(taken)}]")
            checks.append(f"unless entity @e[type=minecraft:item,x={x},y={y},z={z},distance=..6]")
            return check_cart + "\nawait-cmd 15 ^Test passed$ && execute " + " ".join(checks)

        def stack(marker):
            return f"{self.item}[minecraft:custom_data={{Marker:{marker}}}]"

        ready, delivered, collected = observe(False, False), observe(True, False), observe(True, True)
        pulse = f"cmd setblock {power} minecraft:redstone_block"
        enable = f"cmd data merge entity {cart} {{Enabled:1b}}"
        setup = "\n".join([
            load, f"cmd setblock {x} {y-2} {z} minecraft:stone",
            f"cmd setblock {x} {y-1} {z} minecraft:rail",
            f'cmd summon minecraft:hopper_minecart {x + .5} {y - .9375} {z + .5} '
            '{Tags:["port_sided"],NoGravity:1b,Enabled:0b}',
            check_cart, f"await-cmd 10 entity data: 0b$ && data get entity {cart} Enabled",
            row.get("prepare", f"cmd setblock {machine} {self.block}"),
            f"cmd setblock {dropper} minecraft:dropper[facing=east]",
            f"cmd item replace block {dropper} container.4 with {stack(self.marker ^ 1)}",
            f"cmd setblock {top} minecraft:hopper[facing=down]",
            f"cmd item replace block {top} container.0 with {stack(self.marker)}", ready,
        ])
        cases = {}
        for name, prepare, trigger, before, after in (
                ("dropper", setup, pulse, ready, delivered),
                ("cart", "\n".join([setup, pulse, delivered]), enable, delivered, collected)):
            # Freeze before observing a retryable native endpoint. A crashed
            # trigger may already have persisted the powered or enabled bit.
            retry = f"cmd setblock {power} minecraft:air" if name == "dropper" else ""
            restore = "\n".join(filter(None, (load, before, retry, "cmd tick unfreeze", "wait 1",
                                              trigger, after)))
            verify = "\n".join((load, after, "cmd tick unfreeze", "wait 1", after))
            cases.update(render(dict(name=f"{row['name']}-{name}", mods=row.get("mods"),
                                     prepare=prepare, trigger="\n".join((load, before, trigger)),
                                     success=after, before=restore, after=verify),
                                settled="\n".join((load, "wait 1", after))))
        return cases
