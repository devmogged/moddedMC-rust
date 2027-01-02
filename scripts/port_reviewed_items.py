"""Cross-check reviewed supplier catalogs against a pinned JAR and optional trusted package.

These are manual component expectations, not defaults derived from custom Java code.
The static check only proves that the named supplier call sites match the review.
"""

import argparse
import hashlib
import json
import math
import re
import tomllib
import zipfile
from pathlib import Path

import port_factories
import port_item_probe
import port_probe
from port_items import FORGE, ITEM
from port_conditions import MOD_ID
from port_crafting import item
from port_jar import Release, safe_path

CLASS = re.compile(r"(?:[A-Za-z_$][A-Za-z0-9_$]*/)*[A-Za-z_$][A-Za-z0-9_$]*")
SUPPLIER = "Ljava/util/function/Supplier;"
SIGNATURE = f"(Ljava/lang/String;{SUPPLIER}){SUPPLIER}"
FORGE_SIGNATURE = f"(Ljava/lang/String;{SUPPLIER})Lnet/minecraftforge/registries/RegistryObject;"
FORGE_WRAPPER = dict(owner=FORGE, method="register", opcode="INVOKEVIRTUAL", item_type=ITEM)
FIELDS = {"sha256", "namespace", "package", "wrapper", "catalogs", "food", "damage", "enchantability", "rarity"}


def table(value, fields):
    if not isinstance(value, dict) or value.keys() != fields:
        raise ValueError(f"expected exactly {sorted(fields)}")
    return value


def positive(n):
    if type(n) is not int or not 1 <= n <= 2**31 - 1:
        raise ValueError("expected a positive integer")
    return n


def foods(spec):
    table(spec, {"nutrition", "saturation"})
    saturation = spec["saturation"]
    if type(saturation) not in (int, float) or not 0 <= saturation <= 3.4e38 or not math.isfinite(saturation):
        raise ValueError("expected finite nonnegative saturation")
    return {"nutrition": positive(spec["nutrition"]), "saturation": float(saturation)}


def reviewed_wrapper(raw):
    """An ordinary wrapper covers every named row. Forge may scope a review
    to concrete, directly observed constructor groups at the same call site.
    This never makes unobserved factories or constructor semantics implicit.
    """
    if not isinstance(raw, dict):
        raise ValueError("invalid reviewed wrapper")
    wrapper = dict(raw)
    if "forge_constructors" not in wrapper:
        return table(wrapper, {"owner", "method", "opcode", "item_type"}), None
    groups = wrapper.pop("forge_constructors")
    if wrapper != FORGE_WRAPPER or not isinstance(groups, dict) or not groups:
        raise ValueError("expected an exact Forge DeferredRegister item wrapper and constructor groups")
    selected = {}
    for owner, paths in groups.items():
        if (not isinstance(owner, str) or not CLASS.fullmatch(owner)
                or not isinstance(paths, list) or not paths):
            raise ValueError("invalid Forge constructor group")
        for path in paths:
            if not isinstance(path, str) or path in selected:
                raise ValueError("non-unique Forge constructor selection")
            selected[path] = owner
    return wrapper, selected


def expectations(profile, report):
    """Require explicit per-caller inventories. No namespace inference from a registry wrapper."""
    table(profile, FIELDS)
    wrapper, selected = reviewed_wrapper(profile["wrapper"])
    if (not all(isinstance(s, str) for s in wrapper.values())
            or not all(CLASS.fullmatch(wrapper[k]) for k in ("owner", "item_type"))
            or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", wrapper["method"])
            or wrapper["opcode"] not in ("INVOKEINTERFACE", "INVOKEVIRTUAL", "INVOKESTATIC")):
        raise ValueError("invalid reviewed wrapper")
    if (not all(isinstance(profile[k], str) and MOD_ID.fullmatch(profile[k]) for k in ("package", "namespace"))
            or not isinstance(profile["sha256"], str) or not re.fullmatch("[0-9a-f]{64}", profile["sha256"])
            or profile["sha256"] != report["sha256"]):
        raise ValueError("invalid package, namespace or release digest")
    catalogs = profile["catalogs"]
    if not isinstance(catalogs, dict) or not catalogs:
        raise ValueError("expected explicit catalog classes")
    owners, fields = {}, {}
    for caller, groups in catalogs.items():
        if not CLASS.fullmatch(caller) or not isinstance(groups, dict) or not groups:
            raise ValueError("invalid catalog")
        for size, paths in groups.items():
            if (not re.fullmatch(r"[1-9][0-9]?", size) or int(size) > 64
                    or not isinstance(paths, list) or not paths):
                raise ValueError(f"{caller}: expected nonempty groups by stack size")
            for path in paths:
                if not isinstance(path, str) or len(path) + len(profile["namespace"]) >= 256 or path in owners:
                    raise ValueError(f"invalid or repeated path {path!r}")
                item(profile["namespace"] + ":" + path)
                owners[path] = caller
                fields[path] = {"minecraft:max_stack_size": int(size)}
    if len(owners) > 16384:
        raise ValueError("split the catalog into smaller reviews")
    seen = set()
    if selected is not None and selected.keys() != owners.keys():
        raise ValueError("Forge constructor groups must partition the reviewed item list")
    constructors = set(selected.values()) if selected else set()
    target = (wrapper["owner"], wrapper["method"], FORGE_SIGNATURE if selected else SIGNATURE)
    for row in report["factories"]:
        caller = row["caller"][0]
        if caller not in catalogs:
            continue
        path = row["path"]
        if selected is not None:
            # Never ignore a listed ID with a different/unresolved constructor,
            # or an extra directly observed member of a reviewed group.
            ctor = row.get("constructor")
            if path not in selected and ctor not in constructors:
                continue
            if (path not in selected or ctor != selected[path] or row.get("shape") != "supplier"
                    or row.get("review") is not None):
                raise ValueError(f"{caller}: unexpected Forge constructor for {path}")
        # A custom constructor may be opaque. The caller, named invocation,
        # exact return type and no-argument supplier still have to be resolved.
        if (owners.get(path) != caller or path in seen or row["opcode"] != wrapper["opcode"]
                or tuple(row["caller"][1:]) != ("<clinit>", "()V")
                or tuple(row["register"]) != target or row["factory"][0] != caller
                or row["factory"][2] != f"()L{wrapper['item_type']};"
                or row.get("review") not in (None, "unresolved factory body")):
            raise ValueError(f"{caller}: unexpected or ambiguous supplier {path}")
        seen.add(path)
    if missing := owners.keys() - seen:
        raise ValueError(f"unconfirmed supplier: {min(missing)}")
    for group in ("food", "damage", "enchantability", "rarity"):
        specs = profile[group]
        if not isinstance(specs, dict) or specs.keys() - seen:
            raise ValueError(f"invalid {group} keys")
        for path, value in specs.items():
            if group == "food":
                fields[path]["minecraft:food"] = foods(value)
            elif group == "damage":
                if fields[path]["minecraft:max_stack_size"] != 1:
                    raise ValueError("damageable items must be non-stackable")
                fields[path]["minecraft:max_damage"] = positive(value)
            elif group == "enchantability":
                fields[path]["minecraft:enchantable"] = {"value": positive(value)}
            else:
                if value not in ("common", "uncommon", "rare", "epic"):
                    raise ValueError("unknown rarity")
                fields[path]["minecraft:rarity"] = value
    # Food is an exhaustive table: the standard item checker also verifies its
    # absence on every unlisted item. The other component tables are selective.
    return {profile["namespace"] + ":" + key: dict(components=components) for key, components in fields.items()}


def run(args):
    raw = safe_path(args.fixture).read_bytes()
    profile = table(tomllib.loads(raw.decode("utf-8-sig")), FIELDS)
    if not isinstance(profile["sha256"], str) or not re.fullmatch("[0-9a-f]{64}", profile["sha256"]):
        raise ValueError("a pinned jar SHA-256 is required")
    report, _ = port_factories.scan(args.jar, digest=profile["sha256"])
    specs = expectations(profile, report)
    review = dict(source="manual", fixture_sha256=hashlib.sha256(raw).hexdigest(), named_suppliers=len(specs))
    if "forge_constructors" in profile["wrapper"]:
        review["scope"] = "named Forge constructor groups; not the whole registry"
    if not args.verify_items:
        if args.json:
            print(json.dumps(dict(**review, sha256=report["sha256"], native_checked=False, expected=specs)))
        else:
            if "scope" in review:
                print(review["scope"])
            print(f"{len(specs)} named suppliers confirmed; manual defaults NOT tested without --verify-items.")
        return 0

    def prepare(entries, directory, packages, patterns):
        release = Release(args.jar, normalize=False)
        if release.sha256 != profile["sha256"]:
            raise ValueError("release changed after factory scan")
        staged, _, _ = next(port_probe.stage_releases(entries, directory, packages, port_item_probe.PROBE,
                                                       [(release, None)]))
        if staged["package"] != profile["package"]:
            raise ValueError("package disagrees with review")
        checks = port_item_probe.build(directory, specs)
        return [dict(staged, checks=checks, review=[], expectations=review)], checks

    entries = [dict(jar=str(args.jar), port=str(Path("mods") / profile["package"]))]
    return port_probe.run("items", port_item_probe.PROBE, entries, args, prepare, port_item_probe.apply_results,
                          {"registered", "match"})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--verify-items", type=Path, metavar="TRUSTED_MODS")
    parser.add_argument("--bin-dir", type=Path)
    parser.add_argument("--port-number", type=int, default=25565)
    parser.add_argument("--json", action="store_true")
    parser.set_defaults(select=[], with_package=[])
    try:
        return run(parser.parse_args())
    except (ValueError, OSError, RuntimeError, zipfile.BadZipFile) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    raise SystemExit(main())
