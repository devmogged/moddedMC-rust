"""Generate a paired Survival check for armor-conditioned contact damage."""

import argparse
import re
from pathlib import Path


def scenario(package, block, armor):
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package")
    if any(not re.fullmatch(r"[a-z0-9_-]+:[a-z0-9_-]+", key) for key in (block, armor)):
        raise ValueError("expected plain block and armor IDs")
    full = "await-cmd 8 following entity data: 20f$ && data get entity chemist Health"
    dry = "cmd tp chemist 1032.5 105 1030.5"
    wet = "cmd tp chemist 1030.5 105 1030.5"
    no_attenuation = r"await-cmd 8 following entity data: (?:19(?:\.[0-5][0-9]*)?|1[0-8](?:\.\d+)?)f$ && data get entity chemist Health"
    lines = [
        f"mods target/mods/{package}.mmc", "start",
        "cmd gamerule minecraft:spawn_mobs false",
        "cmd gamerule minecraft:natural_health_regeneration false",
        "cmd forceload add 1024 1024", "botstart chemist",
        r"await 25 \[bot\] joined as chemist", "bot physics manual",
        "cmd gamemode survival chemist",
        "await-cmd 30 Test passed && execute if loaded 1030 105 1030",
        "cmd fill 1028 104 1028 1032 108 1032 minecraft:smooth_stone",
        "cmd fill 1030 105 1030 1030 107 1030 minecraft:air",
        "cmd fill 1032 105 1030 1032 107 1030 minecraft:air",
        dry, "cmd effect give chemist minecraft:instant_health 1 4 true", full,
        f"cmd item replace entity chemist armor.feet with {armor}",
        f"cmd setblock 1030 105 1030 {block}",
        wet,
        r"await-cmd 5 following entity data: 19\.9[0-9]*f$ && data get entity chemist Health",
        dry,
        r"await 10 \[bot\] teleported to .*1032\.5.*1030\.5",
        "cmd item replace entity chemist armor.feet with minecraft:air",
        "cmd effect give chemist minecraft:instant_health 1 4 true", full,
        wet,
        no_attenuation,
        dry,
        r"await 10 \[bot\] teleported to .*1032\.5.*1030\.5",
        f"cmd item replace entity chemist armor.feet with {armor}[minecraft:unbreakable={{}}]",
        r"await 8 Replaced a slot on chemist",
        "cmd effect give chemist minecraft:instant_health 1 4 true", full,
        wet, no_attenuation,
        "bot quit", "stop",
    ]
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package")
    parser.add_argument("block")
    parser.add_argument("armor")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    with args.output.open("x", encoding="utf-8", newline="\n") as output:
        output.write(scenario(args.package, args.block, args.armor))
