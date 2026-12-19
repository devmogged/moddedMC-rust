"""Identify a bounded source-only copy-and-rewrite crafting result."""

import re

from port_factory_crafting_remainders import INPUT, MC, RECIPE_INPUT, STACK
from port_factory_receivers import OWNER

METHOD = "assemble"
PROVIDER = MC + "core/HolderLookup$Provider"
COMPOUND = MC + "nbt/CompoundTag"
CUSTOM = MC + "world/item/component/CustomData"
COMPONENTS = MC + "core/component/DataComponents"
TYPE = MC + "core/component/DataComponentType"
RECIPE = MC + "world/item/crafting/CustomRecipe"
TYPED_ARGS = f"(L{INPUT};L{PROVIDER};)"
TYPED = f"{TYPED_ARGS}L{STACK};"
ERASED = f"(L{RECIPE_INPUT};L{PROVIDER};)L{STACK};"
WRITER = f"(L{PROVIDER};L{COMPOUND};)L{COMPOUND};"
BUILTINS = {INPUT, RECIPE_INPUT, STACK, PROVIDER, COMPOUND, CUSTOM, COMPONENTS, TYPE, RECIPE}
BLOCK = ("GETSTATIC", COMPONENTS, "BLOCK_ENTITY_DATA", f"L{TYPE};")
DATA = ("GETSTATIC", COMPONENTS, "CUSTOM_DATA", f"L{TYPE};")
MEMBER = re.compile(r"[A-Za-z0-9_$]+")


def load(slot):
    return ("LOAD", str(slot))


def rewrite(field, component, writer, previous, result):
    """Read the context's encoder, call it with a copy, and set the copied stack."""
    return [
        load(3), field, load(2), load(previous),
        ("INVOKEVIRTUAL", CUSTOM, "copyTag", f"()L{COMPOUND};"), writer,
        ("INVOKESTATIC", CUSTOM, "of", f"(L{COMPOUND};)L{CUSTOM};"), ("STORE", str(result)),
        load(4), component, load(result),
        ("INVOKEVIRTUAL", STACK, "set", f"(L{TYPE};Ljava/lang/Object;)Ljava/lang/Object;"),
        ("POP",), load(4), ("ARETURN",),
    ]


def result_sites(owner, tables, sites):
    """Require exact public entry points and both complete branch/receiver paths."""
    if (tables.get((owner, "<type>", RECIPE)) != [] or any(
            ("PUBLIC",) not in sites.get((owner, METHOD, desc), ()) for desc in (TYPED, ERASED))):
        return None
    if tables.get((owner, METHOD, ERASED)) != [
        ("INSTANCE",), load(0), load(1), ("CHECKCAST", INPUT), load(2),
        ("INVOKEVIRTUAL", owner, METHOD, TYPED), ("ARETURN",),
    ]:
        return None
    body = tables.get((owner, METHOD, TYPED), ())
    if len(body) != 57:
        return None
    helper, stack_field, data_field, writer = (body[i] for i in (4, 11, 22, 26))
    if (len(helper) != 4 or helper[:2] != ("INVOKEVIRTUAL", owner)
            or not MEMBER.fullmatch(helper[2]) or not helper[3].startswith(TYPED_ARGS + "L")
            or not helper[3].endswith(";")):
        return None
    context = helper[3][len(TYPED_ARGS) + 1:-1]
    if (not OWNER.fullmatch(context)
            or tables.get(helper[1:], [])[:1] != [("INSTANCE",)]
            or len(stack_field) != 4 or stack_field[:2] != ("GETFIELD", context)
            or not MEMBER.fullmatch(stack_field[2]) or stack_field[3] != f"L{STACK};"
            or len(writer) != 4 or writer[0] != "INVOKEVIRTUAL"
            or not OWNER.fullmatch(writer[1]) or not MEMBER.fullmatch(writer[2]) or writer[3] != WRITER
            or len(data_field) != 4 or data_field[:2] != ("GETFIELD", context)
            or not MEMBER.fullmatch(data_field[2]) or data_field[3] != f"L{writer[1]};"
            or len({owner, context, writer[1]}) != 3
            or any(name.startswith(MC) for name in (owner, context, writer[1]))):
        return None
    if body != [
        ("INSTANCE",), load(0), load(1), load(2), helper, ("STORE", "3"), load(3), ("IFNONNULL", "9"),
        ("GETSTATIC", STACK, "EMPTY", f"L{STACK};"), ("ARETURN",),
        load(3), stack_field, ("INVOKEVIRTUAL", STACK, "copy", f"()L{STACK};"), ("STORE", "4"),
        load(4), BLOCK, ("INVOKEVIRTUAL", STACK, "get", f"(L{TYPE};)Ljava/lang/Object;"),
        ("CHECKCAST", CUSTOM), ("STORE", "5"), load(5), ("IFNULL", "35"),
        *rewrite(data_field, BLOCK, writer, 5, 6),
        load(4), DATA, ("GETSTATIC", CUSTOM, "EMPTY", f"L{CUSTOM};"),
        ("INVOKEVIRTUAL", STACK, "getOrDefault", f"(L{TYPE};Ljava/lang/Object;)Ljava/lang/Object;"),
        ("CHECKCAST", CUSTOM), ("STORE", "6"), *rewrite(data_field, DATA, writer, 6, 7),
    ]:
        return None
    return context, helper[1:], stack_field[1:], data_field[1:], writer[1:]


def dependencies(proof):
    return {proof[0], proof[4][0]}


def review(owner, proof, tables, sites, hashes, shadows):
    if not proof:
        return None
    context, helper, stack_field, data_field, writer = proof
    sources = dependencies(proof) | {owner}
    if (shadows & (BUILTINS | sources)
            or any(("class", path + ".class") in hashes for path in BUILTINS)
            or not all(hashes.get(("class", path + ".class")) for path in sources)
            or sum(k[:2] == (context, "<type>") for k in tables) != 1
            or tables.get(writer, [])[:1] != [("INSTANCE",)]
            or ("PUBLIC",) not in sites.get(writer, ())):
        return None
    return dict(
        callback=(owner, METHOD, TYPED), helper_call=helper, context_stack_field=stack_field,
        context_encoder_field=data_field, encoder_call=writer,
        class_sources={path + ".class": hashes["class", path + ".class"] for path in sorted(sources)},
        result="copy_of_context_stack", absent_context="empty_result",
        writes=dict(if_present="minecraft:block_entity_data", otherwise="minecraft:custom_data"),
        status="source_only", matcher_status="not_inferred", encoder_payload="not_inferred",
        candidate_checks=[
            "Verify successful craft against an actual native handler with a marked stateful source stack.",
            "Exercise both the existing block-entity-data and custom-data fallback paths and assert preservation "
            "of unrelated source metadata.",
            "Check actual debit, duplicate payouts and rejected input separately; neither slot rules nor the "
            "encoded payload are inferred here.",
        ],
    )
