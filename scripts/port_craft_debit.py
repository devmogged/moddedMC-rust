"""Build inventory conservation expectations for one plain Survival table craft."""

import json
from collections import Counter
from pathlib import Path

from port_crafting import item

VANILLA = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/items.json"


class Remainders:
    def __init__(self, release, reviewed):
        self.release = release
        self.manual = {}
        self.vanilla = None
        self.declarations = None
        for spec in reviewed:
            key, sep, result = spec.partition("=")
            if not sep or key in self.manual:
                raise ValueError("expected one --craft-remainder ITEM=ITEM or ITEM=none per ingredient")
            self.manual[item(key)] = None if result == "none" else item(result)

    def lookup(self, key):
        if key in self.manual:
            return dict(item=self.manual[key], source="reviewed")
        if key.startswith("minecraft:"):
            if self.vanilla is None:
                self.vanilla = json.loads(VANILLA.read_bytes()) if VANILLA.is_file() else {}
            if (record := self.vanilla.get(key.split(":", 1)[1])) is not None:
                stack = record.get("crafting_remainder")
                if stack is None:
                    return dict(item=None, source="vanilla registry")
                if (isinstance(stack, dict) and {"id"} <= stack.keys() <= {"id", "count"}
                        and type(stack.get("count", 1)) is int and stack.get("count", 1) == 1):
                    return dict(item=item(stack["id"]), source="vanilla registry")
                raise ValueError(f"unsupported crafting remainder stack for {key}")
        else:
            if self.declarations is None:
                # Use the same bounded constructor reader as native item generation.
                from port_native import extract
                release, declarations, _ = extract(self.release.source_path, ())
                if release.sha256 != self.release.sha256:
                    raise ValueError("release changed while reading crafting remainders")
                self.declarations = declarations
            if (record := self.declarations.get(key)) is not None:
                return dict(item=record.get("crafting_remainder"), source="release constructor")
        raise ValueError(f"review the crafting remainder for {key}; supply --craft-remainder")

    def expectations(self, grid, output, count):
        """Aggregate identical remainders, and account for a result sharing an input ID."""
        bodies = {key: self.lookup(key) for key in sorted(set(grid.values()))}
        totals = Counter(dict.fromkeys(bodies, 0))
        totals[output] += count
        for key in grid.values():
            if returned := bodies[key]["item"]:
                totals[returned] += 1
        return dict(inventory_after=dict(totals), crafting_remainders=bodies)

    def check_used(self, cases):
        used = {key for case in cases for key in case["crafting_remainders"]}
        if unused := self.manual.keys() - used:
            raise ValueError("unused crafting remainder rules: " + ", ".join(sorted(unused)))


def checks(expectations, *, marker):
    totals = Counter(expectations["inventory_after"])
    totals[marker] += 1
    for key, count in sorted(totals.items()):
        result = f"Found {count} matching item" if count else "No items were found.*"
        yield f"await-cmd 10 ^{result} && clear crafter {key} 0"
    # The player started with an empty inventory. Count any extra item that
    # might have escaped the named checks, without modifying the inventory.
    yield f"await-cmd 10 ^Found {sum(totals.values())} matching item && clear crafter * 0"
