"""Compare detached-storage result projections; no game or recipe generation.

One item per occupied cell. The matcher, components, and config levels in a
fixture are caller-reviewed for the pinned recipe and already-loaded config.
A native/Java harness must separately observe actual matches and results.
The marker is an independent outer stack component, not part of CustomData.
"""

import argparse
import json
import re
from pathlib import Path

from port_crafting import item

MAX_BYTES = 16 << 10
MAX_I32 = (1 << 31) - 1
STATE = {"storage_mult", "stored_item", "stored_count", "heavy", "donor_marker"}
SOURCE = {"release", "serializer", "recipe_member", "assemble_class", "data_class", "display_class"}


def pairs(rows):
    result = {}
    for key, value in rows:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key] = value
    return result


def read(path):
    with path.open("rb") as fh:
        raw = fh.read(MAX_BYTES + 1)
    if len(raw) > MAX_BYTES:
        raise ValueError("detached upgrade fixture exceeds 16 KiB")
    return json.loads(raw, object_pairs_hook=pairs)


def integer(value, low=0):
    if type(value) is not int or not low <= value <= MAX_I32:
        raise ValueError("expected bounded nonnegative integer")
    return value


def projected(case):
    """Separate persistent capacity from the tooltip's pre-operation snapshot."""
    names = {"source", "drawer", "grid", "state", "base_stack_storage", "units_per_slot", "upgrade_factors", "foreign_items"}
    if not isinstance(case, dict) or case.keys() != names:
        raise ValueError("expected exact detached-upgrade fixture fields")
    source = case["source"]
    if not isinstance(source, dict) or source.keys() != SOURCE:
        raise ValueError("expected known source fingerprints and serializer")
    if not all(isinstance(source[k], str) and re.fullmatch(r"[a-f0-9]{64}", source[k])
               for k in source.keys() - {"serializer"}):
        raise ValueError("expected exact archive and source-member SHA-256")
    item(source["serializer"])
    drawer = item(case["drawer"])
    raw = case["grid"]
    if not isinstance(raw, list) or not 2 <= len(raw) <= 9:
        raise ValueError("expected bounded grid with at least two cells")
    grid = [None if value is None else item(value) for value in raw]
    state = case["state"]
    if not isinstance(state, dict) or state.keys() != STATE:
        raise ValueError("expected one explicitly recorded donor state")
    old = integer(state["storage_mult"], 2)
    count = integer(state["stored_count"], 1)
    stored = item(state["stored_item"])
    if (stored == "minecraft:air" or type(state["heavy"]) is not bool
            or type(state["donor_marker"]) is not bool or not state["donor_marker"]):
        raise ValueError("need a populated, distinctly marked donor for the branch contrast")
    base = integer(case["base_stack_storage"], 1)
    units = integer(case["units_per_slot"], 1)
    raw_factors = case["upgrade_factors"]
    if not isinstance(raw_factors, dict) or not 1 <= len(raw_factors) <= 16:
        raise ValueError("expected positive configured factors for the reviewed upgrade IDs")
    factors = {item(key): integer(value, 1) for key, value in raw_factors.items()}
    raw_foreign = case["foreign_items"]
    if not isinstance(raw_foreign, list) or not 1 <= len(raw_foreign) <= 16:
        raise ValueError("expected reviewed foreign-item controls")
    foreign = {item(key) for key in raw_foreign}
    if drawer in factors or drawer in foreign or factors.keys() & foreign or len(foreign) != len(raw_foreign):
        raise ValueError("reviewed donor, upgrades and foreign controls must be distinct")
    upgrades = [key for key in grid if key is not None and key != drawer]
    if any(key not in factors and key not in foreign for key in upgrades):
        raise ValueError("grid contains an item with unreviewed admission")
    if grid.count(drawer) != 1 or any(key in foreign for key in upgrades):
        return dict(accepted=False, result=None)

    if not upgrades:
        state = dict(storage_mult=old, stored_item=None, stored_count=0, heavy=False, donor_marker=False)
    else:
        sum_levels = integer(sum(factors[key] for key in upgrades), 1)
        subtotal = integer(sum_levels * base, 1)
        increase = integer(subtotal * units, 1)
        state = dict(storage_mult=integer(old + increase, 2), stored_item=stored, stored_count=count,
                     heavy=state["heavy"], donor_marker=True)
    return dict(accepted=True, result=dict(item=drawer, **state, tooltip_stack_limit=old))


def verify(case, observed):
    """Compare normalized actual values without bool/int coercion."""
    expected = projected(case)
    if json.dumps(observed, sort_keys=True, separators=(",", ":")) != json.dumps(
            expected, sort_keys=True, separators=(",", ":")):
        raise ValueError("detached-upgrade observation does not match expected source projection")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--observed", type=Path, help="compare captured normalized output; does not run the game")
    args = parser.parse_args(argv)
    try:
        fixture = read(args.fixture)
        report = projected(fixture)
        if args.observed is not None:
            verify(fixture, read(args.observed))
        print(json.dumps(report, indent=2, sort_keys=True))
    except (OSError, ValueError) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    main()
