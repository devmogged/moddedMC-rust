"""Generate a marked, stationary living contact probe for accumulated fall distance."""

import re


def reset_case(package, fluid):
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package")
    if not re.fullmatch(r"[a-z0-9_-]+:[a-z0-9_/-]+", fluid) or fluid == "minecraft:air":
        raise ValueError("expected a nonair fluid block ID")
    def observe(marker, expected):
        return (rf"await-cmd {5 if expected == 0 else 4} following entity data: "
                rf"{expected}(?:\.0+)?[df]$ && data get entity @e[tag={marker},limit=1] fall_distance")
    return "\n".join([
        f"mods target/mods/{package}.mmc",
        "start",
        "cmd gamerule minecraft:spawn_mobs false",
        "cmd forceload add 1024 1024",
        "await-cmd 30 ^Test passed$ && execute if loaded 1028 105 1028 if loaded 1033 105 1028",
        "cmd fill 1026 104 1026 1035 109 1030 minecraft:smooth_stone",
        "cmd fill 1028 105 1028 1028 107 1028 minecraft:air",
        "cmd fill 1033 105 1028 1033 107 1028 minecraft:air",
        'cmd summon minecraft:pig 1028.5 105.3 1028.5 {Tags:["soda_contact"],NoAI:1b,NoGravity:1b,fall_distance:20.0d}',
        'cmd summon minecraft:pig 1033.5 105.3 1028.5 {Tags:["soda_dry"],NoAI:1b,NoGravity:1b,fall_distance:20.0d}',
        observe("soda_contact", 20),
        observe("soda_dry", 20),
        f"cmd setblock 1028 105 1028 {fluid}",
        f"await-cmd 5 ^Test passed$ && execute if block 1028 105 1028 {fluid} if block 1033 105 1028 minecraft:air",
        observe("soda_dry", 20),
        observe("soda_contact", 0),
        "stop",
        "",
    ])
