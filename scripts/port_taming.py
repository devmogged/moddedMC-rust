"""Recover a wild-only taming roll at the start of mobInteract, leaving other actions to review."""

from port_food_predicates import IS_ITEM, STACK, TAMABLE, item, vanilla_tame

PLAYER = "net/minecraft/world/entity/player/Player"
HAND = "Lnet/minecraft/world/InteractionHand;"
RESULT = "net/minecraft/world/InteractionResult"
INTERACT = f"(L{PLAYER};{HAND})L{RESULT};"
USE = f"(L{PLAYER};{HAND}L{STACK};)V"
RANDOM = "net/minecraft/util/RandomSource"
LEVEL = "net/minecraft/world/level/Level"


def roll(key, code, holders, parents, methods):
    owner, name, _ = key
    if (parents.get(owner) != TAMABLE or not vanilla_tame(owner, parents, methods)
            or any((owner, "<tameOverride>", n) in methods for n in ("tame", "m_21828_"))):
        return None
    names = (("getItemInHand", "isTame", "usePlayerItem", "getRandom", "nextInt", "tame", "level",
              "broadcastEntityEvent") if name == "mobInteract" else
             ("m_21120_", "m_21824_", "m_142075_", "m_217043_", "m_188503_", "m_21828_", "m_9236_", "m_7605_"))
    held, tamed, consume, random, draw, tame, level, broadcast = names
    if (len(code) < 39 or code[:6] != [
            ("INSTANCE",), ("LOAD", "1"), ("LOAD", "2"),
            ("INVOKEVIRTUAL", PLAYER, held, f"({HAND})L{STACK};"), ("STORE", "3"), ("LOAD", "3")]
            or code[6][0] != "GETSTATIC"):
        return None
    test = next((i for i in (7, 9, 10) if code[i] in IS_ITEM), None)
    field = code[6][1:]
    if not test or not (food := item(field, code[7:test], holders)):
        return None
    # Branch labels count instructions from zero, without the INSTANCE marker.
    tail = code[test+1:]
    if len(tail) <= 30 or tail[11][0] != "INT" or not 1 <= int(tail[11][1]) <= 2**31 - 1:
        return None
    skip = str(test + 30)
    event = [("LOAD", "0"), ("INVOKEVIRTUAL", owner, level, f"()L{LEVEL};"), ("LOAD", "0")]
    notify = ("INVOKEVIRTUAL", LEVEL, broadcast, "(Lnet/minecraft/world/entity/Entity;B)V")
    if tail[:30] != [
            ("IFEQ", skip), ("LOAD", "0"), ("INVOKEVIRTUAL", owner, tamed, "()Z"), ("IFNE", skip),
            ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("LOAD", "3"),
            ("INVOKEVIRTUAL", owner, consume, USE),
            ("LOAD", "0"), ("INVOKEVIRTUAL", owner, random, f"()L{RANDOM};"), tail[11],
            ("INVOKEINTERFACE", RANDOM, draw, "(I)I"), ("IFNE", str(test + 23)),
            ("LOAD", "0"), ("LOAD", "1"), ("INVOKEVIRTUAL", owner, tame, f"(L{PLAYER};)V"),
            *event, ("INT", "7"), notify, ("GOTO", str(test + 28)), *event, ("INT", "6"), notify,
            ("GETSTATIC", RESULT, "SUCCESS", f"L{RESULT};"), ("ARETURN",)]:
        return None
    # An override can add sounds or other effects. The caller must review it
    # separately. Only the tested item and probability become generated data.
    result = dict(item=food, bound=int(tail[11][1]), fields=[field])
    if (owner, consume, USE) in methods:
        result["consume_override"] = (owner, consume, USE)
    return result
