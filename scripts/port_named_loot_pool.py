"""Review a pinned Zeta weighted entry and compare named and positional pool selection."""

import argparse
import hashlib
import json
import re
import struct
import tomllib
import zipfile
from pathlib import Path

from port_classfile import read_classes
from port_jar import MAX_ENTRIES, decode, safe_path

ZETA = "org/violetmoon/zeta/"
EVENT = ZETA + "event/play/loading/ZLootTableLoad"
EVENT_SIG = "(L" + EVENT + ";)V"
MODULE = "L" + ZETA + "module/ZetaLoadModule;"
PLAY = "L" + ZETA + "event/bus/PlayEvent;"
CONFIG = "L" + ZETA + "config/Config;"
ACCESSOR = ZETA + "mixin/mixins/AccessorLootPool"
LOOT = "net/minecraft/world/level/storage/loot/"
BUILTIN = LOOT + "BuiltInLootTables"
TABLE, POOL = LOOT + "LootTable", LOOT + "LootPool"
BUILDER = LOOT + "entries/LootPoolSingletonContainer$Builder"
LOCATION = "net/minecraft/resources/ResourceLocation"
RESOURCE = "net/minecraft/resources/ResourceKey"
LIST = "Ljava/util/List;"
STRING = "Ljava/lang/String;"
ARRAY = "java/util/ArrayList"
SYMBOL = re.compile(r"[A-Za-z_$][A-Za-z0-9_$]{0,99}")
CLASS = re.compile(r"(?:[A-Za-z_][A-Za-z_0-9]*/)+[A-Za-z_$][A-Za-z_0-9$]*")
NAME = re.compile(r"[A-Za-z0-9_./:-]{1,128}")
MANIFEST = "META-INF/neoforge.mods.toml"


def require(ok, problem):
    if not ok:
        raise ValueError(problem)


def shape(value, keys):
    return isinstance(value, dict) and value.keys() == set(keys.split())


def digest(value, size):
    return isinstance(value, str) and len(value) == size and re.fullmatch("[0-9a-f]+", value)


def table_member(archive, path):
    files = [entry for entry in archive.infolist() if entry.filename == path]
    require(len(files) == 1 and 0 < files[0].file_size <= 128 << 10,
            f"expected one bounded {path}")
    return archive.read(files[0])


def pinned_module(path, pin, owner, mod):
    path = safe_path(path)
    require(path.stat().st_size <= 64 << 20, "source release exceeds 64 MiB")
    with path.open("rb") as stream:
        require(hashlib.file_digest(stream, "sha512").hexdigest() == pin["sha512"],
                f"{pin['version']}: exact release SHA-512 mismatch")
        stream.seek(0)
        with zipfile.ZipFile(stream) as archive:
            entries = archive.namelist()
            require(len(entries) <= MAX_ENTRIES, "too many release entries")
            target = owner + ".class"
            require(not any(n.startswith("META-INF/versions/") and n.split("/", 3)[-1] == target for n in entries),
                    "review a versioned override of the selected module")
            raw = table_member(archive, target)
            meta = tomllib.loads(table_member(archive, MANIFEST).decode("utf-8-sig"))
    mods = meta.get("mods")
    groups = meta.get("dependencies")
    require(meta.get("modLoader") == "javafml" and isinstance(mods, list) and len(mods) == 1
            and isinstance(mods[0], dict) and mods[0].get("modId") == mod
            and mods[0].get("version") == pin["version"] and isinstance(groups, dict),
            "release metadata does not match the pinned NeoForge module")
    deps = groups.get(mod)
    require(isinstance(deps, list) and all(isinstance(d, dict) for d in deps), "review dependency manifest")
    zeta = [d for d in deps if d.get("modId") == "zeta"]
    require(len(zeta) == 1 and (zeta[0].get("type"), zeta[0].get("side"), zeta[0].get("ordering")) ==
            ("required", "BOTH", "AFTER") and isinstance(zeta[0].get("versionRange"), str),
            "expected one required common Zeta dependency")
    return raw, zeta[0]["versionRange"]


def lifecycle(hook, owner, method, category):
    modules = [a for a in hook.get("annotations", []) if a.get("@") == MODULE]
    require(hook.get("owner") == owner and len(modules) == 1 and modules[0].get("category") == category
            and modules[0].keys() <= {"@", "category", "description"},
            "expected the reviewed Zeta module category and no extra lifecycle options")
    handlers = [row for row in hook.get("methods", []) if row.get("method") == method + EVENT_SIG]
    require(len(handlers) == 1 and handlers[0].get("annotations") == [{"@": PLAY}],
            "expected exactly the reviewed PlayEvent subscriber")
    return dict(module=MODULE, category=category, handler=method + EVENT_SIG,
                event=PLAY, state="declared_lifecycle_only")


def guard_shape(field):
    return [
        ("LOAD", "1"), ("INVOKEINTERFACE", EVENT, "getName", f"()L{LOCATION};"),
        ("GETSTATIC", BUILTIN, field, f"L{RESOURCE};"),
        ("INVOKEVIRTUAL", RESOURCE, "location", f"()L{LOCATION};"),
        ("INVOKEVIRTUAL", LOCATION, "equals", "(Ljava/lang/Object;)Z"),
    ]


def insertion_shape(owner, pool, item, item_type, slot, entries, after):
    """The matcher expects a separate collection that preserves old weighted entries."""
    return [
        ("LOAD", "1"), ("INVOKEINTERFACE", EVENT, "getTable", f"()L{TABLE};"), ("STRING", pool),
        ("INVOKEVIRTUAL", TABLE, "getPool", f"({STRING})L{POOL};"),
        ("STORE", slot), ("LOAD", slot), ("IFNULL", str(after)),
        ("NEW", ARRAY), ("DUP",), ("LOAD", slot), ("CHECKCAST", ACCESSOR),
        ("INVOKEINTERFACE", ACCESSOR, "zeta$getLootPoolEntries", "()" + LIST),
        ("INVOKESPECIAL", ARRAY, "<init>", "(Ljava/util/Collection;)V"), ("STORE", entries),
        ("LOAD", entries), ("GETSTATIC", owner, item, item_type),
        ("INVOKESTATIC", LOOT + "entries/LootItem", "lootTableItem",
         f"(Lnet/minecraft/world/level/ItemLike;)L{BUILDER};"),
        ("INVOKEVIRTUAL", BUILDER, "build", f"()L{LOOT}entries/LootPoolEntryContainer;"),
        ("INVOKEVIRTUAL", ARRAY, "add", "(Ljava/lang/Object;)Z"), ("POP",),
        ("LOAD", slot), ("CHECKCAST", ACCESSOR), ("LOAD", entries),
        ("INVOKEINTERFACE", ACCESSOR, "zeta$setLootPoolEntries", "(" + LIST + ")V"),
    ]


def named_insertion(code, owner, field):
    prefix = guard_shape(field)
    starts = [i for i in range(len(code)) if code[i:i + len(prefix)] == prefix]
    require(len(starts) == 1, "expected one exact built-in loot table guard")
    start = starts[0]
    body = start + len(prefix) + 1
    after = body + 24
    require(after < len(code) and code[body - 1] == ("IFEQ", str(after)),
            "expected the table guard to skip exactly the named-pool insertion")
    for i, op in enumerate(code):
        if start <= i < after:
            continue
        if op[0].startswith("IF") or op[0] in ("GOTO", "GOTO_W"):
            require(len(op) == 2 and op[1].isdigit()
                    and i < int(op[1]) < len(code) and not (i < start < int(op[1])),
                    "review another path across the named-pool insertion")
        else:
            require(op[0] not in ("TABLESWITCH", "LOOKUPSWITCH", "JSR", "JSR_W", "RET", "ATHROW")
                    and not (i < start and op[0].endswith("RETURN")),
                    "review unhandled control flow around the named-pool insertion")
    pool, slot, entries, item = (code[body + i] for i in (2, 4, 13, 15))
    require(len(pool) == 2 and pool[0] == "STRING" and NAME.fullmatch(pool[1])
            and all(len(local) == 2 and local[0] == "STORE" and local[1].isdigit()
                    and 2 <= int(local[1]) <= 64 for local in (slot, entries)) and slot[1] != entries[1]
            and len(item) == 4 and item[:2] == ("GETSTATIC", owner) and SYMBOL.fullmatch(item[2])
            and item[3] in ("Lnet/minecraft/world/level/block/Block;", "Lnet/minecraft/world/item/Item;"),
            "expected an exact named pool, two independent locals, and a literal item field")
    require(code[body:after] == insertion_shape(owner, pool[1], item[2], item[3], slot[1], entries[1], after),
            "named-pool route must null-check, preserve existing entries, and append one default builder entry")
    return dict(selector=pool[1], table_symbol=BUILTIN + "." + field, item_field=item[2],
                missing_pool="skip", insertion="one_competing_item_entry",
                weight="builder_default", quality="builder_default", count="builder_default")


def unused_defaults(code, initializer, config, owner, fields):
    result = {}
    for name in fields:
        reference = (owner, name, "I")
        require(config.get(name + ":I", {}).get("@") == CONFIG
                and not any(op[1:] == reference for op in code),
                f"{name}: the marked-unused setting is undeclared or consumed by the handler")
        stores = [i for i, op in enumerate(initializer) if op == ("PUTSTATIC", *reference)]
        require(len(stores) == 1 and stores[0] > 0, f"{name}: expected one literal setting initializer")
        literal = initializer[stores[0] - 1]
        require(len(literal) == 2 and literal[0] == "INT", f"{name}: expected an integer initializer")
        result[name] = int(literal[1])
    return result


def bytecode(raw, source):
    frame = bytearray(struct.pack(">I", len(raw)) + raw)
    hook, = (json.loads(s) for s in read_classes("ReadPortHooks", frame))
    owner, method = source["class"], source["method"]
    event = lifecycle(hook, owner, method, source["category"])
    methods = {}
    for line in read_classes("ReadRegistrations", frame, "--tables"):
        actual, name, desc, *ops = line.split("\t")
        require(actual == owner and (name, desc) not in methods, "unexpected or duplicate bytecode owner")
        methods[name, desc] = [tuple(op.split()) for op in ops]
    require(("<type>", ZETA + "module/ZetaModule") in methods, "expected a direct Zeta module")
    handler = methods.get((method, EVENT_SIG), [])
    init = methods.get(("<clinit>", "()V"), [])
    require(handler[:1] == [("INSTANCE",)] and handler[-1:] == [("RETURN",)]
            and init[:1] == [("STATIC",)] and init[-1:] == [("RETURN",)]
            and all(op[0] not in ("GOTO", "GOTO_W", "ATHROW", "TABLESWITCH", "LOOKUPSWITCH")
                    and not op[0].startswith("IF") for op in init[1:]), "review opaque loot handler or settings initializer")
    source_route = named_insertion(handler[1:], owner, source["table_symbol"])
    unused = unused_defaults(handler[1:], init[1:], hook.get("config", {}), owner, source["unused_settings"])
    return dict(lifecycle=event, route=source_route, declared_but_unused_settings=unused)


def project(selector, index, names):
    """Compare only selection in a supplied layout; never execute a loaded datapack."""
    require(isinstance(names, list) and len(names) <= 64
            and all(isinstance(name, str) and NAME.fullmatch(name) for name in names), "invalid review pool layout")
    matches = [i for i, name in enumerate(names) if name == selector]
    indexed = index if index < len(names) else None
    if len(matches) > 1:
        return dict(named_index=None, native_index=indexed, verdict="ambiguous_named_pool_review")
    named = matches[0] if matches else None
    verdict = ("no_pool_selected" if named is None and indexed is None else
               "matching_selection_only" if named == indexed else "different_pool_selection")
    return dict(named_index=named, native_index=indexed, verdict=verdict)


def audit(paths, native_path, policy):
    require(shape(policy, "source releases native layouts"), "expected an exact named-pool review policy")
    source, native, releases, layouts = (policy[k] for k in ("source", "native", "releases", "layouts"))
    text = lambda v, rx: isinstance(v, str) and len(v) <= 256 and rx.fullmatch(v)
    require(shape(source, "mod class method category table_symbol unused_settings")
            and all(text(source[k], SYMBOL) for k in ("mod", "method", "category", "table_symbol"))
            and text(source["class"], CLASS) and isinstance(source["unused_settings"], list)
            and len(source["unused_settings"]) <= 8
            and all(text(v, SYMBOL) for v in source["unused_settings"]), "invalid source selectors")
    require(isinstance(releases, list) and 1 <= len(releases) == len(paths) <= 4
            and all(shape(r, "version sha512") and text(r["version"], NAME) and digest(r["sha512"], 128)
                    for r in releases) and len({r["sha512"] for r in releases}) == len(paths)
            and len({r["version"] for r in releases}) == len(paths),
            "expected distinct pinned source releases")
    require(shape(native, "source_sha256 pool_index count weight quality")
            and digest(native["source_sha256"], 64)
            and all(type(native[k]) is int and 0 <= native[k] <= 4096 for k in ("pool_index", "count", "weight", "quality"))
            and native["count"] > 0 and native["weight"] > 0,
            "expected exact reviewed native facts")
    native_path = safe_path(native_path)
    require(native_path.stat().st_size <= 128 << 10
            and hashlib.sha256(native_path.read_bytes()).hexdigest() == native["source_sha256"],
            "native source changed; review its positional pool facts again")
    require(isinstance(layouts, dict) and 1 <= len(layouts) <= 16 and all(text(k, NAME) for k in layouts),
            "expected bounded explicit comparison layouts")
    payloads = [pinned_module(path, pin, source["class"], source["mod"]) for path, pin in zip(paths, releases, strict=True)]
    require(all(raw == payloads[0][0] for raw, _ in payloads), "selected module changed across pinned releases")
    proof = bytecode(payloads[0][0], source)
    return dict(scope="source_review_only", class_sha256=hashlib.sha256(payloads[0][0]).hexdigest(),
                zeta_ranges={pin["version"]: value for pin, (_, value) in zip(releases, payloads, strict=True)},
                **proof, native_reviewed_facts=native,
                pool_layouts={name: project(proof["route"]["selector"], native["pool_index"], layout)
                              for name, layout in layouts.items()})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipt", type=Path)
    parser.add_argument("native_source", type=Path)
    parser.add_argument("jar", type=Path, nargs="+")
    parser.add_argument("--check", action="store_true", help="verify the locked source-review receipt")
    args = parser.parse_args()
    try:
        path = safe_path(args.receipt)
        require(path.stat().st_size <= 64 << 10, "oversized weighted pool receipt")
        receipt, _ = decode(path.read_bytes(), path)
        require(shape(receipt, "format policy expected") and type(receipt["format"]) is int
                and receipt["format"] == 1, "unsupported weighted pool receipt")
        actual = audit(args.jar, args.native_source, receipt["policy"])
        if args.check:
            require(json.dumps(actual, sort_keys=True) == json.dumps(receipt["expected"], sort_keys=True),
                    "named-pool source evidence changed; review, do not claim gameplay")
            print(f"{len(args.jar)} exact releases; {len(actual['pool_layouts'])} named/index controls; source review only")
        else:
            print(json.dumps(actual, indent=2))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
