"""Audit the pinned CommonSetup villager additions against a trusted Farmer's Delight package."""

import argparse
import hashlib
import json
from pathlib import Path
import sys

PORT = Path(__file__).resolve().parent
sys.path.insert(0, str(PORT.parents[1] / "scripts"))
import port_item_probe as probe
import port_items
import port_probe
from port_jar import Release

SOURCE = "vectorwing/farmersdelight/common/"
ITEMS = SOURCE + "registry/ModItems"
SETUP = SOURCE + "CommonSetup"
VILLAGER = "net/minecraft/world/entity/npc/Villager"
SUPPLIER = "Ljava/util/function/Supplier;"
ITEM = "net/minecraft/world/item/Item"


class Additions(port_items.Registrations):
    markers = (b"registerItemSetAdditions", b"ModItems")

    def __call__(self, kind, name, raw):
        if name in {ITEMS + ".class", SETUP + ".class"}:
            super().__call__(kind, name, raw)


def entries(code, fields):
    """Only the reviewed 1.3.4 straight-line union and map update. No class loading."""
    def take(*ops):
        nonlocal code
        if code[:len(ops)] != list(ops):
            raise ValueError("villager setup changed; review the new release")
        code = code[len(ops):]

    def item():
        if not code or code[0] not in fields:
            raise ValueError("unresolved item supplier")
        name = fields[code[0]]
        take(code[0], ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;"),
             ("CHECKCAST", ITEM))
        return name

    take(("STATIC",), ("INT", "7"), ("ARRAY", ITEM))
    diet = {}
    for i in range(7):
        take(("DUP",), ("INT", str(i)))
        name = item()
        if name in diet:
            raise ValueError("duplicate villager pickup item")
        diet[name] = None
        take(("AASTORE",))
    take(("INVOKESTATIC", "com/google/common/collect/Sets", "newHashSet", "([Ljava/lang/Object;)Ljava/util/HashSet;"),
         ("STORE", "0"), ("LOAD", "0"), ("GETSTATIC", VILLAGER, "WANTED_ITEMS", "Ljava/util/Set;"),
         ("INVOKEINTERFACE", "java/util/Set", "addAll", "(Ljava/util/Collection;)Z"), ("POP",), ("LOAD", "0"),
         ("INVOKESTATIC", "com/google/common/collect/ImmutableSet", "copyOf",
          "(Ljava/util/Collection;)Lcom/google/common/collect/ImmutableSet;"),
         ("PUTSTATIC", VILLAGER, "WANTED_ITEMS", "Ljava/util/Set;"),
         ("NEW", "java/util/HashMap"), ("DUP",), ("INVOKESPECIAL", "java/util/HashMap", "<init>", "()V"),
         ("STORE", "1"))
    for _ in range(4):
        take(("LOAD", "1"))
        key = item()
        if key not in diet or diet[key] is not None or not code or code[0] not in [("INT", "1"), ("INT", "2")]:
            raise ValueError("ambiguous villager food points")
        diet[key] = {"nutrition": int(code[0][1])}
        take(code[0], ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
             ("INVOKEVIRTUAL", "java/util/HashMap", "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"),
             ("POP",))
    take(("LOAD", "1"), ("GETSTATIC", VILLAGER, "FOOD_POINTS", "Ljava/util/Map;"),
         ("INVOKEVIRTUAL", "java/util/HashMap", "putAll", "(Ljava/util/Map;)V"),
         ("LOAD", "1"), ("INVOKESTATIC", "com/google/common/collect/ImmutableMap", "copyOf",
                         "(Ljava/util/Map;)Lcom/google/common/collect/ImmutableMap;"),
         ("PUTSTATIC", VILLAGER, "FOOD_POINTS", "Ljava/util/Map;"), ("RETURN",))
    if code:
        raise ValueError("unexpected trailing setup")
    return diet


def index(jar):
    digest = json.loads((PORT / "module-lock.json").read_text(encoding="utf-8"))["sha256"]
    with jar.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != digest:
            raise ValueError("expected the release pinned in module-lock.json")
    reg = Additions()
    release = Release(jar, reg)
    if release.sha256 != digest:
        raise ValueError("release changed during inspection")
    methods = reg.methods()
    declared = {(name, factory) for ns, name, factory, _ in port_items.declarations(methods) if ns == "farmersdelight"}
    code = methods.get((ITEMS, "<clinit>", "()V"), [])
    call = ("INVOKESTATIC", ITEMS, "registerWithTab", f"(Ljava/lang/String;{SUPPLIER}){SUPPLIER}")
    fields = {}
    for i, op in enumerate(code):
        if i >= 3 and op[:2] == ("PUTSTATIC", ITEMS) and op[3:] == (SUPPLIER,) and code[i - 1] == call:
            key, factory = code[i - 3:i - 1]
            if key[0] == "STRING" and factory[0] == "SUPPLIER" and (key[1], factory[1:]) in declared:
                field = ("GETSTATIC", *op[1:])
                if field in fields:
                    raise ValueError("ambiguous item field")
                fields[field] = "farmersdelight:" + key[1]
    tables = next(port_items.method_groups([reg], "--tables"))
    return release, entries(tables.get((SETUP, "registerItemSetAdditions", "()V"), []), fields)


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
