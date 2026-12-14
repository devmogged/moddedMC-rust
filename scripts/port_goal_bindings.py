"""Recognize only the scheduling contract of a direct, owner-bound Java Goal."""

import re

GOAL = "net/minecraft/world/entity/ai/goal/Goal"
FLAG = GOAL + "$Flag"
CONTROLS = {"MOVE", "LOOK", "JUMP", "TARGET"}
CADENCE = {"requiresUpdateEveryTick", "m_183429_"}


def constructor_flags(owner, ops):
    """Accept literal field initialization and at most one direct EnumSet.of assignment."""
    constructor = ("INVOKESPECIAL", GOAL, "<init>", "()V")
    if not ops or ops[-1] != ("RETURN",) or ops.count(constructor) != 1:
        return None
    flags = None
    # Recent javac checks the implicit enclosing instance even if it needn't store it.
    check = [("ALOAD_1",), ("DUP",), ("INVOKESTATIC", "java/util/Objects", "requireNonNull",
                                      "(Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",), ("POP",)]
    i = len(check) if ops[:len(check)] == check else 0
    while i < len(ops) - 1:
        if ops[i] != ("ALOAD_0",):
            return None
        i += 1
        if ops[i] == constructor:
            i += 1
        elif (i + 1 < len(ops) and ops[i + 1][:2] == ("PUTFIELD", owner)
              and ops[i][0] in {"ALOAD_1", "ALOAD_2", "INT", "FLOAT", "DOUBLE", "ACONST_NULL"}):
            i += 2
        else:
            if flags is not None:
                return None
            flags = []
            while ops[i][:2] == ("GETSTATIC", FLAG) and ops[i][3] == "L" + FLAG + ";":
                flags.append(ops[i][2])
                i += 1
            if not flags or len(set(flags)) != len(flags) or set(flags) - CONTROLS:
                return None
            of = "(" + "Ljava/lang/Enum;" * len(flags) + ")Ljava/util/EnumSet;"
            if (ops[i] != ("INVOKESTATIC", "java/util/EnumSet", "of", of)
                    or ops[i+1] not in {("INVOKEVIRTUAL", owner, name, "(Ljava/util/EnumSet;)V")
                                        for name in ("setFlags", "m_7021_")}):
                return None
            i += 2
    return flags or []


def binding(methods, row, signature, digest):
    """Expose a candidate, never synthesize the body of an arbitrary custom goal."""
    ctor = methods.get(("<init>", signature))
    if not ctor:
        return None
    flags = constructor_flags(row["constructor"], ctor)
    if flags is None or ("TARGET" in flags) != (row["selector"] == "targets"):
        return None
    every_tick = None
    for (name, descriptor), code in methods.items():
        if name == "<init>":
            continue
        if (name not in CADENCE or every_tick is not None or descriptor != "()Z" or len(code) != 2
                or code[-1] != ("IRETURN",) or code[0] not in (("INT", "0"), ("INT", "1"))):
            return None
        every_tick = code[0][1] == "1"
    if not every_tick:
        flags.append("REDUCED_TICK")
    return dict(controls=flags, sha256=digest)


def custom_name(spec):
    if (not isinstance(spec, dict) or spec.keys() != {"bind", "sha256", "rust"}
            or not all(isinstance(value, str) for value in spec.values())
            or not re.fullmatch(r"[A-Za-z0-9_$/]+", spec["bind"])
            or not re.fullmatch(r"[0-9a-f]{64}", spec["sha256"])
            or not re.fullmatch(r"crate(?:::[A-Za-z_][A-Za-z0-9_]*)+", spec["rust"])):
        raise ValueError("invalid custom goal binding")
    return spec["bind"]


def bind(row, spec, baseline):
    contract = row.get("binding")
    # The previous release only reconstructs the expected local bytes. A new
    # selection always needs the reviewed digest of the class it will run with.
    if not contract or (not baseline and contract["sha256"] != spec["sha256"]):
        raise ValueError(f"{spec['bind']}: unsupported or changed custom goal, check the Rust implementation")
    return dict(row, sdk=dict(stateful=spec["rust"], **contract))


def call(sdk, priority):
    controls = " | ".join("goal_control::" + c for c in sdk["controls"]) or "0"
    key = "_".join(re.findall("....", sdk["sha256"][:16]))
    return (f'stateful.add::<{sdk["stateful"]}>(registry, &Goal {{ kind, key: 0x{key}, '
            f'priority: {priority}, controls: {controls} }})?;')
