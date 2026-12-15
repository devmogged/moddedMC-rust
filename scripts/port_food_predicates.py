"""Recognize complete JVM isFood predicates, including short-circuit item choices."""

from port_tempt import ITEM, TAG, VANILLA

STACK = ITEM + "Stack"
BLOCK = "net/minecraft/world/level/block/Block"
TAMABLE = "net/minecraft/world/entity/TamableAnimal"
GET_ITEM = {("INVOKEVIRTUAL", STACK, name, f"()L{ITEM};") for name in ("getItem", "m_41720_")}
IS_ITEM = {("INVOKEVIRTUAL", STACK, name, f"(L{ITEM};)Z") for name in ("is", "m_150930_")}
IS_TAG = {("INVOKEVIRTUAL", STACK, name, f"({TAG})Z") for name in ("is", "m_204117_")}
AS_ITEM = {("INVOKEVIRTUAL", BLOCK, name, f"()L{ITEM};") for name in ("asItem", "m_5456_")}


def vanilla_tame(owner, parents, methods):
    """A same-named method on an unrelated class or mod override needs review."""
    seen = set()
    while owner != TAMABLE:
        if owner not in parents or owner in seen:
            return False
        if any((owner, "<tameOverride>", name) in methods for name in ("isTame", "m_21824_")):
            return False
        seen.add(owner)
        owner = parents[owner]
    return True


def item(field, suffix, holders):
    if field[0] == ITEM + "s" and field[2] == f"L{ITEM};" and field[1] in VANILLA and not suffix:
        return "minecraft:" + VANILLA[field[1]]
    if field not in holders or not suffix:
        return None
    if suffix[0] != ("INVOKEVIRTUAL", field[2][1:-1], "get", "()Ljava/lang/Object;"):
        return None
    if (suffix[1:] == [("CHECKCAST", ITEM)]
            or len(suffix) == 3 and suffix[1] == ("CHECKCAST", BLOCK) and suffix[2] in AS_ITEM):
        return holders[field]


def predicate(code, owner, holders, parents, methods):
    """Accept one tag or an OR of item tests, optionally gated by isTame()."""
    if len(code) < 5 or code[0] != ("INSTANCE",) or code[-1] != ("IRETURN",):
        return None
    ops = code[1:]  # Jump offsets count instructions, excluding the method header.
    yes, no = len(ops) - 4, len(ops) - 2
    branch = ops[yes:] == [("INT", "1"), ("GOTO", str(no + 1)), ("INT", "0"), ("IRETURN",)]
    end = yes if branch else len(ops) - 1
    body = ops[:end]
    # javac retains an unused Item local in some otherwise direct predicates.
    if len(body) >= 3 and body[0] == ("LOAD", "1") and body[1] in GET_ITEM and body[2] == ("STORE", "2"):
        body = body[3:]
    guards = [[("LOAD", "0"), ("INVOKEVIRTUAL", owner, name, "()Z"), ("IFEQ", str(no))]
              for name in ("isTame", "m_21824_")]
    tamed = False
    if branch and (body[:3] in guards or body[-3:] in guards):
        if not vanilla_tame(owner, parents, methods):
            return None
        tamed = True
        if body[:3] in guards:
            body = body[3:]
        else:
            # An earlier success jump would bypass a trailing tame check.
            body = body[:-3]
            if any(op[0] in ("IFNE", "IF_ACMPEQ") for op in body):
                return None
    rows, fields = [], []
    while body:
        if len(body) < 3 or body[0] != ("LOAD", "1"):
            return None
        equal = body[1] in GET_ITEM
        index = 2 if equal else 1
        if body[index][0] != "GETSTATIC":
            return None
        field = body[index][1:]
        fields.append(field)
        if equal:
            if not branch:
                return None
            test = next((i for i, op in enumerate(body) if op[0] in ("IF_ACMPEQ", "IF_ACMPNE")), -1)
            suffix = body[index+1:test]
        else:
            test = next((i for i, op in enumerate(body) if op in IS_ITEM or op in IS_TAG), -1)
            if test < 0:
                return None
            if body[test] in IS_TAG:
                if (not rows and test == 2 and field[2] == TAG
                        and body[3:] == ([("IFEQ", str(no))] if branch else [])):
                    return dict(fields=fields, tamed_only=tamed)
                return None
            suffix = body[index+1:test]
            test += 1
        if test < 0 or not (key := item(field, suffix, holders)) or key in rows:
            return None
        rows.append(key)
        body = body[test:]
        if branch:
            if body == [("IF_ACMPNE" if equal else "IFEQ", str(no))]:
                break
            if len(body) < 2 or body[0] != ("IF_ACMPEQ" if equal else "IFNE", str(yes)):
                return None
            body = body[1:]
        elif body:
            return None
    if rows:
        return dict(fields=fields, items=rows, tamed_only=tamed)
