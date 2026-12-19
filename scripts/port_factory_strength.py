"""Read literal strength overrides for material checks, not block or item generation."""

import math
from collections import Counter

import port_blocks as blocks
from port_classfile import builder_call
from port_jar import identifier

P = blocks.SETTINGS
CTOR = f"(L{P};)V"
SOUND_EVENT = "Lnet/minecraft/sounds/SoundEvent;"
DECORATORS = {
    blocks.COLOR: "mapColor",
    blocks.SOUND: "sound",
    "net/minecraft/world/level/material/PushReaction": "pushReaction",
}
VANILLA = {blocks.BASE + name for name in (
    "Block", "BaseEntityBlock", "BushBlock", "HorizontalDirectionalBlock", "IronBarsBlock",
)}


def forwarded(call, methods):
    """Accept direct vanilla construction or one verifiable forward to a vanilla base.

    The ordinary JDK reader already drops constructors with branches or handlers.
    The prefix here must consume the original argument unchanged; do not infer
    that an arbitrary subclass preserves it from the descriptor alone.
    """
    if call[1] == blocks.BLOCK:
        return True
    body = methods.get(call[1:], [])
    if (not body or body[0] != ("ALOAD_0",) or body[-1] != ("RETURN",)
            or any("?" in op for op in body)):
        return False
    index = 2
    if len(body) > 8 and all(op[0] == "FLOAT" for op in body[1:6]) and body[6] == ("ALOAD_1",):
        index = 7
        parent = (blocks.BASE + "CrossCollisionBlock", "<init>", f"(FFFFFL{P};)V")
    elif body[1] != ("ALOAD_1",):
        return False
    elif len(body) > 9 and all(
        body[i][0] == "GETSTATIC" and body[i][3] == "Ljava/util/function/Supplier;"
        and body[i + 1:i + 3] == [blocks.GET, ("CHECKCAST",)] for i in (2, 5)
    ):
        index = 8
        parent = (blocks.BASE + "FenceGateBlock", "<init>", f"(L{P};{SOUND_EVENT}{SOUND_EVENT})V")
    elif len(body) > 3 and body[2][0] == "INVOKESPECIAL" and body[2][1] in VANILLA:
        parent = (body[2][1], "<init>", CTOR)
    else:
        return False
    return (body[index] == ("INVOKESPECIAL", *parent)
            and not any(op[0] in {"ALOAD_1", "ALOAD", "ALOAD_W"}
                        or len(op) > 1 and op[1] == P for op in body[index + 1:]))


def literal(code, methods, *, factory_owner=None):
    if (len(code) < 5 or any("?" in op for op in code) or code[0][0] != "NEW" or code[1] != ("DUP",)
            or code[-2:] != [("INVOKESPECIAL", code[0][1], "<init>", CTOR), ("ARETURN",)]):
        raise ValueError("not a direct properties constructor")
    ops = [blocks.named(op) for op in code[2:-2]]
    if (factory_owner is not None and ops and ops[0][:2] == ("INVOKESTATIC", factory_owner)
            and ops[0][3] == f"()L{P};"):
        helper = methods.get(ops[0][1:], [])
        if (not 2 <= len(helper) <= 32 or helper[-1] != ("ARETURN",)
                or any("?" in op for op in helper)):
            raise ValueError("unresolved static properties helper")
        # At most one same-owner hop. The original allowlisted parser validates
        # the entire expanded stack, so nested helpers/branches cannot resolve.
        ops = [blocks.named(op) for op in helper[:-1]] + ops[1:]
    if not ops:
        raise ValueError("unresolved properties source")
    if ops[0] == ("INVOKESTATIC", P, "of", f"()L{P};"):
        i = 1
    elif (ops[0][:2] == ("GETSTATIC", blocks.BASE + "Blocks") and len(ops) >= 2 and ops[0][3] == f"L{blocks.BLOCK};"
          and ops[1] == ("INVOKESTATIC", P, "ofFullCopy", f"(L{blocks.BEHAVIOUR};)L{P};")):
        i = 2
    else:
        raise ValueError("unresolved properties source")

    strength = None
    while i < len(ops):
        op = ops[i]
        if builder_call(op, P, {"noOcclusion", "noCollission", "requiresCorrectToolForDrops", "forceSolidOn"}):
            i += 1
        elif (op[0] == "GETSTATIC" and op[1] in DECORATORS
              and op[3] == f"L{op[1]};" and i + 1 < len(ops)
              and builder_call(ops[i + 1], P, {DECORATORS[op[1]]}, op[3])):
            i += 2
        elif op[0] == "FLOAT" and strength is None:
            count = 2 if i + 1 < len(ops) and ops[i + 1][0] == "FLOAT" else 1
            if i + count >= len(ops) or not builder_call(ops[i + count], P, {"strength"}, "F" * count):
                raise ValueError("unsupported strength descriptor")
            strength = [float(step[1]) for step in ops[i:i + count]]
            if not all(math.isfinite(v) and v >= 0 for v in strength):
                raise ValueError("unsupported strength value")
            i += count + 1
        else:
            raise ValueError("unresolved or repeated properties mutation")
    if strength is None:
        raise ValueError("no literal strength override")
    if not forwarded(code[-2], methods):
        raise ValueError("unverified properties forwarding")
    return dict(hardness=strength[0], resistance=strength[-1]), "F" * len(strength)


def analyze(methods, skipped):
    """Keep every normal review reason intact, even when a strength can be measured."""
    candidates = [(f"{ns}:{path}", factory) for ns, path, factory, _, _ in blocks.block_declarations(methods)]
    counts = Counter(key for key, _ in candidates)
    checks, review = {}, {}
    for key, factory in candidates:
        if key not in skipped:
            continue
        try:
            if counts[key] != 1 or skipped[key] == "ambiguous registration":
                raise ValueError("ambiguous registration")
            ns, path = key.split(":", 1)
            if len(key) > 256 or not all(identifier(part) for part in (ns, *path.split("/"))):
                raise ValueError("invalid block ID")
            body = methods.get(factory, [])
            expected, overload = literal(body, methods, factory_owner=factory[0])
            checks[key] = dict(path=key, expected=expected, factory_strength=dict(
                factory=list(factory), constructor=body[0][1], arguments=overload))
        except ValueError as error:
            review[key] = str(error)
    return checks, review
