"""Read actual host observations, not scenario input or a synthetic max-health assumption."""
import math
from pathlib import Path
import re
import sys


def verified(text):
    maximum = re.findall(r"^  ok: The value of attribute Max Health for entity Villager is ([0-9.]+)$", text, re.M)
    health = re.findall(r"^  ok: Villager has the following entity data: ([0-9.]+)f$", text, re.M)
    return (len(maximum) == len(health) == 2
            and all(0 < float(m) < 128 and math.isclose(float(m), float(h), rel_tol=0, abs_tol=0.00001)
                    for m, h in zip(maximum, health, strict=True)))


if __name__ == "__main__":
    observed = Path(sys.argv[1]).read_text(encoding="utf-8")
    if not verified(observed):
        raise SystemExit("Expected a genuinely full-health guard before and after reboot; no injury assertion accepted")
    print("Full rolled HP matched the live maximum before and after reboot")
