"""Audit the pinned CommonSetup villager additions against a trusted Farmer's Delight package."""

import argparse
from collections import Counter
import json
from pathlib import Path
import sys

PORT = Path(__file__).resolve().parent
sys.path.insert(0, str(PORT.parents[1] / "scripts"))
import port_item_probe as probe
import port_items
import port_probe
from port_villager_diet import additions, selected_classes

SOURCE = "vectorwing/farmersdelight/common/"
ITEMS = SOURCE + "registry/ModItems"
SETUP = SOURCE + "CommonSetup"
SUPPLIER = "Ljava/util/function/Supplier;"


def item_fields(methods):
    declared = {(name, factory) for ns, name, factory, _ in port_items.declarations(methods) if ns == "farmersdelight"}
    code = methods.get((ITEMS, "<clinit>", "()V"), [])
    call = ("INVOKESTATIC", ITEMS, "registerWithTab", f"(Ljava/lang/String;{SUPPLIER}){SUPPLIER}")
    writes = Counter(op for op in code if op[:2] == ("PUTSTATIC", ITEMS) and op[3:] == (SUPPLIER,))
    fields = {}
    for i, op in enumerate(code):
        if i >= 3 and op[:2] == ("PUTSTATIC", ITEMS) and op[3:] == (SUPPLIER,) and code[i - 1] == call:
            key, factory = code[i - 3:i - 1]
            if key[0] == "STRING" and factory[0] == "SUPPLIER" and (key[1], factory[1:]) in declared:
                field = ("GETSTATIC", *op[1:])
                # Do not infer a supplier from the earlier recognized
                # registration if this same decoded initializer also writes
                # the field by an unrecognized path. Other methods/classes
                # and dynamic initialization remain outside this source proof.
                if writes[op] != 1 or field in fields:
                    raise ValueError("ambiguous item field")
                fields[field] = "farmersdelight:" + key[1]
    return fields


def index(jar):
    digest = json.loads((PORT / "module-lock.json").read_text(encoding="utf-8"))["sha256"]
    release, reg = selected_classes(jar, digest, (ITEMS, SETUP))
    fields = item_fields(reg.methods())
    tables = next(port_items.method_groups([reg], "--tables"))
    owners = {ITEMS, SETUP}
    if (any(key[0] not in owners for key in tables)
            or any(not any(key[:2] == (owner, "<type>") for key in tables) for owner in owners)):
        raise ValueError("selected class identity differs from its release member")
    diet = additions(tables.get((SETUP, "registerItemSetAdditions", "()V"), []), fields)
    if len(diet) != 7 or sum(food is not None for food in diet.values()) != 4:
        raise ValueError("pinned villager setup no longer matches reviewed counts")
    return release, diet


def prepare(records, directory, packages, _):
    indexed = [index(Path(records[0]["jar"]))]
    report, _, diet = next(port_probe.stage_releases(records, directory, packages, probe.PROBE, indexed))
    checks, rows = [], []
    for key, food in diet.items():
        probe.add_item(key, {"#minecraft:villager_picks_up": True, "minecraft:villager_food": food}, checks, rows)
    port_probe.build_probe(directory, probe.PROBE, "items", rows, probe.DEPENDENCIES)
    return [dict(report, checks=checks, review=[])], checks


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--verify-items", type=Path, help="directory with a trusted prebuilt farmersdelight.mmc")
    parser.add_argument("--bin-dir", type=Path)
    parser.add_argument("--port-number", type=int)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.verify_items is None:
            print(json.dumps(index(args.jar)[1], sort_keys=True, indent=2))
            return 0
        if not args.port_number:
            parser.error("--verify-items needs a free --port-number")
        args.select, args.with_package = [], []
        records = [dict(jar=str(args.jar.resolve()), port=str(PORT))]
        return port_probe.run("items", probe.PROBE, records, args, prepare, probe.apply_results, {"registered", "match"})
    except (ValueError, OSError, RuntimeError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
