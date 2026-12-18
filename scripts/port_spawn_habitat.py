"""Generate natural-spawn scenarios that isolate a lit-to-dark biome habitat."""

import re

_ID = re.compile(r"[a-z0-9_-]+:[a-z0-9_/-]+")


def darkness_habitat(package, biome, center, species):
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package id")
    if not _ID.fullmatch(biome) or not 1 <= len(species) <= 8 or len(set(species)) != len(species):
        raise ValueError("expected a biome and distinct targets")
    if any(not _ID.fullmatch(mob) or not mob.startswith(package + ":") for mob in species):
        raise ValueError("expected exact mod mob ids")
    if (len(center) != 3 or any(type(v) is not int or abs(v) > 29_999_900 for v in center)
            or not -62 <= center[1] <= 310):
        raise ValueError("unsafe habitat position")
    x, y, z = center
    x0, x1, z0, z1 = x - 44, x + 51, z - 48, z + 47
    a, b = f"{x0} {y} {z0}", f"{x1} {y} {z1}"
    floor = f"{x0} {y-1} {z0} {x1} {y-1} {z1}"
    lines = [
        "# Seed 12345. Observe natural spawns, never summon the tested mobs.",
        f"mods target/mods/{package}.mmc",
        "start",
        "cmd gamerule minecraft:spawn_mobs false",
        "cmd difficulty hard",
        f"cmd forceload add {x0} {z0} {x1} {z1}",
        f"await-cmd 90 ^Test passed$ && execute if biome {x} {y} {z} {biome} if loaded {a} if loaded {b}",
        f"cmd fill {floor} minecraft:glowstone",
        f"cmd fill {a} {x0+47} {y+4} {z1} minecraft:air",
        f"cmd fill {x0+48} {y} {z0} {x1} {y+4} {z1} minecraft:air",
        f"cmd fill {x0} {y+5} {z0} {x1} {y+5} {z1} minecraft:stone",
        "botstart explorer",
        r"await 30 \[bot\] joined as explorer",
        "cmd gamemode creative explorer",
        f"cmd tp explorer {x+0.5} {y} {z+0.5}",
        rf"await 25 \[bot\] teleported to .*{re.escape(str(x+0.5))}.*{re.escape(str(z+0.5))}",
        "cmd gamerule minecraft:spawn_mobs true",
        "wait 8",
    ]
    def selector(mob, inset):
        return (f'@e[x={x0+inset},y={y},z={z0+inset},dx={95-2*inset},dy=4,dz={95-2*inset},'
                f'nbt={{data:{{moddedmc:{{mob:"{mob}"}}}}}}]')
    for mob in species:
        lines.append(f"await-cmd 5 ^Test passed$ && execute unless entity {selector(mob, 8)}")
    lines.append(f"cmd fill {floor} minecraft:stone")
    for mob in species:
        one = selector(mob, 0)[:-1] + ",limit=1]"
        lines.append(rf'await-cmd 120 following entity data: "{re.escape(mob)}"$ && data get entity {one} data.moddedmc.mob')
    lines.extend(["cmd gamerule minecraft:spawn_mobs false", "bot quit", "stop"])
    return "\n".join(lines) + "\n"
