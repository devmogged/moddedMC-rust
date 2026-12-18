"""Prove a bounded, config-guarded list of NeoForge wandering-trader sales."""

import math
import re

from port_classfile import factory_inputs

NEO = "net/neoforged/neoforge/"
EVENT = NEO + "event/village/WandererTradesEvent"
OPERATION = "moddedmc:wandering_trades.register"
BOOLEAN = NEO + "common/ModConfigSpec$BooleanValue"
DEFERRED = NEO + "registries/DeferredItem"
STACK = "net/minecraft/world/item/ItemStack"
ITEM = "net/minecraft/world/item/Item"
LIKE = "net/minecraft/world/level/ItemLike"
BASIC = (NEO + "common/BasicItemListing", "<init>", f"(IL{STACK};IIF)V")
ADD = ("INVOKEINTERFACE", "java/util/List", "add", "(Ljava/lang/Object;)Z")
POOLS = {"getGenericTrades": "common", "getRareTrades": "uncommon"}


def config_gate(body):
    """Read a positive condition, not the release default or runtime value."""
    if len(body) < 7 or body[0] not in (("STATIC",), ("INSTANCE",)) or body[-1] != ("RETURN",):
        raise ValueError("incomplete trade guard")
    field = body[1]
    if (field[0] != "GETSTATIC" or field[3] != f"L{BOOLEAN};" or body[2:5] != [
            ("INVOKEVIRTUAL", BOOLEAN, "get", "()Ljava/lang/Object;"),
            ("CHECKCAST", "java/lang/Boolean"),
            ("INVOKEVIRTUAL", "java/lang/Boolean", "booleanValue", "()Z")]):
        raise ValueError("expected an exact boxed BooleanValue gate")
    # The table indexes instructions after its STATIC/INSTANCE marker.
    if body[5] == ("IFEQ", str(len(body) - 2)):
        start = 6
    elif body[5:7] == [("IFNE", "6"), ("RETURN",)]:
        start = 7
    else:
        raise ValueError("expected false to exit before every sale")
    return start, field[1] + "." + field[2] + ":" + field[3]


def offer(value):
    """Read the simple emerald-price overload; no item registry guesses."""
    if value["call"] != BASIC:
        raise ValueError("expected a direct BasicItemListing emerald constructor")
    price, stack, uses, xp, multiplier = value["arguments"]
    if not isinstance(stack, dict) or stack.get("call") not in (
            (STACK, "<init>", f"(L{LIKE};)V"), (STACK, "<init>", f"(L{LIKE};I)V")):
        raise ValueError("expected a plain result stack")
    value, *count = stack["arguments"]
    count = count[0] if count else 1
    field = value.get("field")
    if not field or not re.fullmatch(r"[A-Za-z_$][A-Za-z_0-9$]*", field[1]):
        raise ValueError("expected a named result item field")
    direct = field[0] == ITEM + "s" and field[2] == f"L{ITEM};" and value.keys() == {"field"}
    deferred = (field[2] == f"L{DEFERRED};" and value.get("getter") == (DEFERRED, "get", "()Ljava/lang/Object;")
                and value.get("cast") in (LIKE, ITEM))
    if not direct and not deferred:
        raise ValueError("expected a vanilla Item or exact DeferredItem.get")
    if (not 1 <= price <= 64 or not 1 <= count <= 64 or not 1 <= uses < 2**31
            or not 0 <= xp < 2**31 or not math.isfinite(multiplier) or multiplier < 0):
        raise ValueError("review sale amounts")
    return dict(cost="minecraft:emerald", cost_count=price, result_field=f"{field[0]}.{field[1]}:{field[2]}",
                result_count=count, max_uses=uses, xp=xp, price_multiplier=multiplier)


def fixed_sales(body):
    """Follow the event's original list, all the additions, and the final return."""
    if len(body) < 15 or body[0] not in (("STATIC",), ("INSTANCE",)) or body[-1] != ("RETURN",):
        raise ValueError("incomplete wandering-trade body")
    start, field = config_gate(body)
    slot = 0 if body[0] == ("STATIC",) else 1
    load, call, store = body[start:start + 3]
    if (load != ("LOAD", str(slot)) or len(call) != 4 or call[:2] != ("INVOKEVIRTUAL", EVENT)
            or call[2] not in POOLS or call[3] != "()Ljava/util/List;" or len(store) != 2
            or store[0] != "STORE" or not store[1].isdigit() or not slot < int(store[1]) <= 255):
        raise ValueError("expected the original event pool stored in a local")
    pos, sales = start + 3, []
    for i in range(pos, len(body) - 1):
        if body[i] != ADD:
            continue
        operand, expr = factory_inputs(body, i)
        if (len(sales) == 64 or operand != pos + 1 or body[pos] != ("LOAD", store[1])
                or body[i + 1] != ("POP",)):
            raise ValueError("ambiguous list receiver or intervening instructions")
        sales.append(offer(expr))
        pos = i + 2
    if not sales or pos != len(body) - 1:
        raise ValueError("unrecognized list mutation or incomplete additions")
    return dict(pool=POOLS[call[2]], source_pool=call[2], guard=field, requires=True, offers=sales)
