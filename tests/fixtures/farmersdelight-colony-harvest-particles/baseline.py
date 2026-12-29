"""Print the baseline version of this exact harvest scene; never write or launch a world."""
from pathlib import Path
import sys


def baseline(scene):
    lines = scene.splitlines(keepends=True)
    changed = 0
    for i, line in enumerate(lines):
        if not (line.startswith("bot expect particle minecraft:block ") and line.rstrip().endswith(" packets 1")):
            continue
        witness = lines[i + 1]
        if not witness.startswith("await 10 ") or r"\(1 packets\)$" not in witness:
            raise ValueError("missing paired positive bot acknowledgment")
        lines[i] = line.replace(" packets 1", " packets 0")
        lines[i + 1] = witness.replace(" packets 1", " packets 0").replace(r"\(1 packets\)", r"\(0 packets\)")
        changed += 1
    if changed != 4:
        raise ValueError(f"expected four positive packet observations; found {changed}")
    return "".join(lines)


if __name__ == "__main__":
    sys.stdout.write(baseline(Path(__file__).with_name("scene.txt").read_text(encoding="utf-8")))
