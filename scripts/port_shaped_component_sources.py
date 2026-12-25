"""Source-only evidence for a shaped recipe that transfers one declared component.

Matches one exact straight constructor and its guarded fresh-result callback.
A source holder is not a runtime loader assignment, a crafting-grid placement
guarantee, a codec schema, or permission to generate a flattened recipe.
"""

import argparse
import hashlib
import json
import re
import zipfile
from collections import Counter
from pathlib import Path

from port_crop_interactions import versioned_classes
from port_factories import discover
from port_factory_components import ROOT as COMPONENT_ROOT, resolve as component_sources
from port_factory_crafting_results import ERASED, INPUT, METHOD, STACK, TYPED, TYPE
from port_factory_crafting_serializers import CHAMELEON, REGISTER, SERVICE, resolve as recipe_sources
from port_factory_named_sources import registrations, sealed_initializer
from port_factory_receivers import ClassIndex, MAX_RECEIVER_CLASS, OWNER
from port_factory_variants import holders
from port_items import Registrations, method_groups
from port_jar import Release, identifier

MC = "net/minecraft/"
ITEM = MC + "world/item/Item"
ITEMS = MC + "world/item/Items"
LIKE = MC + "world/level/ItemLike"
INGREDIENT = MC + "world/item/crafting/Ingredient"
PATTERN = MC + "world/item/crafting/ShapedRecipePattern"
SHAPED = MC + "world/item/crafting/ShapedRecipe"
CATEGORY = MC + "world/item/crafting/CraftingBookCategory"
ITEM_ROOT = ("GETSTATIC", MC + "core/registries/BuiltInRegistries", "ITEM", f"L{MC}core/DefaultedRegistry;")
ENTRY = REGISTER[2].rpartition(")")[2]
ENTRY_GET = ("INVOKEINTERFACE", ENTRY[1:-1], "get", "()Ljava/lang/Object;")
EMPTY = ("GETSTATIC", STACK, "EMPTY", f"L{STACK};")
INPUT_ITEM = ("INVOKEVIRTUAL", INPUT, "getItem", f"(I)L{STACK};")
STACK_ITEM = ("INVOKEVIRTUAL", STACK, "getItem", f"()L{ITEM};")
STACK_GET = ("INVOKEVIRTUAL", STACK, "get", f"(L{TYPE};)Ljava/lang/Object;")
STACK_SET = ("INVOKEVIRTUAL", STACK, "set", f"(L{TYPE};Ljava/lang/Object;)Ljava/lang/Object;")
NEW_STACK = ("INVOKESPECIAL", STACK, "<init>", f"(L{LIKE};)V")
CTOR = f"(L{CATEGORY};)V"
VANILLA = {ITEM, ITEMS, LIKE, INGREDIENT, PATTERN, SHAPED, CATEGORY, STACK, TYPE, INPUT,
           MC + "core/HolderLookup$Provider", MC + "world/item/crafting/RecipeInput",
           MC + "core/registries/BuiltInRegistries", MC + "core/NonNullList", MC + "core/Registry",
           MC + "core/DefaultedRegistry", "java/util/Optional", "java/util/function/Supplier"}
API = {CHAMELEON, ENTRY[1:-1], SERVICE[1], SERVICE[3][1:-1]}


def load(slot):
    return ("LOAD", str(slot))


def entry(op):
    return (len(op) == 4 and op[0] == "GETSTATIC" and op[3] == ENTRY and OWNER.fullmatch(op[1])
            and not op[1].startswith(MC) and re.fullmatch(r"[A-Za-z0-9_$]+", op[2]))


def ingredient(index, source):
    return [("DUP",), ("INT", str(index)), ("INT", "1"), ("ARRAY", LIKE), ("DUP",), ("INT", "0"),
            *source, ("AASTORE",),
            ("INVOKESTATIC", INGREDIENT, "of", f"([L{LIKE};)L{INGREDIENT};"), ("AASTORE",)]


def shaped_constructor(body):
    """Only a three-cell symmetric constructor, with a single bound middle entry."""
    if len(body) != 54:
        return
    outer, donor, result = body[17], body[27], body[48]
    if (len(outer) != 4 or outer[:2] != ("GETSTATIC", ITEMS) or outer[3] != f"L{ITEM};"
            or not re.fullmatch(r"[A-Z0-9_]+", outer[2]) or not entry(donor) or not entry(result)
            or donor == result):
        return
    if body != [
        ("INSTANCE",), load(0), ("TEXT",), load(1), ("NEW", PATTERN), ("DUP",), ("INT", "3"), ("INT", "1"),
        ("GETSTATIC", INGREDIENT, "EMPTY", f"L{INGREDIENT};"), ("INT", "3"), ("ARRAY", INGREDIENT),
        *ingredient(0, [outer]), *ingredient(1, [donor, ENTRY_GET, ("CHECKCAST", LIKE)]),
        *ingredient(2, [outer]),
        ("INVOKESTATIC", MC + "core/NonNullList", "of", f"(Ljava/lang/Object;[Ljava/lang/Object;)L{MC}core/NonNullList;"),
        ("INVOKESTATIC", "java/util/Optional", "empty", "()Ljava/util/Optional;"),
        ("INVOKESPECIAL", PATTERN, "<init>", f"(IIL{MC}core/NonNullList;Ljava/util/Optional;)V"),
        ("NEW", STACK), ("DUP",), result, ENTRY_GET, ("CHECKCAST", LIKE), NEW_STACK,
        ("INVOKESPECIAL", SHAPED, "<init>", f"(Ljava/lang/String;L{CATEGORY};L{PATTERN};L{STACK};)V"), ("RETURN",),
    ]:
        return
    return outer, donor, result


def transfer(tables, sites, owner):
    """Require exact same holder read/write and return the just-allocated stack."""
    if ((owner, "<type>", SHAPED) not in tables or any(
            ("PUBLIC",) not in sites.get(k, ()) for k in
            ((owner, "<init>", CTOR), (owner, METHOD, TYPED), (owner, METHOD, ERASED)))):
        return
    if tables.get((owner, METHOD, ERASED)) != [
        ("INSTANCE",), load(0), load(1), ("CHECKCAST", INPUT), load(2),
        ("INVOKEVIRTUAL", owner, METHOD, TYPED), ("ARETURN",),
    ]:
        return
    base = shaped_constructor(tables.get((owner, "<init>", CTOR), []))
    body = tables.get((owner, METHOD, TYPED), [])
    if not base or len(body) != 50:
        return
    outer, donor, result = base
    component, cast = body[37], body[45]
    if (not entry(component) or component in (donor, result) or len(cast) != 2 or cast[0] != "CHECKCAST"
            or not OWNER.fullmatch(cast[1]) or cast[1].startswith(MC)):
        return
    operand = [component, ENTRY_GET, ("CHECKCAST", TYPE)]

    def choose(cell):
        return [load(1), ("INT", str(cell)), INPUT_ITEM, ("STORE", "3")]

    if body != [
        ("INSTANCE",), *choose(1), load(3), EMPTY, ("IF_ACMPNE", "11"),
        *choose(4), load(3), EMPTY, ("IF_ACMPNE", "18"), *choose(7), load(3),
        ("INVOKEVIRTUAL", STACK, "isEmpty", "()Z"), ("IFNE", "26"), load(3), STACK_ITEM,
        donor, ENTRY_GET, ("IF_ACMPEQ", "28"), EMPTY, ("ARETURN",),
        ("NEW", STACK), ("DUP",), result, ENTRY_GET, ("CHECKCAST", LIKE), NEW_STACK, ("STORE", "4"),
        load(4), *operand, load(3), *operand, STACK_GET, cast, STACK_SET, ("POP",), load(4), ("ARETURN",),
    ]:
        return
    return outer, donor[1:], result[1:], component[1:], cast[1]


def literal_fields(tables, sites, root, descriptor, discovered):
    """Count all observed literal reads ahead of supplier/holder validation."""
    anchors, counts = {}, Counter()
    for caller in tables:
        if caller[1:] != ("<clinit>", "()V"):
            continue
        body, finals = sealed_initializer(tables, sites, caller)
        if any(op[0].endswith("RETURN") for op in body[1:-1]):
            continue
        roots = {f: (start, ns) for start, f, ns in holders(body, finals, root) if f[2] == f"L{CHAMELEON};"}
        for i, (receive, key) in enumerate(zip(body, body[1:])):
            if receive[0] != "GETSTATIC" or receive[1:] not in roots or key[0] != "STRING":
                continue
            start, ns = roots[receive[1:]]
            if i <= start or not all(identifier(segment) for segment in key[1].split("/")):
                continue
            name = f"{ns}:{key[1]}"
            counts[name] += 1
            anchors[caller, i + 1, name] = body[start - 4] == SERVICE
    result, ambiguous = {}, set()
    signatures = {x["factory"][2] for x in discovered if x["factory"][2].startswith("()L")
                  and (descriptor is None or descriptor == x["factory"][2]) and x["register"] == REGISTER}
    for sig in signatures:
        for metadata, pc, name, field in registrations(tables, sites, discovered, root, sig):
            caller = metadata["caller"]
            if (metadata["register"] != REGISTER or counts[name] != 1 or not anchors.get((caller, pc, name))
                    or ("SAM", str(pc), "()Ljava/lang/Object;", sig) not in sites.get(caller, ())):
                continue
            if field in result:
                ambiguous.add(field)
            result[field] = name
    return {field: name for field, name in result.items() if field not in ambiguous}


def linked(hit, items, components, component_codecs):
    """A type name or a same-named field is not a registration identity."""
    outer, donor, result, component, value_type = hit
    named = items.get(donor), items.get(result), components.get(component)
    if not all(named) or len(set(named)) != 3 or len({v.split(":", 1)[0] for v in named}) != 1:
        return
    matches = [x for x in component_codecs if x["field"] == component and x["id"] == named[2]]
    if len(matches) != 1:
        return
    codecs = matches[0]["codecs"]
    if any(codecs.get(kind, {}).get("field", ("",))[0] != value_type or not codecs[kind].get("sha256")
           for kind in ("persistent", "network")):
        return
    return dict(input_holder=donor, input_item=named[0], result_holder=result, result_item=named[1],
                copied_component_holder=component, copied_component=named[2], component_class=value_type,
                shape=dict(width=3, height=1, outside_item_field=outer[1:]),
                donor_index_operands=[1, 4, 7], result_stack="fresh", arbitrary_component_copy="not_observed_in_callback",
                empty_component="not_evaluated", literal_identity_scope="recognized_straight_initializers",
                status="source_only", native_generation="not_generated")


def relevant_owners(archive, release, shadows):
    owners = set()
    for info in archive.infolist():
        name = info.filename
        if not name.endswith(".class") or name.startswith("META-INF/") or info.file_size > MAX_RECEIVER_CLASS:
            continue
        raw = archive.read(info)
        if CHAMELEON.encode() not in raw or ITEM_ROOT[1].encode() not in raw:
            continue
        if b"ITEM" not in raw and b"DATA_COMPONENT_TYPE" not in raw:
            continue
        if hashlib.sha256(raw).hexdigest() != release.hashes.get(("class", name)):
            raise ValueError("release changed during component transfer review")
        owners.add(name[:-6])
    if len(owners) <= 12 and not owners & shadows:
        return owners
    return set()


def api_types(index):
    tables, sites = index.tables["--tables"], index.tables["--factory-services"]
    sigs = index.tables["--settings-facades"]
    create = SERVICE[3][1:-1], "create", f"(L{MC}core/Registry;Ljava/lang/String;)L{CHAMELEON};"
    return (all(("INTERFACE",) in sites.get((c, "<factory-service>", "-"), ()) for c in API - {SERVICE[1]})
            and all(sigs.get(key) == [("INTERFACE_INSTANCE",)] for key in (create, REGISTER))
            and ("STATIC", *SERVICE[2:]) in tables.get((SERVICE[1], "<fields>", "-"), ()))


def scan(path):
    reader = Registrations()
    reader.markers = (b"(Ljava/lang/String;Ljava/util/function/",)
    release = Release(path, reader, normalize=False)
    result = dict(archive_sha256=release.sha256, component_transfers={})
    shadows = versioned_classes(release.hashes)
    if shadows & (API | VANILLA) or any(("class", c + ".class") in release.hashes for c in VANILLA):
        return result
    recipes = [row for row in recipe_sources(release) if row["loader"] == "chameleon"]
    if not recipes or len(recipes) > 12:
        return result
    with zipfile.ZipFile(path) as archive:
        owners = relevant_owners(archive, release, shadows)
        if not owners:
            return result
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>",
                                                     "--settings-facades": "<settings-facade>"})
        index.add(owners | API | ({r["constructor"][0] for r in recipes} - shadows))
        if not api_types(index):
            return result
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        discovered = list(discover(tables))
        items = literal_fields(tables, sites, ITEM_ROOT, None, discovered)
        components = literal_fields(tables, sites, COMPONENT_ROOT, f"()L{TYPE};", discovered)
        codecs = component_sources(release, tables, discovered)
        for recipe in recipes:
            owner = recipe["constructor"][0]
            if not (hit := transfer(tables, sites, owner)) or not (row := linked(hit, items, components, codecs)):
                continue
            names = API | {owner, recipe["factory"][0], hit[1][0], hit[2][0], hit[3][0], hit[4]}
            if (names & shadows or not all(("class", name + ".class") in release.hashes for name in names)
                    or any(not resource["path"].startswith(recipe["id"].split(":")[0] + "/recipe/")
                           for resource in recipe["resources"])
                    or row["input_item"].split(":")[0] != recipe["id"].split(":")[0]):
                continue
            row["sources"] = {name: release.hashes["class", name + ".class"] for name in sorted(names)}
            row["recipe_resources"] = recipe["resources"]
            result["component_transfers"][recipe["id"]] = row
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    try:
        print(json.dumps(scan(parser.parse_args(argv).jar), indent=2, sort_keys=True))
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        parser.exit(2, f"{exc}\n")


if __name__ == "__main__":
    main()
