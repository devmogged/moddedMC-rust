"""Generate a combined center conversion and directional neighbor regression."""

import re

_BLOCK = r"[a-z0-9_-]+:[a-z0-9_/-]+"
_STATE = _BLOCK + r"(?:\[[a-z0-9_]+=[a-z0-9_-]+(?:,[a-z0-9_]+=[a-z0-9_-]+)*\])?"


def conversion_and_neighbor_case(package, source, reagent, product, before, after, vertical, unmapped):
    """Require both outcomes, retaining vertical and unmapped controls."""
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package")
    if any(not re.fullmatch(_STATE, value) for value in
           (source, reagent, product, before, after, vertical, unmapped)):
        raise ValueError("expected literal block states")
    if source.split("[")[0] == product.split("[")[0] or before.split("[")[0] == after.split("[")[0]:
        raise ValueError("expected two block conversions")
    return "\n".join([
        f"mods target/mods/{package}.mmc",
        "start",
        "cmd gamerule minecraft:spawn_mobs false",
        "cmd forceload add 1024 1024",
        "await-cmd 30 Test passed && execute if loaded 1030 105 1030",
        "cmd fill 1026 103 1026 1036 107 1036 minecraft:smooth_stone",
        "cmd setblock 1030 105 1030 minecraft:air",
        f"cmd setblock 1031 105 1030 {reagent}",
        f"cmd setblock 1029 105 1030 {before}",
        f"cmd setblock 1030 104 1030 {vertical}",
        f"cmd setblock 1030 105 1029 {unmapped}",
        f"cmd setblock 1030 105 1030 {source}",
        f"await-cmd 8 Test passed && execute if block 1030 105 1030 {product}",
        f"await-cmd 8 Test passed && execute if block 1030 104 1030 {vertical}",
        f"await-cmd 8 Test passed && execute if block 1030 105 1029 {unmapped}",
        f"await-cmd 5 Test passed && execute if block 1029 105 1030 {after}",
        "stop",
        "",
    ])
