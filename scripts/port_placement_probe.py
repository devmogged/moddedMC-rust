"""Compare constant Java placement decisions with native block-state flags, not gameplay."""

import argparse
import re
from collections import Counter
from pathlib import Path

import port_blocks as blocks
import port_probe
from port_classfile import class_members
from port_factory_strength import VANILLA
from port_items import method_groups
from port_jar import Release, identifier

PROBE = "port-placement-probe"
CONTEXT = "net/minecraft/world/item/context/BlockPlaceContext"
SIGNATURE = f"(L{blocks.STATE};L{CONTEXT};)Z"
SETTINGS = f"L{blocks.SETTINGS};"
HOLDER = "Lnet/minecraft/core/Holder;"
COPY = ("INVOKESTATIC", blocks.SETTINGS, "ofFullCopy", f"(L{blocks.BEHAVIOUR};){SETTINGS}")
PARENTS = VANILLA | {blocks.BASE + "DoublePlantBlock", blocks.BASE + "FlowerBlock"}
RESULTS = {"Y": True, "N": False, "M": "missing", "U": "unreadable"}


def valid_id(key):
    namespace, sep, path = key.partition(":")
    return len(key) <= 256 and bool(sep) and all(identifier(s) for s in (namespace, *path.split("/")))


def direct_copy(code, owner):
    """Only a literal vanilla copy, optionally after a vanilla effect and duration."""
    if (len(code) not in {6, 8} or code[:2] != [("NEW", owner), ("DUP",)]
            or code[-4][:2] != ("GETSTATIC", blocks.BASE + "Blocks")
            or code[-4][3:] != (f"L{blocks.BLOCK};",) or code[-3] != COPY
            or code[-1] != ("ARETURN",) or any("?" in op for op in code)):
        return False
    prefix = ""
    if len(code) == 8:
        if (code[2][:2] != ("GETSTATIC", "net/minecraft/world/effect/MobEffects")
                or code[2][3:] != (HOLDER,) or len(code[3]) != 2 or code[3][0] != "INT"
                or not re.fullmatch(r"-?\d{1,10}", code[3][1])):
            return False
        prefix = HOLDER + "I"
    return code[-2] == ("INVOKESPECIAL", owner, "<init>", f"({prefix}{SETTINGS})V")


def flower_constructor(tables, owner, code):
    """Evidence only: literal arguments forwarded unmodified to vanilla's flower constructor."""
    parent = blocks.BASE + "FlowerBlock"
    if len(code) != 8 or (owner, "<type>", parent) not in tables or not direct_copy(code, owner):
        return None
    effect, duration = code[2][2], int(code[3][1])
    # I2F is exact for all nonnegative integers through 2**24.
    if not re.fullmatch(r"[A-Z][A-Z0-9_]{0,127}", effect) or not 0 <= duration <= 2**24:
        return None
    if tables.get((owner, "<init>", code[-2][3])) == [
        ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("I2F",), ("LOAD", "3"),
        ("INVOKESPECIAL", parent, "<init>", f"({HOLDER}F{SETTINGS})V"), ("RETURN",),
    ]:
        return dict(mob_effect_field=effect, duration_argument=duration)
    return None


def declarations(methods, tables):
    """Bind literal instance overrides to unique registered factories. No subclasses inferred."""
    candidates = [(f"{ns}:{key}", factory) for ns, key, factory, _, _ in blocks.block_declarations(methods)]
    counts = Counter(key for key, _ in candidates)
    parents = {}
    for owner, name, parent in tables:
        if name != "<type>":
            continue
        if owner in parents and parents[owner] != parent:
            raise ValueError("ambiguous class parent in placement declarations")
        parents[owner] = parent
    found, review = {}, {}
    for key, factory in candidates:
        code = methods.get(factory, [])
        if not code or len(code[0]) != 2 or code[0][0] != "NEW":
            continue
        owner = code[0][1]
        body = tables.get((owner, "canBeReplaced", SIGNATURE))
        if body is None:
            continue
        if not valid_id(key) or counts[key] != 1:
            review[key] = "invalid or ambiguous block registration"
        elif (owner, "<private>", "canBeReplaced" + SIGNATURE) in tables:
            review[key] = "private canBeReplaced is not an override"
        elif body not in ([("INSTANCE",), ("INT", "0"), ("IRETURN",)],
                          [("INSTANCE",), ("INT", "1"), ("IRETURN",)]):
            review[key] = "nonconstant or unsupported canBeReplaced"
        elif (parents.get(owner) not in PARENTS or tables.get(factory, [])[:1] != [("STATIC",)]
              or factory[2] not in {f"()L{owner};", f"()L{blocks.BLOCK};"}
              or not direct_copy(code, owner)):
            review[key] = "unverified direct copy"
        else:
            found[key] = dict(owner=owner, factory=list(factory), copied=code[-4][2], expected=body[1][1] == "1")
            if arguments := flower_constructor(tables, owner, code):
                found[key]["flower_constructor"] = arguments
    return found, review


def index(path):
    reg = blocks.BlockRegistrations()
    release = Release(path, reg)
    if class_members(release.hashes).conservative_shadows:
        raise ValueError("versioned class members require separate placement review")
    methods, = method_groups([reg])
    tables, = method_groups([reg], "--tables", "--private-members")
    return release, declarations(methods, tables)


def queries(found, selectors):
    """A bare ID checks only its default. Explicit selectors must round-trip in full."""
    selected = selectors or sorted(found)
    if not 1 <= len(selected) <= 1024 or len(selected) != len(set(selected)):
        raise ValueError("select between 1 and 1024 distinct supported states")
    checks = []
    for selector in selected:
        key, sep, tail = selector.partition("[")
        if key not in found or not valid_id(key) or len(selector) > 512:
            raise ValueError(f"no unambiguous placement declaration for {key!r}")
        if sep:
            names = set()
            if not tail.endswith("]"):
                raise ValueError("invalid state selector")
            for pair in tail[:-1].split(","):
                name = pair.partition("=")[0]
                if not re.fullmatch(r"[a-z0-9_]+=[a-z0-9_.-]+", pair) or name in names:
                    raise ValueError("invalid or repeated state property")
                names.add(name)
        checks.append(dict(path=selector, default_only=not sep, **found[key]))
    return checks


def prepare(entries, directory, packages, selectors):
    if len(entries) != 1:
        raise ValueError("select one release")
    indexed = [index(entries[0]["jar"])]
    (report, _, (found, review)), = port_probe.stage_releases(entries, directory, packages, PROBE, indexed)
    checks = queries(found, selectors)
    port_probe.build_probe(directory, PROBE, "placement", [row["path"] + "\n" for row in checks])
    return [dict(report, checks=checks, review=review)], checks


def apply_results(log, checks):
    for check, actual in port_probe.responses("placement", log, checks, RESULTS):
        if isinstance(actual, bool):
            check["actual"] = actual
            check["status"] = "carrier match" if actual == check["expected"] else "carrier difference"
        else:
            check["status"] = actual


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port-dir", type=Path, required=True)
    parser.add_argument("--verify-placement", type=Path, required=True, help="trusted prebuilt .mmc directory")
    parser.add_argument("--state", dest="select", action="append", help="exact full selector, or ID for default only")
    parser.add_argument("--bin-dir", type=Path)
    parser.add_argument("--port-number", type=int, required=True, help="free local port for the isolated probe")
    parser.add_argument("--with-package", action="append", default=[])
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    entries = [dict(jar=str(args.jar.resolve()), port=str(args.port_dir.resolve()))]
    try:
        return port_probe.run("placement", PROBE, entries, args, prepare, apply_results, {"carrier match", "review"})
    except (ValueError, OSError, RuntimeError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
