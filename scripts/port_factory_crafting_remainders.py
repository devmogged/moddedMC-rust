"""Recognize source-only same-slot copies on a crafting remainder callback."""

import re

MC = "net/minecraft/"
INPUT = MC + "world/item/crafting/CraftingInput"
RECIPE_INPUT = MC + "world/item/crafting/RecipeInput"
STACK = MC + "world/item/ItemStack"
LIST = MC + "core/NonNullList"
TAG_NAME = MC + "tags/TagKey"
TAG = f"L{TAG_NAME};"
TYPED = f"(L{INPUT};)L{LIST};"
BRIDGE = f"(L{RECIPE_INPUT};)L{LIST};"
METHOD = "getRemainingItems"
BUILTINS = {INPUT, RECIPE_INPUT, STACK, LIST, TAG_NAME}


def retained_tag_field(owner, methods, sites):
    """Require both public declarations, exact dispatch and the whole one-tag loop."""
    if any(("PUBLIC",) not in sites.get((owner, METHOD, descriptor), ())
           for descriptor in (BRIDGE, TYPED)):
        return None
    bridge = methods.get((owner, METHOD, BRIDGE))
    if bridge != [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("CHECKCAST", INPUT),
                  ("INVOKEVIRTUAL", owner, METHOD, TYPED), ("ARETURN",)]:
        return None
    body = methods.get((owner, METHOD, TYPED), ())
    if len(body) != 30:
        return None
    tag = body[17]
    if (len(tag) != 4 or tag[0] != "GETSTATIC" or tag[3] != TAG
            or not re.fullmatch(r"[A-Za-z0-9_$]+(?:/[A-Za-z0-9_$]+)*", tag[1])
            or not re.fullmatch(r"[A-Za-z0-9_$]+", tag[2])):
        return None
    # Branch indices exclude the INSTANCE marker. The only put uses the same
    # local index used to read the cell, and calls copy on the captured stack.
    if body == [
        ("INSTANCE",), ("LOAD", "1"), ("INVOKEVIRTUAL", INPUT, "size", "()I"),
        ("GETSTATIC", STACK, "EMPTY", f"L{STACK};"),
        ("INVOKESTATIC", LIST, "withSize", f"(ILjava/lang/Object;)L{LIST};"),
        ("STORE", "2"), ("INT", "0"), ("STORE", "3"), ("LOAD", "3"), ("LOAD", "2"),
        ("INVOKEVIRTUAL", LIST, "size", "()I"), ("IF_ICMPGE", "27"),
        ("LOAD", "1"), ("LOAD", "3"), ("INVOKEVIRTUAL", INPUT, "getItem", f"(I)L{STACK};"),
        ("STORE", "4"), ("LOAD", "4"), tag, ("INVOKEVIRTUAL", STACK, "is", f"({TAG})Z"),
        ("IFEQ", "25"), ("LOAD", "2"), ("LOAD", "3"), ("LOAD", "4"),
        ("INVOKEVIRTUAL", STACK, "copy", f"()L{STACK};"),
        ("INVOKEVIRTUAL", LIST, "set", "(ILjava/lang/Object;)Ljava/lang/Object;"),
        ("POP",), ("INC", "3", "1"), ("GOTO", "7"), ("LOAD", "2"), ("ARETURN",),
    ]:
        return tag[1:]
    return None


def review(owner, methods, sites, hashes, shadows):
    if not (field := retained_tag_field(owner, methods, sites)):
        return None
    # This is evidence for ordinary Minecraft stack operations, not classes
    # substituted inside the release or version-specific callback/tag paths.
    if shadows.intersection(BUILTINS | {owner, field[0]}) or any(
            ("class", path + ".class") in hashes for path in BUILTINS):
        return None
    if not (digest := hashes.get(("class", owner + ".class"))):
        return None
    return dict(
        callback=(owner, METHOD, TYPED), tag_field=field, class_sha256=digest,
        selection="referenced_tag_field", returned="copy_of_original_stack",
        destination="same_input_slot", nonmatching="empty_remainder",
        status="source_only", matcher_status="not_inferred",
        candidate_checks=[
            "Verify the referenced tag's live members and a matching native recipe before running any case.",
            "Try a single matching catalyst with a visible component marker: verify the same item and marker, "
            "not a default or replacement remainder.",
            "Count the paid ingredients, produced stack and catalyst after the craft; reject extra payouts. "
            "Review stacked catalysts and matcher refusal separately.",
        ],
    )
