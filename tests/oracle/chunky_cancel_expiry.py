"""Audit one isolated Chunky cancel-expiry scenario.log (no server launch)."""
import argparse
import re
from pathlib import Path

PACKAGE = r"\[mods\] SHA256 ([0-9a-fA-F]{64}) port-chunky\.mmc"
PAUSE = (
    r"\[Chunky\] Task paused for minecraft:overworld\. Processed: ([1-9]\d*) chunks "
    r"\([^)]*\), ETA: [0-9:]+, Rate: [0-9.]+ cps, Current: (-?\d+), (-?\d+)"
    r"(?: Rate limit: [0-9.]+ chunks/s)?\."
)
STOP = "[scenario] normal-stop exit-code=0"
REFUSED = "[Chunky] No current action to confirm."


def audit(lines, digest):
    if not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise ValueError("expected lowercase package SHA-256")
    packages = [(i, m[1].lower()) for i, s in enumerate(lines)
                if (m := re.fullmatch(PACKAGE, s))]
    stops = [i for i, s in enumerate(lines) if s.startswith("[scenario] normal-stop")]
    if (len(packages) != 2 or any(d != digest for _, d in packages)
            or len(stops) != 2 or any(lines[i] != STOP for i in stops)):
        raise ValueError("missing exact package or clean exit receipts")
    start, restart = [i for i, _ in packages]
    loads = [i for i, s in enumerate(lines)
             if "moddedmc: loaded port-chunky " in s and not s.startswith("[bot] chat:")]
    if len(loads) != 2:
        raise ValueError("expected exactly one Chunky load per boot")

    pauses = [(i, m.groups()) for i, s in enumerate(lines)
              if (m := re.fullmatch(PAUSE, s))]
    if len(pauses) != 2 or pauses[0][1] != pauses[1][1]:
        raise ValueError("paused processed count or cursor changed")
    p1, p2 = [i for i, _ in pauses]
    refused = [i for i, s in enumerate(lines) if s.endswith(REFUSED)]
    prompts = [i for i, s in enumerate(lines)
               if s.endswith("Use /chunky confirm to cancel the selected tasks within 60 seconds.")]
    cancelled = [i for i, s in enumerate(lines)
                 if s.endswith("[Chunky] Task cancelled for minecraft:overworld.")]
    empty = [i for i, s in enumerate(lines)
             if s == "[Chunky] No task is running for minecraft:overworld."]
    if (len(refused) != 3 or len(prompts) != 2 or len(cancelled) != 1 or len(empty) != 1
            or not start < loads[0] < p1 < prompts[0] < refused[0] < p2 < prompts[1] < refused[1]
            < cancelled[0] < refused[2] < stops[0] < restart < loads[1] < empty[0] < stops[1]
            or not all(lines[i].startswith("[bot] chat: ") for i in prompts)
            or not lines[refused[0]].startswith("[bot] chat:")
            or lines[refused[1]] != REFUSED
            or not lines[refused[2]].startswith("[bot] chat:")):
        raise ValueError("cancellation, sender isolation or empty restart evidence missing")
    return pauses[0][1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenario_log", type=Path)
    parser.add_argument("--package-sha256", required=True)
    args = parser.parse_args()
    try:
        with args.scenario_log.open(encoding="utf-8-sig") as log:
            data = log.read(4_194_305)
        if len(data) > 4_194_304:
            raise ValueError("scenario log exceeds 4 MiB")
        count, x, z = audit(data.splitlines(), args.package_sha256)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"Verified {count} unchanged paused chunks at ({x},{z}), clean restart")


if __name__ == "__main__":
    main()
