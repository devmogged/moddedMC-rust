"""Live Nullscape spike and crystal checks for a new, disposable native world.

    python -B tests/oracle/nullscape_terrain.py stage
    python -B tests/oracle/nullscape_crystals.py fixture cache/nullscape-crystals.txt
    pwsh scripts/scenario.ps1 -Scenario cache/nullscape-crystals.txt -Seed 12345 -RunDir run/ns-crystals -Keep -FailFast -NoCache
    python -B tests/oracle/nullscape_crystals.py check run/ns-crystals

Only check a successful run. This measures feature generation and a clean
restart without a player entering the End. It does not test the dragon fight,
combat damage, crash recovery or every block in the saved towers.
"""
import argparse
from itertools import zip_longest
from pathlib import Path
import re

import nullscape_saved as saved
from nullscape_seed import SEED
from nullscape_spikes import layout
import nullscape_terrain as terrain

END = "execute in minecraft:the_end"
CRYSTALS = "@e[type=minecraft:end_crystal,distance=0..]"
NEAR = "@e[type=minecraft:end_crystal,distance=..0.01]"
TAGGED = "@e[type=minecraft:end_crystal,distance=0..,tag=spike_original]"
STOP = "[scenario] normal-stop exit-code=0"
REJECT = (r"(?i)\bERROR\b|panicked|failed to load (?:entity chunk|chunk|datapacks|registries)|"
          r"regenerating chunk|quarantin|failed to (?:save|write|flush)|"
          r"failed (?:flushing|writing)|invalid named biome palette")


def scenario():
    """Derive each cap and entity query from the seed, before observing the server."""
    towers = list(layout(SEED))
    # The tallest tower has a cap at Y=103. The old seed-zero layout puts it at 91.
    victim = max(range(len(towers)), key=lambda i: towers[i][3])
    x, z, _, top, _ = towers[victim]
    marker = f"{x} {top - 1} {z}"
    commands = [
        "datapack cache/nullscape/pack-26-4 nullscape", "start",
        'cmd datapack enable "file/nullscape" last',
        "await 30 Loaded datapack 'nullscape'|Pack 'file/nullscape' is already enabled",
        "stop",
    ]
    expected = [STOP]

    def probe(key, query, count=1):
        commands.append(f"probe {key} {END} {query}")
        expected.append(f"[probe] {key}={count}")

    def position(i):
        x, z, _, top, _ = towers[i]
        return f"positioned {x + 0.5} {top + 1} {z + 0.5}"

    for cold in (False, True):
        phase = "spike_restart" if cold else "spike_fresh"
        commands.extend([
            "start", "cmd datapack list enabled",
            r"await 30 data pack\(s\) enabled: .*\[file/nullscape\]",
            f"cmd {END} run forceload add -48 -48 47 47",
            f"await-cmd 180 Test passed && {END}" + "".join(
                f" if loaded {x} {top} {z}" for x, z, _, top, _ in towers),
        ])
        for i, (x, z, _, top, _) in enumerate(towers):
            probe(f"{phase}_cap_{i}", f"if block {x} {top} {z} minecraft:bedrock")
        probe(f"{phase}_total", f"if entity {CRYSTALS}", 9 if cold else 10)
        for i in range(len(towers)):
            probe(f"{phase}_crystal_{i}", f"{position(i)} if entity {NEAR}", int(not cold or i != victim))
        if not cold:
            # Preserve a positive signature of the historical wrong seed in a failing log.
            probe("spike_legacy_cap", "if block 33 91 24 minecraft:bedrock", 0)
            probe("spike_legacy_crystal", f"positioned 33.5 92 24.5 if entity {NEAR}", 0)
            probe("spike_before_edit", f"if block {marker} minecraft:obsidian")
            # Keep the bedrock intact. Regenerating the column would erase this witness.
            commands.extend([
                f"cmd {END} run tag {CRYSTALS} add spike_original",
                f"cmd {END} {position(victim)} run kill {NEAR}",
                f"cmd {END} run setblock {marker} minecraft:diamond_block",
            ])
            probe("spike_removed", f"{position(victim)} if entity {NEAR}", 0)
            probe("spike_edited_total", f"if entity {CRYSTALS}", 9)
        probe(f"{phase}_marker", f"if block {marker} minecraft:diamond_block")
        probe(f"{phase}_survivors", f"if entity {TAGGED}", 9)
        commands.append("stop")
        expected.append(STOP)
    commands.append("reject-log " + REJECT)
    return "\n".join(commands) + "\n", expected


def check_probes(lines):
    """read_run already verifies the enabled lists and probe boot numbers."""
    _, expected = scenario()
    actual = []
    for line in lines:
        if re.search(REJECT, line):
            raise ValueError(f"unreliable crystal capture: {line}")
        if line.startswith(("[probe]", "[scenario] normal-stop")):
            actual.append(line)
    for want, got in zip_longest(expected, actual):
        if want != got:
            raise ValueError(f"crystal capture expected {want}, got {got}")
    created = [i for i, line in enumerate(lines) if "No level.dat in world" in line]
    if len(created) != 1 or created[0] >= lines.index(STOP):
        raise ValueError("expected a new world on the activation boot only")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=("fixture", "check"))
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    if args.action == "fixture":
        with args.path.open("x", encoding="utf-8", newline="\n") as out:
            out.write(scenario()[0])
        return
    saved.saved_identity(args.path)
    terrain.read_run(args.path, terrain.pinned_pack(), java=False, parse_probes=check_probes)
    print("Seed 12345: ten caps and crystals, one removed, nine tagged survivors and the edit retained after restart.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        raise SystemExit(str(exc)) from exc
