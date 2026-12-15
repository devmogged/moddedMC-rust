"""Exercise released water drag with steering disabled by a zero movement speed."""

import re
from collections import defaultdict

from port_jar import decode, safe_path
from port_spawns import resource


def spawn_routes(released, kinds):
    """Use a unique egg or a direct summon. Never choose between multiple eggs."""
    if released is None:
        return {}
    eggs = defaultdict(list)
    for key, egg in released.items():
        eggs[egg["entity"]].append(key)
    return {kind: eggs[kind][0] if eggs[kind] else None for kind in kinds
            if not eggs[kind] or len(eggs[kind]) == 1 and resource(eggs[kind][0])}


def load(port, row, chosen):
    eggs = spawn_routes(row["entities"]["eggs"], chosen)
    path = safe_path(port / "motion-checks.json")
    effects = decode(path.read_bytes(), path)[0] if path.exists() else {}
    if not isinstance(effects, dict) or effects.keys() - chosen.keys():
        raise ValueError(f"{path}: expected post-travel scaling for selected species")
    checks = {}
    for kind, profile in chosen.items():
        if "rust" in profile:
            # The importer makes no claims about the handwritten travel body.
            if kind not in effects:
                continue
            extra = effects[kind]
            if (not isinstance(extra, dict) or extra.keys() != {"sha256", "drag", "sink"}
                    or extra["sha256"] != row["motion"]["species"][kind]["sha256"]
                    or type(extra["drag"]) not in (int, float) or not 0 <= extra["drag"] <= 1
                    or type(extra["sink"]) not in (int, float) or not -1 <= extra["sink"] <= 0):
                raise ValueError(f"{kind}: review water drag and idle sink for the custom travel method")
            if kind in eggs:
                checks[kind] = dict(egg=eggs[kind], drag=extra["drag"], sink=extra["sink"],
                                    lava=False, after_y=1.0)
            continue
        scale = 1.0
        if kind in effects:
            extra = effects[kind]
            if (not isinstance(extra, dict) or extra.keys() != {"sha256", "after_y"}
                    or not isinstance(extra["sha256"], str)
                    or extra["sha256"] != row["motion"]["species"][kind]["sha256"]
                    or type(extra["after_y"]) not in (int, float) or not 0 < extra["after_y"] <= 1):
                raise ValueError(f"{kind}: review the additional vertical drag in the entity tick")
            scale = extra["after_y"]
        if kind in eggs:
            checks[kind] = dict(egg=eggs[kind], drag=profile["drag"][1], sink=profile["sink"],
                                lava=profile["lava"], after_y=scale)
    return checks


def scenario(package, cases):
    if not cases or len(cases) > 64 or not re.fullmatch("[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("select a package with 1 to 64 swimming checks")
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd difficulty normal",
             "cmd gamerule minecraft:spawn_mobs false", "cmd time set midnight",
             f"cmd forceload add 1024 1024 {1023+16*min(len(cases), 8)} {1039+16*((len(cases)-1)//8)}"]
    pens = {}
    for i, (kind, case) in enumerate(cases.items()):
        x, z = 1031 + i % 8 * 16, 1031 + i // 8 * 16
        if not resource(kind) or case["egg"] is not None and not resource(case["egg"]):
            raise ValueError("expected valid species and egg IDs")
        selector = f'@e[nbt={{data:{{moddedmc:{{mob:"{kind}"}}}}}},limit=1]'
        pens[kind] = x, z, selector
        lines.extend([
            f"# @case {kind} water setup",
            f"await-cmd 45 ^Test passed && execute if loaded {x} 183 {z}",
            f"cmd fill {x-5} 180 {z-5} {x+5} 188 {z+5} minecraft:stone",
            f"cmd fill {x-4} 181 {z-4} {x+4} 187 {z+4} minecraft:water",
        ])
        if case["egg"]:
            lines.extend([f"cmd setblock {x} 182 {z} minecraft:dispenser[facing=up]",
                          f'cmd item replace block {x} 182 {z} container.0 with {case["egg"]}'])
    lines.extend(["# @shared setup", "cmd tick freeze", "await 10 The game is frozen"])
    for kind, (x, z, _) in pens.items():
        lines.append(f"# @case {kind} water setup")
        lines.append(f"cmd setblock {x-1} 182 {z} minecraft:redstone_block" if cases[kind]["egg"]
                     else f"cmd summon {kind} {x}.5 183 {z}.5")
    lines.extend(["# @shared setup", "cmd tick step 8", "wait 0.75"])
    for lava in (False, True):
        medium = "lava" if lava else "water"
        active = {k: v for k, v in cases.items() if not lava or v["lava"]}
        if not active:
            continue
        for kind in active:
            x, z, mob = pens[kind]
            lines.append(f"# @case {kind} {medium} setup")
            lines.append(f"await-cmd 6 ^Test passed && execute if entity {mob}")
            if lava:
                # Drain first so block updates cannot turn the test volume into obsidian.
                lines.extend([f"cmd fill {x-4} 181 {z-4} {x+4} 187 {z+4} minecraft:air",
                              f"cmd fill {x-4} 181 {z-4} {x+4} 187 {z+4} minecraft:lava",
                              f"await-cmd 5 ^Test passed && execute if block {x} 184 {z} minecraft:lava",
                              f"cmd tp {mob} {x}.5 184 {z}.5"])
            else:
                lines.append(f"cmd attribute {mob} minecraft:movement_speed base set 0")
        if lava:
            lines.extend(["# @shared setup", "cmd tick step 2", "wait 0.5"])
        for kind in active:
            _, _, mob = pens[kind]
            lines.extend([f"# @case {kind} {medium} setup", f"cmd data merge entity {mob} {{Motion:[0d,0.5d,0d]}}",
                          rf"await-cmd 5 following entity data: 0\.5d$ && data get entity {mob} Motion[1]"])
        lines.extend(["# @shared check", "cmd tick step 1", "wait 0.5"])
        for kind, case in active.items():
            # Aquatic steering adds buoyancy in water before the release travel hook.
            initial = 0.5 if lava else 0.505
            expected = (initial * case["drag"] + case["sink"]) * case["after_y"]
            literal = re.escape(str(expected)) if expected else r"0(?:\.0)?"
            lines.extend([f"# @case {kind} {medium} check",
                          f"await-cmd 5 following entity data: {literal}d$ && data get entity {pens[kind][2]} Motion[1]"])
    lines.extend(["# @shared cleanup", "cmd tick unfreeze", "reject (?i)panicked|trapped|failed to register", "stop"])
    return ("\n".join(lines) + "\n").encode()
