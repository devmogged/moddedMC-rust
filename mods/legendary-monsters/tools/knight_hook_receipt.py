"""Verify the *static* Knight death-hook review against its local native/scenario seams.

This does not parse an original JAR, claim importer discovery, select runnable actions,
or execute gameplay. Run from any directory with Python 3.11+.
"""

import hashlib
import json
from pathlib import Path


PIN = "5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136"
OWNER = "net/miauczel/legendary_monsters/entity/AnimatedMonster/Mobs/CollapsedKingdom/"
PORT = "mods/legendary-monsters"
GAP = "Missing mobs and their AI"
CASES = (
    ("BeheadedKnight", "beheaded-knight", 60, "blade", "ring"),
    ("ResurrectedKnight", "resurrected-knight", 100, "ring", "blade"),
)


def checked(read):
    """Return review leads only; refuse a changed pin, route, or test witness."""
    if json.loads(read(PORT + "/module-lock.json")).get("sha256") != PIN:
        raise ValueError("Legendary release pin changed; review tickDeath again")
    mechanics = read("docs/MECHANICS.md").decode().split("## Legendary Monsters\n", 1)
    if len(mechanics) != 2 or GAP not in mechanics[-1].split("\n## ", 1)[0]:
        raise ValueError("Legendary mechanics gap is absent")
    sdk = read("api/src/mobs.rs")
    native_path = PORT + "/src/resurrected_knight.rs"
    native = read(native_path)
    for text, tokens in ((sdk, (b"pub fn on_death(", b"pub fn set_death_animation_ticks(")),
                         (native, (b".on_death(registry, knight.id, death)",
                                   b".set_death_animation_ticks(mob, knight.death_ticks)"))):
        if any(token not in text for token in tokens):
            raise ValueError("reviewed native death route changed")
    sites = []
    for owner, name, ticks, part, other in CASES:
        scenario = f"tests/scenarios/legendary-monsters-{name}-death.txt"
        payload = read(scenario)
        steps = payload.decode().splitlines()
        at = next((idx for idx, line in enumerate(steps) if " 1000 minecraft:out_of_world" in line), -1)
        if at < 0:
            raise ValueError(f"{name}: missing damage witness")
        tail = steps[at + 1:]
        # Both clocks are independent: a dead carrier vs. a living pig with a running effect.
        anchors = (
            "following entity data: 0f$ && data get entity @e[tag=death_knight,limit=1] Health",
            f"cmd tick sprint {ticks - 1}t",
            f"following entity data: {201 - ticks}$ && data get entity @e[tag=death_clock_witness,limit=1] active_effects[0].duration",
            "if entity @e[tag=death_knight,nbt={Health:0f}]",
            "cmd tick sprint 1t",
            f"following entity data: {200 - ticks}$ && data get entity @e[tag=death_clock_witness,limit=1] active_effects[0].duration",
            "unless entity @e[tag=death_knight]",
            'if entity @e[type=minecraft:item,distance=..8,nbt={Item:{id:"legendary_monsters:metal_debris",count:1}}]',
            f'if entity @e[type=minecraft:item,distance=..8,nbt={{Item:{{id:"legendary_monsters:somber_key_{part}",count:1}}}}]',
            f'unless entity @e[type=minecraft:item,distance=..8,nbt={{Item:{{id:"legendary_monsters:somber_key_{other}"}}}}]',
        )
        for expected in anchors:
            index = next((idx for idx, line in enumerate(tail) if line.endswith(expected)), -1)
            if index < 0:
                raise ValueError(f"{name}: changed death boundary or loot witness")
            tail = tail[index + 1:]
        sites.append(dict(site=f"{OWNER}{owner}/{owner}Entity.tickDeath()V",
                          evidence="reviewed_static", importer_visibility="unobserved",
                          mechanic=["Legendary Monsters", GAP],
                          sdk_candidates=["moddedmc:mobs.on_death",
                                          "moddedmc:mob_health.set_death_animation_ticks"],
                          native=native_path, scenario=scenario, removal_ticks=ticks,
                          scenario_sha256=hashlib.sha256(payload).hexdigest()))
    return dict(release_sha256=PIN, sites=sites, runnable_actions=False)


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[3]
    print(json.dumps(checked(lambda name: (root / name).read_bytes()), indent=2))
