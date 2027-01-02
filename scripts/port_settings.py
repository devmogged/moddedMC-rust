#!/usr/bin/env python3
"""Extract reviewed Forge, NeoForge and annotated primitive configuration defaults."""

import argparse
import json
import math
import re
import sys
import zipfile
from collections import Counter
from pathlib import Path

import port_config_static
import port_settings_probe
import port_settings_provider as provider
from port_classfile import class_members, dense_array_rows, owner_method_items, reuse_registration_process
from port_items import Registrations, method_groups, nested_methods_many
from port_jar import Release, changed_files, decode, safe_path, write_files

OUTPUT = "src/release_settings.rs"
LISTS_OUTPUT = "src/release_startup_id_lists.rs"
SPECS = port_config_static.SPECS
LIMITS = {"u8": 255, "u16": 65535, "u32": 2**32 - 1, "u64": 2**64 - 1, "usize": 2**31 - 1}
STRING = "Ljava/lang/String;"
# JVM method descriptors allow 255 slots including the instance, builder, label and path.
MAX_FORWARDED = 255 - 4
CATNIP = "net/createmod/catnip/config/ConfigBase"
CATNIP_BOOL = f"L{CATNIP}$ConfigBool;"
CATNIP_INT = f"L{CATNIP}$ConfigInt;"


def catnip_bools(methods, owner, writes):
    """Read literal ConfigBase.b calls in a direct, straight-line constructor."""
    code, fields = constructor(methods, owner, "()V")
    if (code[1:3] != [("LOAD", "0"), ("INVOKESPECIAL", CATNIP, "<init>", "()V")]
            or any(name == "<init>" and desc != "()V" or name == "b"
                   for (_, name, desc), _ in owner_method_items(methods, owner))):
        return {}
    definition = ("INVOKEVIRTUAL", owner, "b", f"(Z{STRING}[{STRING}){CATNIP_BOOL}")
    values = {}
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", owner) or op[3] != CATNIP_BOOL or code[i-1] != definition:
            continue
        field = op[2]
        if fields.get(field) != CATNIP_BOOL or writes[(field, CATNIP_BOOL)] != 1:
            continue
        for count in range(17):
            start = i - (7 + 4 * count)
            if start < 3:
                break
            operands = code[start:i-1]
            if (operands[:2] != [("LOAD", "0"), ("LOAD", "0")]
                    or operands[2] not in (("INT", "0"), ("INT", "1"))
                    or operands[3][0] != "STRING"
                    or operands[4:6] != [("INT", str(count)), ("ARRAY", "java/lang/String")]
                    or any(operands[6+4*n:8+4*n] != [("DUP",), ("INT", str(n))]
                           or (operands[8+4*n][0] not in ("TEXT", "STRING")
                               and operands[8+4*n] != ("GETSTATIC", owner + "$Comments", field, STRING))
                           or operands[9+4*n] != ("AASTORE",) for n in range(count))):
                continue
            values[field] = (operands[3][1], operands[2][1] == "1")
            break
    return values


def catnip_member(jar, outer=None):
    pattern = r"META-INF/jarjar/ponder-[A-Za-z0-9.+_-]+\.jar"
    if outer is not None:
        members = [name for kind, name in outer.hashes if kind == "nested" and re.fullmatch(pattern, name)]
    else:
        with zipfile.ZipFile(jar) as archive:
            members = [name for name in archive.namelist() if re.fullmatch(pattern, name)]
    if len(members) != 1:
        raise ValueError("expected one embedded Catnip provider")
    return members[0]


def catnip_int_helper(jar, outer=None):
    """Prove the embedded min-only overload forwards unchanged operands to a real range."""
    member = catnip_member(jar, outer)
    owner = CATNIP + "$ConfigInt"
    methods = nested_methods_many(jar, member, [CATNIP, owner], outer=outer)
    numeric = f"(III{STRING}[{STRING}){CATNIP_INT}"
    direct, lower = (methods.get((CATNIP, "i", desc), [])
                     for desc in (numeric, f"(II{STRING}[{STRING}){CATNIP_INT}"))
    init = f"(L{CATNIP};{STRING}III[{STRING})V"
    if direct != [
        ("INSTANCE",), ("NEW", owner), ("DUP",), ("LOAD", "0"), ("LOAD", "4"),
        ("LOAD", "1"), ("LOAD", "2"), ("LOAD", "3"), ("LOAD", "5"),
        ("INVOKESPECIAL", owner, "<init>", init), ("ARETURN",),
    ] or lower != [
        ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("INT", "2147483647"),
        ("LOAD", "3"), ("LOAD", "4"), ("INVOKEVIRTUAL", CATNIP, "i", numeric), ("ARETURN",),
    ]:
        raise ValueError("unproved Catnip integer bounds or operand forwarding")
    definition = methods.get((owner, "<init>", init), [])
    if len(definition) != 12 or len(definition[8]) != 7:
        raise ValueError("unproved Catnip range definition")
    leaf = definition[8][5]
    builder = "net/neoforged/neoforge/common/ModConfigSpec$Builder"
    descriptor = f"({STRING}IIIL{builder};)Lnet/neoforged/neoforge/common/ModConfigSpec$IntValue;"
    delegate = f"(L{CATNIP};{STRING}L{CATNIP}$IValueProvider;[{STRING})V"
    if definition != [
        ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("LOAD", "2"),
        ("LOAD", "3"), ("LOAD", "4"), ("LOAD", "5"),
        ("LAMBDA", "apply", f"({STRING}III)L{CATNIP}$IValueProvider;", "STATIC", owner, leaf, descriptor),
        ("LOAD", "6"), ("INVOKESPECIAL", CATNIP + "$CValue", "<init>", delegate), ("RETURN",),
    ] or methods.get((owner, leaf, descriptor)) != [
        ("STATIC",), ("LOAD", "4"), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("LOAD", "3"),
        ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}III)Lnet/neoforged/neoforge/common/ModConfigSpec$IntValue;"),
        ("ARETURN",),
    ]:
        raise ValueError("Catnip config meaning is no longer a direct integer range")


CATNIP_GROUP = CATNIP + "$ConfigGroup"
CATNIP_GROUP_CALL = f"(I{STRING}[{STRING})L{CATNIP_GROUP};"
CATNIP_NESTED_CALL = f"(ILjava/util/function/Supplier;[{STRING})L{CATNIP};"


def catnip_group_helper(jar, outer=None):
    """Prove ordered CValue registration and push/pop depth on the embedded provider."""
    member = catnip_member(jar, outer)
    key = CATNIP + "$CValue"
    spec = "net/neoforged/neoforge/common/ModConfigSpec$Builder"
    register = f"(L{spec};)V"
    init = f"(L{CATNIP};{STRING}I[{STRING})V"
    base = groups = values = nested_methods_many(jar, member, [CATNIP, CATNIP_GROUP, key], outer=outer)
    depth = ("GETFIELD", CATNIP, "depth", "I")
    group_depth = ("GETFIELD", CATNIP_GROUP, "groupDepth", "I")
    parent = ("GETFIELD", CATNIP_GROUP, "this$0", f"L{CATNIP};")
    all_values = ("GETFIELD", CATNIP, "allValues", "Ljava/util/List;")
    pop = ("INVOKEVIRTUAL", spec, "pop", f"(I)L{spec};")
    push = ("INVOKEVIRTUAL", spec, "push", f"({STRING})L{spec};")
    one = ("LOAD", "1")
    self_ = ("LOAD", "0")
    new_group = ("INVOKESPECIAL", CATNIP_GROUP, "<init>", init)
    nested = base.get((CATNIP, "nested", CATNIP_NESTED_CALL), [])
    nested_delegate = ("LAMBDA", "apply", f"(L{CATNIP};I)L{CATNIP}$IValueProvider;",
                       "STATIC", CATNIP, "lambda$nested$0",
                       f"(L{CATNIP};IL{spec};)Lnet/neoforged/neoforge/common/ModConfigSpec$BooleanValue;")
    value_init = f"(L{CATNIP};{STRING}L{CATNIP}$IValueProvider;[{STRING})V"
    if (base.get((CATNIP, "group", CATNIP_GROUP_CALL)) != [
        ("INSTANCE",), ("NEW", CATNIP_GROUP), ("DUP",), self_, ("LOAD", "2"), one,
        ("LOAD", "3"), new_group, ("ARETURN",)
    ] or groups.get((CATNIP_GROUP, "<init>", init), [])[8:13] != [
        ("LOAD", "4"), ("INVOKESPECIAL", key, "<init>", value_init), self_, ("LOAD", "3"),
        ("PUTFIELD", CATNIP_GROUP, "groupDepth", "I"),
    ] or values.get((key, "<init>", value_init), [])[12:] != [
        one, all_values, self_, ("INVOKEINTERFACE", "java/util/List", "add", "(Ljava/lang/Object;)Z"),
        ("POP",), ("RETURN",),
    ] or base.get((CATNIP, "registerAll", register)) != [
        ("INSTANCE",), self_, all_values, ("INVOKEINTERFACE", "java/util/List", "iterator", "()Ljava/util/Iterator;"),
        ("STORE", "2"), ("LOAD", "2"), ("INVOKEINTERFACE", "java/util/Iterator", "hasNext", "()Z"), ("IFEQ", "15"),
        ("LOAD", "2"), ("INVOKEINTERFACE", "java/util/Iterator", "next", "()Ljava/lang/Object;"),
        ("CHECKCAST", key), ("STORE", "3"), ("LOAD", "3"), one,
        ("INVOKEVIRTUAL", key, "register", register), ("GOTO", "4"), ("RETURN",),
    ] or groups.get((CATNIP_GROUP, "register", register)) != [
        ("INSTANCE",), self_, parent, depth, self_, group_depth, ("IF_ICMPLE", "15"), one,
        self_, parent, depth, self_, group_depth, ("ISUB",), pop, ("POP",), self_, parent, self_,
        group_depth, ("PUTFIELD", *depth[1:]), self_, one, self_,
        ("GETFIELD", CATNIP_GROUP, "comment", f"[{STRING}"),
        ("INVOKEVIRTUAL", CATNIP_GROUP, "addComments", f"(L{spec};[{STRING})V"), one, self_,
        ("INVOKEVIRTUAL", CATNIP_GROUP, "getName", f"(){STRING}"), push, ("POP",),
        self_, parent, ("DUP",), depth, ("INT", "1"), ("IADD",), ("PUTFIELD", *depth[1:]), ("RETURN",),
    ] or nested[5:13] != [
        ("NEW", CATNIP_GROUP), ("DUP",), self_, ("LOAD", "4"),
        ("INVOKEVIRTUAL", CATNIP, "getName", f"(){STRING}"), one, ("LOAD", "3"), new_group,
    ] or nested[19:25] != [
        ("LOAD", "4"), one, nested_delegate, ("INT", "0"), ("ARRAY", "java/lang/String"),
        ("INVOKESPECIAL", key, "<init>", value_init),
    ] or base.get((CATNIP, *nested_delegate[5:]), [])[:7] != [
        ("STATIC",), self_, one, ("PUTFIELD", *depth[1:]), self_, ("LOAD", "2"),
        ("INVOKEVIRTUAL", CATNIP, "registerAll", register),
    ]):
        raise ValueError("unproved Catnip config group ordering or depth")


def catnip_comments(code, start, owner):
    """The literal bounded comment arrays used by Catnip builders."""
    if (len(code) < start + 2 or code[start][0] != "INT"
            or code[start + 1] != ("ARRAY", "java/lang/String")):
        return None
    count = int(code[start][1])
    end = start + 2 + 4 * count
    if not 0 <= count <= 16 or end > len(code):
        return None
    for n in range(count):
        dup, index, comment, put = code[start + 2 + n * 4:start + 6 + n * 4]
        if (dup != ("DUP",) or index != ("INT", str(n)) or put != ("AASTORE",)
                or (comment[0] not in ("STRING", "TEXT") and
                    (comment[:2] != ("GETSTATIC", owner + "$Comments") or comment[-1] != STRING))):
            return None
    return end


def catnip_paths(code, owner, section, fields):
    """Read literal group transitions; never infer absolute paths after an opaque child."""
    scope, seen, paths = [section], {(section,)}, {}
    call = ("INVOKEVIRTUAL", owner, "group", CATNIP_GROUP_CALL)
    for i, op in enumerate(code):
        if len(op) == 4 and op[0].startswith("INVOKE") and op[2] == "nested" and op[-1] == CATNIP_NESTED_CALL:
            # Nested providers have their own stack. Only previously observed
            # scalar registrations can be established without descending into it.
            break
        if (op[0] == "NEW" and op[1] == CATNIP_GROUP) or (
                len(op) == 4 and op[0].startswith("INVOKE") and op[-1].endswith(f")L{CATNIP_GROUP};")):
            following = code[i + 1:i + 2]
            field = following[0] if following else ()
            if (op != call or field[:2] != ("PUTFIELD", owner)
                    or field[-1] != f"L{CATNIP_GROUP};" or fields.get(field[2]) != field[-1]
                    or code.count(field) != 1):
                raise ValueError("unbound Catnip group declaration")
            for n in range(17):
                start = i - 6 - n * 4
                if start < 1:
                    break
                receiver, instance, level, name = code[start:start + 4]
                if (receiver == instance == ("LOAD", "0") and level[0] == "INT"
                        and name[0] == "STRING" and len(name) == 2
                        and catnip_comments(code, start + 4, owner) == i):
                    d = int(level[1])
                    if not 1 <= d <= min(len(scope), 8) or not port_config_static.ID.fullmatch(name[1]):
                        raise ValueError("Catnip group escapes its root or skips a level")
                    scope = scope[:d] + [name[1]]
                    if tuple(scope) in seen:
                        raise ValueError("ambiguous repeated Catnip group")
                    seen.add(tuple(scope))
                    break
            else:
                raise ValueError("computed Catnip group")
            if start < 1:
                raise ValueError("missing Catnip group operands")
        if op[:2] == ("PUTFIELD", owner) and op[3] in (CATNIP_BOOL, CATNIP_INT):
            paths[op[2]] = scope.copy()
    return paths


def catnip_root_parents(methods, owner):
    """Find an exact depth-zero direct child's constructor, not a guessed owner name."""
    parent_names = []
    factory = ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "CONSTRUCTOR", owner, "<init>", "()V")
    for (parent, name, desc), code in methods.items():
        if name != "<init>" or desc != "()V" or factory not in code:
            continue
        try:
            verified, fields = constructor(methods, parent, desc)
        except ValueError:
            continue
        if verified[1:3] != [("LOAD", "0"), ("INVOKESPECIAL", CATNIP, "<init>", "()V")]:
            continue
        if any(True for _ in owner_method_items(methods, parent, "nested")):
            continue
        for i, op in enumerate(code):
            if op != factory or code[i-3:i] != [("LOAD", "0"), ("LOAD", "0"), ("INT", "0")]:
                continue
            end = catnip_comments(code, i + 1, parent)
            if end is None or len(code) < end + 3:
                continue
            call, cast, field = code[end:end + 3]
            if (call == ("INVOKEVIRTUAL", parent, "nested", CATNIP_NESTED_CALL)
                    and cast == ("CHECKCAST", owner) and field[:2] == ("PUTFIELD", parent)
                    and field[3] == f"L{owner};" and fields.get(field[2]) == field[3]):
                parent_names.append(parent)
    return parent_names


def catnip_ints(methods, owner, writes):
    section = methods.get((owner, "getName", f"(){STRING}"), [])
    if (len(section) != 3 or len(section[1]) != 2 or section != [
        ("INSTANCE",), ("STRING", section[1][1]), ("ARETURN",)
    ] or not port_config_static.ID.fullmatch(section[1][1])):
        return {}
    code, fields = constructor(methods, owner, "()V")
    if (code[1:3] != [("LOAD", "0"), ("INVOKESPECIAL", CATNIP, "<init>", "()V")]
            or any(name == "<init>" and desc != "()V" or name == "i"
                   for (_, name, desc), _ in owner_method_items(methods, owner))):
        return {}
    values = {}
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", owner) or op[3] != CATNIP_INT or i < 9:
            continue
        field = op[2]
        if fields.get(field) != CATNIP_INT or writes[(field, CATNIP_INT)] != 1:
            continue
        for argc in (2, 3):
            sig = "(" + "I" * argc + f"{STRING}[{STRING}){CATNIP_INT}"
            if code[i-1] != ("INVOKEVIRTUAL", owner, "i", sig):
                continue
            for count in range(17):
                start = i - (6 + argc + 4 * count)
                if start < 3:
                    break
                operands = code[start:i-1]
                offset = 2 + argc
                if (operands[:2] != [("LOAD", "0"), ("LOAD", "0")]
                        or any(token[0] != "INT" for token in operands[2:offset])
                        or operands[offset][0] != "STRING"
                        or operands[offset+1:offset+3] != [("INT", str(count)), ("ARRAY", "java/lang/String")]
                        or any(operands[offset+3+4*n:offset+5+4*n] != [("DUP",), ("INT", str(n))]
                               or (operands[offset+5+4*n][0] not in ("TEXT", "STRING")
                                   and not (operands[offset+5+4*n][:2] == ("GETSTATIC", owner + "$Comments")
                                            and operands[offset+5+4*n][-1] == STRING))
                               or operands[offset+6+4*n] != ("AASTORE",) for n in range(count))):
                    continue
                key = operands[offset][1]
                default, low, *high = [int(token[1]) for token in operands[2:offset]]
                high = high[0] if high else 2147483647  # verified embedded overload
                if not (port_config_static.ID.fullmatch(key) and low <= default <= high):
                    raise ValueError("invalid Catnip integer default or bounds")
                values[field] = dict(key=key, operand=default, bounds=[low, high], path=[section[1][1], key],
                                     builder=f"ConfigBase.i/{argc}", spec=CATNIP, signature="INSTANCE:" + CATNIP_INT)
                break
    return values


def constructor(methods, owner, desc):
    code = methods.get((owner, "<init>", desc), [])
    if (not code or code[0] != ("INSTANCE",) or code[-1] != ("RETURN",)
            or any(op[0].startswith(("IF", "GOTO", "JSR")) or op[0] in {
                "STORE", "INC", "RETURN", "ATHROW", "RET", "TABLESWITCH", "LOOKUPSWITCH"
            } for op in code[:-1])):
        raise ValueError(f"{owner}: missing, conditional or computed constructor {desc}")
    fields = {entry[1:] for entry in methods[owner, "<fields>", "-"] if entry[0] == "INSTANCE"}
    writes = Counter(op[2] for op in code if op[:2] == ("PUTFIELD", owner))
    return code, {name: kind for name, kind in fields if writes[name] == 1}


def definition(code, i, spec, *, parameter=False, receiver=None, review_key=False, exact_instance=False,
               comment_varargs=False):
    """Match the entire assignment, including the builder receiver and the default operand."""
    builder = spec + "$Builder"
    name, kind = code[i][2:]
    minimum = 1 if receiver is not None else 2
    generic = kind == f"L{spec}$ConfigValue;"
    bool_kind, int_kind = f"L{spec}$BooleanValue;", f"L{spec}$IntValue;"
    boolean = kind == bool_kind or (generic and i > 0
                                   and code[i-1] == ("INVOKEVIRTUAL", builder, "define", f"({STRING}Z){bool_kind}"))
    double_kind = f"L{spec}$DoubleValue;"
    double = not parameter and (kind == double_kind or (
        generic and i > 0
        and code[i-1] == ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}DDD){double_kind}")
    ))
    integer = kind == int_kind or (generic and i > 0 and
                                  code[i-1] == ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}III){int_kind}"))
    literal = "DOUBLE" if double else "INT"
    if boolean and not parameter:
        call = ("INVOKEVIRTUAL", builder, "define", f"({STRING}Z){bool_kind}")
        start, bounds = i - 3, []
    elif double or integer:
        primitive = "DDD" if double else "III"
        returned = double_kind if double else int_kind
        call = ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}{primitive}){returned}")
        start = i - 5
        if start < minimum or any(len(op) != 2 or op[0] != literal for op in code[i-3:i-1]):
            raise ValueError(f"{name}: nonliteral bounds")
        parse = float if double else int
        bounds = [parse(code[i-3][1]), parse(code[i-2][1])]
    else:
        raise ValueError(f"{name}: unsupported type {kind}")
    if (start < minimum or code[i-1] != call or code[start][0] != "STRING"
            or not review_key and len(code[start]) != 2
            or receiver is None and not review_key and not double and code[start][1] != name
            or len(code[start+1]) != 2
            or code[start+1][0] != ("LOAD" if parameter else literal)):
        raise ValueError(f"{name}: expected key and direct default for {call[2]}")
    # ReadRegistrations emits STRING only for exact single-space separators. Other text is opaque.
    key, value = " ".join(code[start][1:]), (float if double else int)(code[start+1][1])
    if review_key and not re.fullmatch(r"[A-Za-z0-9_-]+(?:[ .][A-Za-z0-9_-]+)*", key):
        raise ValueError(f"{name}: unsupported literal setting key")
    if double and (not all(math.isfinite(n) for n in (value, *bounds))
                   or not review_key and not port_config_static.ID.fullmatch(key)):
        raise ValueError(f"{name}: expected finite bounds and a literal key")
    while start >= 2:
        if code[start-1] in (
                ("INVOKEVIRTUAL", builder, "comment", f"({STRING})L{builder};"),
                ("INVOKEVIRTUAL", builder, "translation", f"({STRING})L{builder};")):
            if code[start-2][0] not in ("TEXT", "STRING"):
                raise ValueError(f"{name}: computed builder metadata")
            start -= 2
        elif (double or comment_varargs) and code[start-1] == (
                "INVOKEVIRTUAL", builder, "comment", f"([{STRING})L{builder};"):
            for count in range(1, 17):
                base = start - (3 + 4 * count)
                if (base >= minimum and code[base:base+2] == [
                        ("INT", str(count)), ("ARRAY", "java/lang/String")]
                        and all(code[base+2+4*n:base+4+4*n] == [("DUP",), ("INT", str(n))]
                                and code[base+4+4*n][0] in ("TEXT", "STRING")
                                and code[base+5+4*n] == ("AASTORE",) for n in range(count))):
                    start = base
                    break
            else:
                raise ValueError(f"{name}: computed comment array")
        else:
            break
    if receiver is not None:
        if code[:start] != [receiver]:
            raise ValueError(f"{name}: expected original static builder")
    elif exact_instance and start != 2:
        raise ValueError(f"{name}: expected exact startup builder receiver prefix")
    elif start < 2 or code[start-2:start] != [("LOAD", "0"), ("LOAD", "1")]:
        raise ValueError(f"{name}: unknown builder")
    if not parameter and not (bounds[0] <= value <= bounds[1] if bounds else value in (0, 1)):
        raise ValueError(f"{name}: default outside declared range")
    return dict(key=key, operand=value if bounds else bool(value), bounds=bounds)


def literal_string_array(code, start):
    if (len(code) < start + 2 or code[start][0] != "INT"
            or code[start+1] != ("ARRAY", "java/lang/String")):
        return None
    count = int(code[start][1])
    if not 0 <= count <= 64:
        return None
    selected = dense_array_rows(code, start + 2, count, 1, [("AASTORE",)])
    if selected is None:
        return None
    rows, end = selected
    if any(item[0] not in ("STRING", "TEXT") for (item,) in rows):
        return None
    return end


RESOURCE_SELECTOR = re.compile(r"#?[a-z0-9_.-]+:[a-z0-9_./-]+")


def resource_defaults(values):
    return len(values) <= 64 and all(isinstance(v, str) and len(v) <= 256 and RESOURCE_SELECTOR.fullmatch(v)
                                     for v in values)


def direct_id_list(methods, owner, spec, code, field, at):
    """Read the selected final generic list from the original constructor builder."""
    builder = spec + "$Builder"
    kind, result = f"L{builder};", f"L{spec}$ConfigValue;"
    list_type, supplier, predicate = provider.LIST, provider.SUPPLIER, provider.PREDICATE
    destination = ("STRING_LIST", field, result)
    if destination not in methods.get((owner, "<fields>", "-"), ()):
        return
    start = next((i + 1 for i in range(at - 1, 0, -1) if code[i][0] in ("PUTFIELD", "POP")), 1)
    leaf = code[start:at]
    offsets = [i for i in range(len(leaf) - 1) if leaf[i:i+2] == [("LOAD", "0"), ("LOAD", "1")]]
    if len(offsets) != 1:
        return
    current = offsets[0] + 2
    while current < len(leaf):
        end = literal_string_array(leaf, current)
        if end is not None and leaf[end:end+1] == [("INVOKEVIRTUAL", builder, "comment", f"([{STRING}){kind}")]:
            current = end + 1
        elif (leaf[current][0] in ("TEXT", "STRING")
              and leaf[current+1:current+2] == [("INVOKEVIRTUAL", builder, "comment", f"({STRING}){kind}")]):
            current += 2
        else:
            break
    if not (current < len(leaf) - 2 and len(leaf[current]) == 2 and leaf[current][0] == "STRING"
            and port_config_static.DOTTED_ID.fullmatch(leaf[current][1])):
        return
    key, operands, call = leaf[current][1], leaf[current+1:-1], leaf[-1]
    method = ("INVOKEVIRTUAL", builder)
    empty_array = [("NEW", "java/util/ArrayList"), ("DUP",),
                   ("INVOKESPECIAL", "java/util/ArrayList", "<init>", "()V")]
    methods_with_sample = {(*method, n, f"({STRING}{t}{supplier}{predicate}){result}"): t
                           for n in ("defineList", "defineListAllowEmpty") for t in (supplier, list_type)}
    values = None
    if (shape := methods_with_sample.get(call)) is not None and len(operands) >= 3:
        default = operands[:-2]
        if shape == supplier and len(default) == 1:
            try:
                values = provider.supplied_strings(methods, owner, default[0], *operands[-2:],
                                                   check=resource_defaults)
            except ValueError:
                return
        elif shape == list_type and default == empty_array:
            empty = ("LAMBDA", "get", "()" + supplier, "CONSTRUCTOR", "java/util/ArrayList", "<init>", "()V")
            try:
                values = provider.supplied_strings(methods, owner, empty, *operands[-2:])
            except ValueError:
                return
    elif call == (*method, "defineList", f"({STRING}{list_type}{predicate}){result}"):
        end = literal_string_array(operands, 0)
        if end is not None and operands[end:] == [
            ("INVOKESTATIC", "java/util/Arrays", "asList", f"([Ljava/lang/Object;){list_type}"),
            ("LAMBDA", "test", "()" + predicate, "STATIC", "java/util/Objects", "nonNull", "(Ljava/lang/Object;)Z"),
        ]:
            literals = operands[4:end:4]
            if all(len(op) == 2 and op[0] == "STRING" for op in literals):
                values = [op[1] for op in literals]
    if values is not None and resource_defaults(values):
        return dict(key=key, values=values)


def startup_constructor(code, owner, spec, fields, writes):
    """Read a plain constructor's balanced native settings sections and leaf assignments."""
    builder = spec + "$Builder"
    kind = f"L{builder};"
    if code[1:3] != [("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V")]:
        raise ValueError("expected plain settings constructor")
    push = ("INVOKEVIRTUAL", builder, "push", f"({STRING}){kind}")
    pop = ("INVOKEVIRTUAL", builder, "pop", f"(){kind}")
    comment = ("INVOKEVIRTUAL", builder, "comment", f"({STRING}){kind}")
    scopes, seen, sections, rows = [], set(), set(), {}
    start = 3
    for end in range(start, len(code) - 1):
        op = code[end]
        if op[0] not in ("POP", "PUTFIELD"):
            continue
        step = code[start:end+1]
        start = end + 1
        if len(step) > 3 and step[:2] == [("LOAD", "1"), pop] and scopes:
            scopes.pop()
            step = step[:1] + step[2:]
        if step == [("LOAD", "1"), pop, ("POP",)] and scopes:
            scopes.pop()
        elif (len(step) >= 4 and step[0] == ("LOAD", "1") and step[-3][0] == "STRING"
                and step[-2:] == [push, ("POP",)] and (len(step) - 4) % 2 == 0
                and all(step[n][0] in ("TEXT", "STRING") and step[n+1] == comment
                        for n in range(1, len(step)-3, 2))):
            section = " ".join(step[-3][1:])
            if len(scopes) == 16 or not re.fullmatch(r"[A-Za-z0-9_ -]+", section) or (*scopes, section) in seen:
                raise ValueError("ambiguous instance settings section")
            scopes.append(section)
            sections.add(tuple(scopes))
        elif op[:2] == ("PUTFIELD", owner) and fields.get(op[2]) == op[3] and writes[op[2:]] == 1:
            row = definition(step, len(step)-1, spec, review_key=True, exact_instance=True)
            key = (*scopes, row["key"])
            if not port_config_static.ID.fullmatch(key[-1]) or key in seen or key in sections:
                raise ValueError("ambiguous instance setting")
            seen.add(key)
            rows[op[2]] = dict(row, path=list(key), signature="INSTANCE:" + op[3], builder="argument 1", spec=spec)
        else:
            raise ValueError("unknown code in settings constructor")
    if scopes or start != len(code) - 1:
        raise ValueError("incomplete instance settings sections")
    return rows


def group(methods, child, spec, desc, slots=(3, 4)):
    code, fields = constructor(methods, child, desc)
    params, copies = [], []
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", child):
            continue
        if fields.get(op[2]) != op[3]:
            raise ValueError(f"{child}.{op[2]}: expected one final assignment")
        if op[3] == "I" and code[i-2] == ("LOAD", "0") and code[i-1][0] == "LOAD":
            # Some implementations store a second copy of each constructor argument.
            copies.append((op[2], int(code[i-1][1])))
            continue
        params.append(definition(code, i, spec, parameter=True))
    if [p["operand"] for p in params] != list(slots):
        raise ValueError(f"{child}: expected {len(slots)} ordered integer defaults")
    if copies and copies != [(p["key"] + "Default", p["operand"]) for p in params]:
        raise ValueError(f"{child}: unrecognized copies of defaults")
    return dict(descriptor=desc, parameters=params, fields={})


def forwarded(methods, code, i, spec):
    """Prove call-site arguments and check local range definitions when available."""
    builder = spec + "$Builder"
    name, kind = code[i][2:]
    child = kind[1:-1]
    call = code[i-1]
    prefix = f"(L{builder};{STRING}{STRING}"
    if len(call) != 4 or not call[-1].startswith(prefix):
        return None
    factory = call[0] == "INVOKESTATIC"
    result = kind if factory else "V"
    suffix = call[-1][len(prefix):]
    if suffix == ")" + result:
        # A library may define the defaults itself. Keep the unresolved route
        # under review until an explicitly pinned provider proves its body.
        receiver = [("LOAD", "0"), *([] if factory else [("NEW", child), ("DUP",)]), ("LOAD", "1")]
        if (i < 3 + len(receiver) or (child, "<fields>", "-") in methods or call[1] != child
                or not factory and call[:3] != ("INVOKESPECIAL", child, "<init>")
                or code[i-3-len(receiver):i-3] != receiver or code[i-3][0] != "STRING"
                or code[i-2] != ("STRING", name)):
            raise ValueError(f"{name}: unverified provider path")
        return dict(group=child, descriptor=prefix + ")V", factory=list(call[1:]) if factory else None,
                    label=" ".join(code[i-3][1:]))
    if not re.fullmatch(rf"I{{1,{MAX_FORWARDED}}}\)" + re.escape(result), suffix):
        raise ValueError(f"{name}: expected forwarded integer defaults")
    count = suffix.index(")")
    desc = prefix + "I" * count + ")V"
    constructor_call = ("INVOKESPECIAL", child, "<init>", desc)
    new = [("NEW", child), ("DUP",)]
    if factory:
        body = [("STATIC",), *new, *(("LOAD", str(k)) for k in range(count + 3)),
                constructor_call, ("ARETURN",)]
        if methods.get(call[1:]) != body:
            raise ValueError(f"{name}: unresolved or computed settings factory")
    elif call != constructor_call:
        raise ValueError(f"{name}: expected direct settings constructor")
    receiver = [("LOAD", "0"), *([] if factory else new), ("LOAD", "1")]
    start = i - count - 3
    if (start < len(receiver) or code[start-len(receiver):start] != receiver
            or code[start][0] != "STRING" or code[start+1] != ("STRING", name)
            or any(op[0] != "INT" for op in code[start+2:i-1])):
        raise ValueError(f"{name}: expected literal label, matching settings path and defaults")
    entry = dict(group=child, descriptor=desc, factory=list(call[1:]) if factory else None,
                 label=" ".join(code[start][1:]), defaults=[int(op[1]) for op in code[start+2:i-1]])
    if (child, "<fields>", "-") in methods:
        entry["parameters"] = group(methods, child, spec, desc, range(4, count + 4))["parameters"]
    return entry


def profiles(methods, owner, spec, writes):
    builder = spec + "$Builder"
    desc = f"(L{builder};)V"
    pair = f"(L{builder};{STRING}II)V"
    result = dict(descriptor=desc, groups={}, values={}, initializers={}, forwarded={}, review={},
                  literal_lists={})
    try:
        code, fields = constructor(methods, owner, desc)
    except ValueError as error:
        result["review"][owner] = str(error)
        return result
    try:
        result["startup_scalars"] = startup_constructor(code, owner, spec, fields, writes)
    except ValueError as error:
        result["startup_review"] = str(error)
    alias_sites = {}
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", owner):
            continue
        name, kind = op[2:]
        scalar = kind in (f"L{spec}$BooleanValue;", f"L{spec}$IntValue;", f"L{spec}$DoubleValue;") or (
            kind == f"L{spec}$ConfigValue;" and i > 0
            and code[i-1] == ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}DDD)L{spec}$DoubleValue;")
        )
        child = kind[1:-1]
        if (kind == f"L{spec}$ConfigValue;" and fields.get(name) == kind and writes[name, kind] == 1
                and (literal := direct_id_list(methods, owner, spec, code, name, i)) is not None):
            result["literal_lists"][name] = literal
            continue
        try:
            if not scalar:
                args = forwarded(methods, code, i, spec) if kind.startswith("L") else None
                if args is not None:
                    if fields.get(name) != kind:
                        raise ValueError(f"{name}: expected one final assignment")
                    if "defaults" in args:
                        result["forwarded"][name] = args
                    else:
                        result["review"][name] = dict(type=kind, reason="requires settings provider", call=args)
                    continue
                if (child, "<init>", pair) not in methods:
                    continue
            if scalar and ("MUTABLE", name, kind) in methods[owner, "<fields>", "-"]:
                if writes[name, kind] != 1:
                    raise ValueError(f"{name}: additional or ambiguous settings writer")
                result["initializers"][name] = definition(code, i, spec, review_key=True, comment_varargs=True)
                continue
            if fields.get(name) != kind or (scalar and kind in (f"L{spec}$DoubleValue;", f"L{spec}$ConfigValue;")
                                            and writes[name, kind] != 1):
                raise ValueError(f"{name}: expected one final assignment")
            if scalar:
                value = definition(code, i, spec, review_key=True, comment_varargs=True)
                if value["key"] != name and writes[name, kind] != 1:
                    raise ValueError(f"{name}: additional or ambiguous settings writer")
                if (value["key"] != name and kind != f"L{spec}$ConfigValue;"
                        and re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*(?: [A-Za-z0-9_]+)*", value["key"])):
                    alias_sites[name] = i
                result["values"][name] = value
                continue
            if child not in result["groups"]:
                result["groups"][child] = group(methods, child, spec, pair)
            row = result["groups"][child]
            if (i < 8 or code[i-8:i-4] != [("LOAD", "0"), ("NEW", child), ("DUP",), ("LOAD", "1")]
                    or code[i-4][0] != "STRING" or code[i-3][0] != "INT" or code[i-2][0] != "INT"
                    or code[i-1] != ("INVOKESPECIAL", child, "<init>", pair)):
                raise ValueError(f"{name}: expected literal profile name and defaults")
            values = [int(code[i-3][1]), int(code[i-2][1])]
            for param, value in zip(row["parameters"], values, strict=True):
                low, high = param["bounds"]
                if not low <= value <= high:
                    raise ValueError(f"{name}.{param['key']}: default outside declared range")
            row["fields"][name] = dict(label=" ".join(code[i-4][1:]), defaults=values)
        except ValueError as error:
            result["review"][name] = dict(type=kind, reason=str(error))

    if alias_sites:
        # An unqualified reviewed key must be unique within this constructor.
        # Include strict, mutable and erased assignments, even if an additional
        # writer prevents selecting the corresponding field.
        counts = Counter()
        for i, op in enumerate(code):
            if op[:2] != ("PUTFIELD", owner):
                continue
            try:
                direct = definition(code, i, spec, review_key=True, comment_varargs=True)
            except ValueError:
                continue
            counts[direct["key"]] += 1

        for name, i in alias_sites.items():
            try:
                # Retain the narrower reviewed-leaf metadata grammar.
                value = definition(code, i, spec, review_key=True)
            except ValueError:
                continue
            key = value["key"]
            # Exact-key policies still consume the original scalar evidence.
            result.setdefault("aliases", {})[name] = result["values"].pop(name)
            note = dict(type=code[i][3], reason=(
                f"{name}: expected key {name!r} for a plain rule, review exact setting key {key!r}"
            ))
            if counts[key] == 1:
                note["literal"] = dict(factory=list(code[i-1][1:]), **value)
            else:
                note["reviewed_blocker"] = f"ambiguous settings key {key!r}"
            result["review"][name] = note
    return result


def section_parameter(methods, owner, child, desc):
    """An inner settings object stores its boxed integer via parent[.field...].define."""
    code, _ = constructor(methods, child, desc)
    if len(code) < 9 or code[-2][:2] != ("PUTFIELD", child):
        raise ValueError("expected a single stored setting")
    field, kind = code[-2][2:]
    key, call = code[-6], code[-3]
    if (len(key) != 2 or key[0] != "STRING" or not re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", key[1])
            or not any(f[0] != "STATIC" and f[1:] == (field, kind) for f in methods[child, "<fields>", "-"])
            or not kind.startswith("L") or len(call) != 4 or call[0] not in ("INVOKEINTERFACE", "INVOKEVIRTUAL")
            or call[2:] != ("define", f"({STRING}Ljava/lang/Object;){kind}")
            or code[-5:-3] != [("LOAD", "3"),
                               ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")]):
        raise ValueError("expected a named integer passed directly to define")
    receiver = call[1]
    i = len(code) - 7
    while i >= 0 and code[i][0] == "GETFIELD" and code[i][3] == f"L{receiver};":
        receiver = code[i][1]
        i -= 1
    if (i < 1 or receiver != owner or code[i-1:i+1] != [("LOAD", "0"), ("LOAD", "1")]
            or any(op[0] == "PUTFIELD" and op[3] != f"L{owner};" for op in code[:i-1])):
        raise ValueError("expected the section's parent as builder source")
    # The key passed to the provider need not equal the Java backing field.
    # Preserve both so changing either invalidates an update.
    return dict(key=key[1], field=field, operand=3, bounds=None, provider=list(call[1:]),
                path=[list(op[1:]) for op in code[i+1:-6]]), kind


def section_call(code, i, child, desc, bodies, base):
    """Only accept a literal profile with empty trailing varargs and no object substitution."""
    factory = None
    if code[i-1][:2] == ("INVOKEVIRTUAL", child):
        _, _, method, result = code[i-1]
        factory = [child, method, result]
        finish = [("LOAD", "0"), ("ARETURN",)]
        if result != f"()L{child};" or bodies.get(tuple(factory)) not in (
                [("INSTANCE",), *finish],
                [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", base, method, f"()L{base};"),
                 ("POP",), *finish]):
            raise ValueError("expected a finalizer returning the original section")
        i -= 1
    if (i < 9 or code[i-9:i-5] != [("LOAD", "0"), ("NEW", child), ("DUP",), ("LOAD", "0")]
            or code[i-5][0] != "STRING" or code[i-4][0] != "INT"
            or code[i-3:i] != [("INT", "0"), ("ARRAY", "java/lang/String"),
                               ("INVOKESPECIAL", child, "<init>", desc)]):
        raise ValueError("expected literal section label, integer and empty string array")
    return dict(group=child, descriptor=desc, factory=factory, label=" ".join(code[i-5][1:]),
                defaults=[int(code[i-4][1])])


def nested_profiles(jar, digest, sections):
    """Find parent-owned sections independently of the Forge builder classes."""
    if not sections.classes:
        return {}
    methods = next(method_groups([sections], "--settings"))
    children = {}
    for child, name, desc in methods:
        if name == "<init>" and (m := re.fullmatch(r"\(L([^;]+);Ljava/lang/String;I\[Ljava/lang/String;\)V", desc)):
            owner = m[1]
            if any(f[0] != "STATIC" and f[2] == f"L{child};"
                   for f in methods.get((owner, "<fields>", "-"), ())):
                children.setdefault(owner, {})[child] = desc
    if not children:
        return {}

    # Mutable fields can also be written by helpers which never invoke a
    # constructor. Re-read all references to each section and entry type.
    refs = Registrations()
    markers = set()
    for group_types in children.values():
        for child, desc in group_types.items():
            markers.add(f"L{child};")
            code = methods[child, "<init>", desc]
            if len(code) >= 2 and code[-2][:2] == ("PUTFIELD", child) and code[-2][3].startswith("L"):
                markers.add(code[-2][3])
    if len(markers) > 256:
        raise ValueError("too many nested settings types to verify")
    refs.markers = tuple(t.encode() for t in markers)

    class _NestedRefsVisitor:
        __slots__ = ()

        def wants_release_member(self, kind, name):
            return kind == "class"

        def __call__(self, kind, name, raw):
            if kind == "class":
                if name.startswith("META-INF/") and any(marker in raw for marker in refs.markers):
                    raise ValueError(f"{name}: review version-specific section")
                refs(kind, name, raw)

    if Release.visit_members(jar, _NestedRefsVisitor()).sha256 != digest:
        raise ValueError("release changed during section analysis")
    index = next(method_groups([refs], "--settings"))
    writes = Counter(op[2:] for (_, name, _), body in index.items() if name == "<writes>" for op in body)
    bodies = next(method_groups([sections], "--tables"))
    bases = {c: t for c, n, t in bodies if n == "<type>"}
    owners = {}
    for owner, group_types in children.items():
        roots = [key[2] for key, _ in owner_method_items(methods, owner, "<init>")]
        if len(roots) != 1:
            continue
        try:
            code, _ = constructor(methods, owner, roots[0])
        except ValueError:
            continue
        row = dict(descriptor=roots[0], groups={}, values={}, initializers={}, forwarded={}, review={})
        for i, op in enumerate(code):
            if op[:2] != ("PUTFIELD", owner) or (child := op[3][1:-1]) not in group_types:
                continue
            field, kind = op[2:]
            try:
                desc = group_types[child]
                param, entry = section_parameter(methods, owner, child, desc)
                if (not any(f[0] != "STATIC" and f[1:] == (field, kind)
                            for f in methods[owner, "<fields>", "-"])
                        or writes[field, kind] != 1 or writes[param["field"], entry] != 1):
                    raise ValueError("additional or ambiguous section writer")
                binding = section_call(code, i, child, desc, bodies, bases.get(child))
                row["forwarded"][field] = dict(binding, parameters=[param])
            except ValueError as error:
                row["review"][field] = dict(type=kind, reason=str(error))
        if row["forwarded"] or row["review"]:
            owners[owner] = row
    return owners


class SettingsSources:
    """Collect the same bounded class evidence during a standalone or shared release visit."""

    MARKERS = tuple((spec + suffix).encode() for spec in SPECS
                    for suffix in ("$Builder", "$IntValue;", "$BooleanValue;", "$DoubleValue;", "$ConfigValue;")) + (
                        CATNIP_BOOL.encode(), CATNIP_INT.encode(), CATNIP_GROUP_CALL.encode(), CATNIP_NESTED_CALL.encode())

    def __init__(self, source_facades=False):
        import port_config_fields
        self.facades = set() if source_facades else None
        self.annotated = Registrations()
        self.annotated.markers = port_config_fields.MARKERS
        self.sections = Registrations()
        self.sections.markers = (b"Ljava/lang/String;I[Ljava/lang/String;)V",)
        self.reg = Registrations()
        self.reg.markers = self.MARKERS

    def wants_release_member(self, kind, name):
        return kind == "class"

    def __call__(self, kind, name, raw):
        if kind != "class":
            return
        if name.startswith("META-INF/") and any(marker in raw for marker in
                                                self.reg.markers + self.sections.markers + self.annotated.markers):
            raise ValueError(f"{name}: review version-specific settings")
        if self.facades is not None:
            import port_settings_facades
            if port_settings_facades.candidate(name, raw):
                self.facades.add(name.removesuffix(".class"))
        if b"Config" in raw:
            self.reg(kind, name, raw)
            self.annotated(kind, name, raw)
        self.sections(kind, name, raw)


def scan(jar, expected=None, *, source_facades=False):
    sources = SettingsSources(source_facades)
    release = Release.visit_members(jar, sources)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during settings analysis")
    return analyze(release, sources)


def analyze(release, sources):
    with reuse_registration_process():
        return _analyze_inner(release, sources)


def _analyze_inner(release, sources):
    import port_config_fields
    jar = release.source_path
    reg, sections, annotated = sources.reg, sources.sections, sources.annotated
    methods = next(method_groups([reg], "--settings"))
    # The owner of a field reference can be a subclass. Refuse name/type
    # collisions rather than assuming an unexamined inheritance path is safe.
    writes = Counter(op[2:] for (_, name, _), body in methods.items()
                     if name == "<writes>" for op in body)
    roots = {f"(L{spec}$Builder;)V": spec for spec in SPECS}
    owners = {}
    for owner, name, desc in sorted(methods):
        if name == "<init>" and desc in roots:
            if owner in owners:
                raise ValueError(f"{owner}: ambiguous configuration builder")
            owners[owner] = profiles(methods, owner, roots[desc], writes)
    for owner, row in nested_profiles(jar, release.sha256, sections).items():
        if owner not in owners:
            owners[owner] = row
            continue
        # A Forge builder can also delegate to a parent-bound section.
        config = owners[owner]
        if (config["descriptor"] != row["descriptor"]
                or (config["forwarded"].keys() | config["review"].keys())
                & (row["forwarded"].keys() | row["review"].keys())):
            raise ValueError(f"{owner}: ambiguous configuration section")
        for key in ("forwarded", "review"):
            config[key].update(row[key])
    for owner, config in port_config_fields.profiles(jar, release.sha256, annotated).items():
        if owner in owners:
            raise ValueError(f"{owner}: ambiguous builder and annotated settings")
        owners[owner] = config
    port_config_static.attach(owners, jar, release.sha256, reg, methods, definition)
    port_config_static.attach_local(owners, jar, release.sha256, reg, definition, literal_string_array)
    catnip_ranges = catnip_groups = None
    for declaring, name, desc in methods:
        if name != "<init>" or desc != "()V" or declaring in owners:
            continue
        try:
            literals = catnip_bools(methods, declaring, writes)
        except ValueError:
            continue
        integers, review = {}, None
        try:
            integers = catnip_ints(methods, declaring, writes)
        except ValueError as error:
            review = str(error)
        if integers and catnip_ranges is None:
            try:
                catnip_int_helper(jar, release)
                catnip_ranges = True
            except ValueError as error:
                catnip_ranges = str(error)
        scalars = integers if catnip_ranges is True else {}
        code = methods[declaring, name, desc]
        if (literals or integers) and any(op[-1:] == (CATNIP_GROUP_CALL,) for op in code):
            try:
                if catnip_groups is None:
                    try:
                        catnip_group_helper(jar, release)
                        catnip_groups = True
                    except ValueError as error:
                        catnip_groups = str(error)
                if catnip_groups is not True:
                    raise ValueError(catnip_groups)
                parents = catnip_root_parents(methods, declaring)
                if len(parents) != 1 or catnip_root_parents(methods, parents[0]):
                    raise ValueError("expected one direct depth-zero Catnip config section")
                get_name = methods.get((declaring, "getName", f"(){STRING}"), [])
                if (len(get_name) != 3 or len(get_name[1]) != 2 or get_name[1][0] != "STRING"
                        or not port_config_static.ID.fullmatch(get_name[1][1])):
                    raise ValueError("expected a literal Catnip section name")
                _, fields = constructor(methods, declaring, desc)
                paths = catnip_paths(code, declaring, get_name[1][1], fields)
                scalars = {f: v | {"path": paths[f] + [v["key"]]} for f, v in scalars.items() if f in paths}
                scalars.update({f: dict(key=k, operand=b, bounds=[], path=paths[f] + [k],
                                        builder="ConfigBase.b", spec=CATNIP, signature="INSTANCE:" + CATNIP_BOOL)
                                for f, (k, b) in literals.items() if f in paths})
            except ValueError as error:
                scalars, review = {}, str(error)
        if literals or integers:
            owners[declaring] = dict(descriptor=desc, review={}, catnip_bools=literals,
                                     startup_scalars=scalars,
                                     startup_review=review or (catnip_ranges if isinstance(catnip_ranges, str) else None))
    # A numeric version can replace a direct owner without retaining any
    # settings marker. Keep the decoded base receipt, not a native policy.
    for owner in class_members(release.hashes).numeric_shadows & owners.keys():
        if ("class", owner + ".class") in release.hashes:
            owners[owner]["versioned_owner"] = True
    blockstates = sorted(f"{m[1]}:{m[2]}" for kind, path in release.hashes
                         if kind == "assets" and (m := re.fullmatch(r"assets/([^/]+)/blockstates/(.+)\.json", path)))
    report = dict(sha256=release.sha256, owners=owners, blockstates=blockstates)
    if sources.facades is not None:
        import port_settings_facades
        report["source_facade_operands"] = port_settings_facades.resolve(release, sources.facades)
    return report


def native_type(param, rule):
    if not isinstance(rule, list) or not rule or not isinstance(rule[0], str):
        raise ValueError(f"{param['key']}: expected Rust type and accepted bounds")
    bounds = param["bounds"]
    if (rule[0] == "f64" and len(rule) == 3 and rule[1:] == bounds
            and all(type(n) is float and math.isfinite(n) for n in (*bounds, *rule[1:]))):
        return rule[0]
    if (rule[1:] != bounds or any(type(n) != int for n in rule[1:])
            or (not bounds and rule[0] != "bool")
            or (bounds and (bounds[0] < 0 or bounds[1] > LIMITS.get(rule[0], -1)))):
        raise ValueError(f"{param['key']}: review bounds {bounds} and native type")
    return rule[0]


def startup_scalar(owner, row, name, policy):
    value = row.get("startup_scalars", {}).get(name)
    if value is None:
        reason = row.get("startup_review") or row["review"].get("<clinit>", {}).get("reason") \
            or "unsupported startup scalar"
        raise ValueError(f"{owner}.{name}: {reason}")
    if (not isinstance(policy, dict) or "rule" not in policy or policy.keys() - {"path", "rule", "template_only"}
            or ("path" in policy and policy["path"] != value["path"])
            or type(policy.get("template_only", False)) is not bool):
        raise ValueError(f"{owner}.{name}: review exact startup configuration path")
    rule, bounds = policy["rule"], value["bounds"]
    operand = value["operand"]
    if not bounds and type(operand) in (int, float):
        if (not isinstance(rule, list) or len(rule) != 1 or not isinstance(rule[0], str)
                or (type(operand) is float and (rule[0] != "f64" or not math.isfinite(operand)))
                or (type(operand) is int and not (
                    rule[0] in ("i32", "i64") and -(2**31) <= operand < 2**31
                    or 0 <= operand <= LIMITS.get(rule[0], -1)))):
            raise ValueError(f"{owner}.{name}: review typed default without source bounds")
        kind = rule[0]
    elif (type(operand) is int and rule
            and isinstance(rule, list) and rule[0] in ("i32", "i64")):
        if rule[1:] != bounds or any(type(n) is not int for n in rule[1:]) \
                or not -(2**31) <= bounds[0] <= bounds[1] < 2**31:
            raise ValueError(f"{owner}.{name}: review exact signed bounds")
        kind = rule[0]
    else:
        kind = native_type(value, rule)
    return dict(group=None, keys=[value["key"]], types=[kind], defaults=[value["operand"]],
                declaring=owner, config_path=value["path"], builder=value["builder"], spec=value["spec"],
                descriptor=value["signature"], startup=True, **({"bounds": bounds} if bounds else {}),
                **({"template_only": True} if policy.get("template_only") else {}))


def select_forwarded(row, child, schema):
    if (not isinstance(schema, dict) or schema.keys() != {"fields", "parameters"}
            or not isinstance(schema["fields"], list) or not schema["fields"]
            or not isinstance(schema["parameters"], list) or not 1 <= len(schema["parameters"]) <= MAX_FORWARDED):
        raise ValueError(f"{child}: expected reviewed field names and constructor parameters")
    keys, types, bounds = [], [], []
    for rule in schema["parameters"]:
        if (not isinstance(rule, list) or len(rule) != 4 or not isinstance(rule[0], str)
                or not re.fullmatch("[a-zA-Z_][a-zA-Z0-9_]*", rule[0]) or rule[0] in keys
                or any(type(n) is not int for n in rule[2:]) or rule[2] > rule[3]):
            raise ValueError(f"{child}: expected unique parameter name, type and range")
        keys.append(rule[0])
        types.append(native_type(dict(key=rule[0], bounds=rule[2:]), rule[1:]))
        bounds.append(rule[2:])
    for name in schema["fields"]:
        if not isinstance(name, str):
            raise ValueError(f"{child}: expected settings field name")
        arg = row.get("forwarded", {}).get(name)
        if not arg or arg["group"] != child or len(arg["defaults"]) != len(keys):
            reason = row["review"].get(name, {}).get("reason", "missing or changed settings call")
            raise ValueError(f"{child}.{name}: {reason}")
        if "parameters" in arg:
            for param, key, limits in zip(arg["parameters"], keys, bounds, strict=True):
                if param["key"] != key or (param["bounds"] is not None and param["bounds"] != limits):
                    raise ValueError(f"{name}.{key}: review local parameter name, order or bounds")
        for key, value, (low, high) in zip(keys, arg["defaults"], bounds, strict=True):
            if not low <= value <= high:
                raise ValueError(f"{name}.{key}: forwarded value outside reviewed range")
        yield name, dict(keys=keys, types=types, **arg)


def select_reviewed_leaves(owner, row, schema):
    """Opt in to exact, uniquely proved direct boolean defaults with display keys."""
    for name, rule in schema.items():
        if (not isinstance(rule, dict) or set(rule) != {"key", "factory", "expected"}
                or not isinstance(rule["key"], str) or not rule["key"]
                or not isinstance(rule["factory"], list) or len(rule["factory"]) != 3
                or not all(isinstance(value, str) for value in rule["factory"])
                or type(rule["expected"]) is not bool):
            raise ValueError(f"{owner}.{name}: expected reviewed boolean key, factory and default")
        value = row["review"].get(name, {}).get("literal")
        spec = next((s for s in SPECS if row.get("descriptor") == f"(L{s}$Builder;)V"), None)
        if (not value or spec is None or type(value.get("operand")) is not bool
                or value["bounds"] or value["key"] != rule["key"]
                or value["factory"] != rule["factory"]
                or value["factory"] != [f"{spec}$Builder", "define",
                                        f"({STRING}Z)L{spec}$BooleanValue;"]
                or value["operand"] is not rule["expected"]):
            raise ValueError(f"{owner}.{name}: missing or changed reviewed boolean leaf")
        yield name, dict(group=None, keys=[name], types=["bool"], defaults=[value["operand"]],
                         label=value["key"], descriptor=row["descriptor"], factory=value["factory"])


def select(report, policy, *, proof=None):
    import port_config_fields

    if isinstance(policy, dict) and "json_groups" in policy:
        prior = {k: v for k, v in policy.items() if k != "json_groups"}
        check_json_group_extension(prior, policy)
        chosen = select(report, prior, proof=proof)
        json_group_fields(chosen, policy)
        return chosen

    if isinstance(policy, dict) and "startup_bindings" in policy:
        chosen = select(report, {k: v for k, v in policy.items() if k != "startup_bindings"}, proof=proof)
        startup_fields(chosen, policy["startup_bindings"])
        return chosen

    if isinstance(policy, dict) and "startup_template" in policy:
        if policy["startup_template"] is not True:
            raise ValueError("startup_template opts in with true")
        chosen = select(report, {k: v for k, v in policy.items() if k != "startup_template"}, proof=proof)
        startup_toml(chosen)
        return chosen

    # A native package can consume settings from independent upstream config
    # classes. Each part keeps its own constructor/field verifier; never flatten
    # two different owners onto one Rust key.
    if isinstance(policy, dict) and set(policy) == {"sections"}:
        sections = policy["sections"]
        if (not isinstance(sections, list) or not 2 <= len(sections) <= 32
                or any(not isinstance(s, dict) or not isinstance(s.get("owner"), str)
                       or "provider" in s or "sections" in s for s in sections)):
            raise ValueError("expected independent, non-provider settings selections")
        chosen = {}
        for section in sections:
            fields = select(report, section)
            if chosen.keys() & fields.keys():
                raise ValueError("ambiguous field from multiple settings owners")
            chosen.update(fields)
        return chosen
    maps = ("groups", "values", "initializers", "literals", "static_specs", "ranged_static_specs",
            "additional_values", "forwarded", "additional_forwarded", "catnip_bools", "startup_scalars",
            "startup_id_lists", "reviewed_leaves")
    if (not isinstance(policy, dict) or set(policy) - {"owner", "blocks", "provider", "startup_reader", "auto_config", *maps}
            or not isinstance(policy.get("owner"), str)
            or not all(isinstance(policy.get(k, {}), dict) for k in maps)):
        raise ValueError("expected settings owner, groups or values")

    if "startup_reader" in policy and (policy["startup_reader"] != "toml" or not policy.get("startup_scalars")):
        raise ValueError("TOML startup reader requires selected startup scalars")

    def builder(name):
        row = report["owners"].get(name)
        if not row or name in row["review"]:
            raise ValueError(f"{name}: missing or unsupported settings constructor")
        if row.get("versioned_owner"):
            raise ValueError(f"{name}: review versioned settings owner")
        return row

    owner = policy["owner"]
    row = builder(owner)
    if "auto_config" in row or "auto_config" in policy:
        if (set(policy) != {"owner", "auto_config", "literals"} or "auto_config" not in row
                or policy["auto_config"] != row["auto_config"]):
            raise ValueError(f"{owner}: select the exact AutoConfig name and primitive fields")
    chosen = {}
    if "catnip_bools" in row and "catnip_bools" in policy:
        if set(policy) != {"owner", "catnip_bools"} or not policy["catnip_bools"]:
            raise ValueError(f"{owner}: select exact Catnip field and key pairs")
        keys = [key for key, _ in row["catnip_bools"].values()]
        for field, key in policy["catnip_bools"].items():
            if (not isinstance(key, str) or not re.fullmatch(r"[a-z][A-Za-z0-9]*", key)
                    or keys.count(key) != 1 or row["catnip_bools"].get(field, (None,))[0] != key):
                raise ValueError(f"{owner}.{field}: missing or ambiguous exact Catnip boolean {key}")
            chosen[key] = dict(group=None, keys=[key], types=["bool"],
                               defaults=[row["catnip_bools"][field][1]])
        return chosen
    if "catnip_bools" in policy:
        raise ValueError(f"{owner}: missing Catnip constructor")
    for child, schema in policy.get("groups", {}).items():
        for error in row["review"].values():
            if error["type"] == f"L{child};":
                raise ValueError(error["reason"])
        group = row.get("groups", {}).get(child)
        if not group or not group["fields"] or not isinstance(schema, list) or len(schema) != 2:
            raise ValueError(f"{child}: expected a reviewed pair of settings")
        keys, types = [], []
        for param, rule in zip(group["parameters"], schema, strict=True):
            if not isinstance(rule, list) or not rule or rule[0] != param["key"]:
                raise ValueError(f"{child}: review order or name of {param['key']}")
            keys.append(param["key"])
            types.append(native_type(param, rule[1:]))
        for name, entry in group["fields"].items():
            chosen[name] = dict(group=child, keys=keys, types=types, **entry)
    forwarded = [(owner, policy.get("forwarded", {}))]
    for declaring, groups in policy.get("additional_forwarded", {}).items():
        if declaring == owner or not isinstance(groups, dict) or not groups:
            raise ValueError(f"{declaring}: expected profiles from a separate settings owner")
        forwarded.append((declaring, groups))
    for declaring, groups in forwarded:
        for child, schema in groups.items():
            for name, entry in select_forwarded(builder(declaring), child, schema):
                if name in chosen:
                    raise ValueError(f"{child}.{name}: duplicate settings field")
                chosen[name] = entry
    if "provider" in policy:
        for name, entry in provider.resolve(row, policy["provider"], proof, native_type):
            if name in chosen:
                raise ValueError(f"{name}: duplicate settings field")
            chosen[name] = entry
    sources = [(owner, kind, policy.get(kind, {})) for kind in ("values", "initializers")]
    for child, fields in policy.get("additional_values", {}).items():
        if child == owner or not isinstance(fields, dict) or not fields:
            raise ValueError(f"{child}: expected final fields from a separate settings owner")
        sources.append((child, "values", fields))
    for declaring, source, fields in sources:
        config = builder(declaring)
        for name, rule in fields.items():
            if name in chosen:
                raise ValueError(f"{declaring}.{name}: duplicate settings field")
            value = config.get(source, {}).get(name)
            if value is None and source == "values" and isinstance(rule, dict):
                value = config.get("aliases", {}).get(name)
            if value is None:
                reason = config["review"].get(name, {}).get("reason", "missing or unsupported scalar setting")
                raise ValueError(f"{declaring}.{name}: {reason}")
            if type(value["operand"]) is float or value["key"] != name:
                if not isinstance(rule, dict) or rule.keys() != {"key", "rule"} or rule["key"] != value["key"]:
                    raise ValueError(f"{declaring}.{name}: review exact setting key")
                kind = native_type(value, rule["rule"])
                chosen[name] = dict(group=None, keys=[value["key"]], types=[kind], defaults=[value["operand"]],
                                    declaring=declaring, **({"bounds": value["bounds"]} if value["bounds"] else {}))
                continue
            chosen[name] = dict(group=None, keys=[name], types=[native_type(value, rule)], defaults=[value["operand"]])
    for name, field in select_reviewed_leaves(owner, row, policy.get("reviewed_leaves", {})):
        if name in chosen:
            raise ValueError(f"{owner}.{name}: duplicate settings field")
        chosen[name] = field
    for source in ("static_specs", "ranged_static_specs"):
        for name, field in port_config_static.select(owner, row, policy.get(source, {}), native_type, source=source):
            if name in chosen:
                raise ValueError(f"{owner}.{name}: duplicate settings field")
            chosen[name] = field
    for name, binding in policy.get("startup_scalars", {}).items():
        if name in chosen:
            raise ValueError(f"{owner}.{name}: duplicate startup setting")
        chosen[name] = startup_scalar(owner, row, name, binding)
        if "startup_reader" in policy:
            if chosen[name]["types"] not in (["bool"], ["i32"], ["i64"], ["f64"]):
                raise ValueError(f"{name}: unsupported TOML scalar type")
            chosen[name]["startup_reader"] = "toml"
    for name, rule in policy.get("startup_id_lists", {}).items():
        if (name in chosen or not isinstance(rule, dict) or not {"field", "key", "kind"} <= rule.keys()
                or rule.keys() - {"field", "key", "kind", "owner", "path"}
                or not all(isinstance(v, str) for k, v in rule.items() if k != "path")
                or ("path" in rule and (not isinstance(rule["path"], list) or not rule["path"]
                                         or not all(isinstance(p, str) and p for p in rule["path"])))
                or rule["kind"] not in ("id", "id_or_tag")):
            raise ValueError(f"{name}: expected a selected ID list")
        declaring = rule.get("owner", owner)
        config = builder(declaring).get("literal_lists", {}).get(rule["field"], {})
        values = config.get("values")
        if (config.get("key") != rule["key"] or not isinstance(values, list) or not resource_defaults(values)
                or ("path" in rule and rule["path"] != config.get("path"))
                or (rule["kind"] == "id" and any(value.startswith("#") for value in values))):
            raise ValueError(f"{declaring}.{rule['field']}: unproved literal ID list")
        chosen[name] = dict(group=None, keys=[rule["key"]], types=["&[&str]"], defaults=[values],
                            declaring=declaring)
    for name, field in port_config_fields.select(row, policy.get("literals", {}), LIMITS):
        if name in chosen:
            raise ValueError(f"{name}: duplicate settings field")
        chosen[name] = dict(field, declaring=owner)
    if not chosen:
        raise ValueError("select at least one settings field")
    if "blocks" in policy:
        port_settings_probe.bind(chosen, policy, set(report["blockstates"]))
    return chosen


def check_update(before, after):
    for name in sorted(before.keys() | after.keys()):
        if name not in before or name not in after:
            raise ValueError(f"review new or retired settings field {name}")
        provider.check_lists(name, before[name], after[name])
        old, new = before[name], after[name]
        identity = ("group", "label", "descriptor", "factory", "parameters", "keys")
        if "config_path" in old or "config_path" in new:
            identity += ("declaring", "types", "config_path", "builder", "spec", "startup", "template_only")
        if "bounds" in old or "bounds" in new:
            identity += ("declaring", "types", "bounds")
        if any(old.get(key) != new.get(key) for key in identity):
            raise ValueError(f"review reclassified settings field {name}")
        if old["group"] and any(a > b for a, b in zip(old["defaults"], new["defaults"], strict=True)):
            raise ValueError(f"review saved data before reducing {name}")


def rust_setting(field):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", field).upper()


JSON_NATIVE_FIELD = re.compile(r"[a-z][a-z0-9_]{0,63}")
JSON_KEY = re.compile(r"[a-z][A-Za-z]{0,63}")
JSON_RESERVED = set("as async await break const continue crate dyn else enum extern false fn for gen if impl in "
                    "let loop match mod move mut pub ref return self static struct super trait true type unsafe use "
                    "where while yield abstract become box do final macro override priv try typeof unsized virtual union".split())


def json_native_name(key):
    name = rust_setting(key).lower()
    first, *rest = name.split("_")
    if first + "".join(part.capitalize() for part in rest) != key or name in JSON_RESERVED:
        raise ValueError(f"{key}: ambiguous or reserved JSON field spelling")
    return name


def json_extended_spec(group):
    """New binding modes are explicit; existing named serde groups retain their wire format."""
    mode = group["mode"]
    if (mode not in ("serde", "value_strict", "value_lenient")
            or mode != "serde" and (not group["copy"] or group["deny_unknown"])):
        raise ValueError("invalid extended JSON settings reader mode")
    fields = group["fields"]
    names, keys, sources = set(), set(), set()
    for field in fields:
        if (not isinstance(field, dict) or not {"key", "source"} <= field.keys()
                <= {"key", "source", "parameter", "field", "as"}
                or any(not isinstance(field.get(k), str) or not JSON_KEY.fullmatch(field[k])
                       for k in ("key", "source"))
                or ("parameter" in field and
                    (not isinstance(field["parameter"], str) or not JSON_KEY.fullmatch(field["parameter"])))
                or ("as" in field and (mode != "value_lenient" or field["as"] != "i64"))
                or ("field" in field and mode == "serde")):
            raise ValueError("invalid exact JSON binding field")
        default_name = json_native_name(field["key"])
        name = field.get("field", default_name)
        source = (field["source"], field.get("parameter"))
        if (not isinstance(name, str) or not JSON_NATIVE_FIELD.fullmatch(name)
                or name in JSON_RESERVED or name in names or field["key"] in keys or source in sources):
            raise ValueError("duplicate or invalid JSON binding name or source")
        names.add(name)
        keys.add(field["key"])
        sources.add(source)
    return keys, sources


def json_group_specs(policy):
    """Bounded appended named groups, in the reviewed native field order."""
    groups = policy.get("json_groups")
    if not isinstance(groups, list) or not 1 <= len(groups) <= 16:
        raise ValueError("expected one to sixteen named JSON settings groups")
    names, selected, sources = set(), set(), set()
    for group in groups:
        required = {"name", "fields", "copy", "deny_unknown"}
        if (not isinstance(group, dict) or group.keys() not in (required, required | {"mode"})
                or not isinstance(group["name"], str) or not re.fullmatch(r"[A-Z][A-Za-z0-9]{0,47}", group["name"])
                or group["name"] in names or type(group["copy"]) is not bool
                or type(group["deny_unknown"]) is not bool):
            raise ValueError("invalid or duplicate JSON settings group")
        fields = group["fields"]
        if not isinstance(fields, list) or not 1 <= len(fields) <= 32:
            raise ValueError("expected one to thirty-two reviewed JSON binding fields")
        if "mode" in group:
            keys, bound = json_extended_spec(group)
        else:
            if (any(not isinstance(name, str) or not JSON_KEY.fullmatch(name) for name in fields)
                    or len(set(fields)) != len(fields)):
                raise ValueError("expected distinct reviewed JSON scalar names")
            keys, bound = set(fields), {(name, None) for name in fields}
        if selected & keys or sources & bound:
            raise ValueError("expected distinct reviewed JSON scalar names and binding sources")
        names.add(group["name"])
        selected.update(keys)
        sources.update(bound)
    return groups

def check_json_group_extension(before, after):
    """Rendering changes no previously reviewed literal or existing native group."""
    def exact(value):
        return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)

    allowed = {"owner", "values", "initializers", "literals", "additional_values", "groups", "forwarded",
               "additional_forwarded", "catnip_bools", "blocks", "provider", "json_groups"}
    if (not isinstance(before, dict) or not isinstance(after, dict)
            or not isinstance(before.get("owner"), str) or not before["owner"]
            or before.keys() - allowed or after.keys() - allowed
            or exact({k: v for k, v in before.items() if k != "json_groups"})
            != exact({k: v for k, v in after.items() if k != "json_groups"})):
        raise ValueError("JSON settings extension cannot change existing legacy scalar rules")
    prior = json_group_specs(before) if "json_groups" in before else []
    current = json_group_specs(after)
    if len(current) <= len(prior) or exact(prior) != exact(current[:len(prior)]):
        raise ValueError("JSON settings extension must append distinct groups")
    if "provider" in after:
        # A protected provider receipt may be retained unchanged, but no new JSON
        # binding may select a provider or forwarded tuple member in that policy.
        for group in current:
            if "mode" not in group or any("parameter" in field for field in group["fields"]):
                raise ValueError("provider-bearing JSON settings require explicit direct scalar bindings")
    return prior, current


def legacy_json_rules(policy):
    rules = {}
    additional = policy.get("additional_values", {})
    if not isinstance(additional, dict):
        raise ValueError("expected reviewed direct scalar owners")
    for fields in (policy.get("values", {}), policy.get("initializers", {}),
                   policy.get("literals", {}), *additional.values()):
        if not isinstance(fields, dict):
            raise ValueError("expected reviewed direct scalar rules")
        for name, rule in fields.items():
            rules.setdefault(name, []).append(rule)
    aliases = policy.get("catnip_bools", {})
    if not isinstance(aliases, dict) or any(not isinstance(name, str) for name in aliases.values()):
        raise ValueError("expected reviewed Catnip boolean rules")
    for name in aliases.values():
        rules.setdefault(name, []).append(["bool"])
    return rules


def json_literal_rule(rule, value):
    """Match an exact primitive type and the prior reviewed finite unsigned bounds."""
    if not isinstance(rule, list) or not rule or not isinstance(rule[0], str):
        raise ValueError("invalid reviewed JSON literal rule")
    kind, *bounds = rule
    if not ((kind == "bool" and type(value) is bool and not bounds)
            or (kind in LIMITS and type(value) is int and len(bounds) == 2
                and all(type(n) is int for n in bounds)
                and 0 <= bounds[0] <= value <= bounds[1] <= LIMITS[kind])):
        raise ValueError("JSON binding needs a reviewed boolean or bounded unsigned literal")
    return kind, bounds


def json_forwarded_profile(policy, source):
    """Only a directly reviewed primary/independent forwarded tuple, never a provider projection."""
    if "provider" in policy:
        raise ValueError("provider JSON tuple projection is not supported")
    additional = policy.get("additional_forwarded", {})
    if not isinstance(additional, dict):
        raise ValueError("invalid reviewed forwarded owners")
    choices = []
    for profiles in (policy.get("forwarded", {}), *additional.values()):
        if not isinstance(profiles, dict):
            raise ValueError("invalid reviewed forwarded profiles")
        for child, spec in profiles.items():
            if (not isinstance(spec, dict) or spec.keys() != {"fields", "parameters"}
                    or not isinstance(spec["fields"], list)):
                raise ValueError("invalid reviewed forwarded profile")
            if source not in spec["fields"]:
                continue
            if spec["fields"].count(source) != 1:
                raise ValueError("ambiguous reviewed tuple source")
            choices.append((child, spec["parameters"]))
    if len(choices) != 1 or source in legacy_json_rules(policy):
        raise ValueError(f"{source}: missing or ambiguous forwarded JSON tuple")
    child, parameters = choices[0]
    if (not isinstance(parameters, list) or not 2 <= len(parameters) <= 16
            or any(not isinstance(p, list) or len(p) != 4
                   or not isinstance(p[0], str) or not JSON_KEY.fullmatch(p[0])
                   or not isinstance(p[1], str) or p[1] not in LIMITS
                   or any(type(n) is not int for n in p[2:])
                   or not 0 <= p[2] <= p[3] <= LIMITS[p[1]] for p in parameters)
            or len({p[0] for p in parameters}) != len(parameters)):
        raise ValueError("JSON tuple needs exact ordered bounded unsigned parameters")
    return child, parameters


def json_extended_fields(chosen, policy, group):
    rules = legacy_json_rules(policy)
    fields = []
    for binding in group["fields"]:
        source = binding["source"]
        evidence = chosen.get(source)
        constant = rust_setting(source)
        if not evidence or evidence.get("startup") or evidence.get("template_only"):
            raise ValueError(f"{source}: missing exact prior JSON binding evidence")
        if "parameter" in binding:
            child, parameters = json_forwarded_profile(policy, source)
            keys, kinds = [p[0] for p in parameters], [p[1] for p in parameters]
            if (evidence.get("group") != child or evidence.get("keys") != keys
                    or evidence.get("types") != kinds or len(evidence.get("defaults", ())) != len(parameters)
                    or binding["parameter"] not in keys):
                raise ValueError(f"{source}: JSON tuple proof, order or parameter changed")
            for parameter, value in zip(parameters, evidence["defaults"], strict=True):
                json_literal_rule(parameter[1:], value)
            index = keys.index(binding["parameter"])
            kind, bounds = json_literal_rule(parameters[index][1:], evidence["defaults"][index])
            constant += f".{index}"
        else:
            declared = rules.get(source, [])
            if (evidence.get("group") is not None or len(declared) != 1
                    or evidence.get("keys") != [source] or len(evidence.get("defaults", ())) != 1):
                raise ValueError(f"{source}: JSON group needs an exact direct legacy scalar")
            kind, bounds = json_literal_rule(declared[0], evidence["defaults"][0])
            if evidence.get("types") != [kind]:
                raise ValueError(f"{source}: JSON binding scalar type changed")
        if group["mode"] == "value_lenient":
            if binding.get("as") == "i64" and kind in ("u8", "u16", "u32"):
                kind, constant = "i64", f"i64::from({constant})"
            elif kind != "bool" or "as" in binding:
                raise ValueError("lenient JSON binding accepts bool or explicit lossless signed widening")
        elif "as" in binding:
            raise ValueError("JSON widening requires the explicit lenient reader")
        fields.append((binding.get("field", json_native_name(binding["key"])),
                       binding["key"], constant, kind, bounds))
    return fields


def json_extended_module(group, fields):
    name, mode = "Json" + group["name"], group["mode"]
    if mode == "serde":
        traits = "Clone, Copy, serde::Deserialize" if group["copy"] else "serde::Deserialize"
        deny = ", deny_unknown_fields" if group["deny_unknown"] else ""
        lines = ["", f"#[derive({traits})]", f'#[serde(default, rename_all = "camelCase"{deny})]']
    else:
        lines = ["", "#[derive(Clone, Copy)]"]
    lines.append(f"pub(crate) struct {name} {{")
    lines.extend(f"    pub(crate) {field}: {kind}," for field, _, _, kind, _ in fields)
    lines.extend(("}", "", "#[rustfmt::skip]", f"impl Default for {name} {{",
                  "    fn default() -> Self {", "        Self {"))
    lines.extend(f"            {field}: {constant}," for field, _, constant, _, _ in fields)
    lines.extend(("        }", "    }", "}"))
    checks = [f"({bounds[0]}..={bounds[1]}).contains(&self.{field})"
              for field, _, _, _, bounds in fields if bounds]
    if mode == "serde":
        if checks:
            lines.extend(("", "#[rustfmt::skip]", f"impl {name} {{",
                          "    pub(crate) fn valid(&self) -> bool {", "        " + checks[0]))
            lines.extend("            && " + check for check in checks[1:])
            lines.extend(("    }", "}"))
        return lines
    lines.extend(("", "#[rustfmt::skip]", f"impl {name} {{"))
    if mode == "value_strict":
        lines.extend(("    pub(crate) fn read_value(value: &serde_json::Value) -> Option<Self> {",
                      "        let object = value.as_object()?;", "        let defaults = Self::default();",
                      "        let parsed = Self {"))
        for field, key, _, kind, _ in fields:
            read = ("value.as_bool()?" if kind == "bool" else "value.as_u64()?" if kind == "u64"
                    else f"{kind}::try_from(value.as_u64()?).ok()?")
            lines.extend((f'            {field}: match object.get("{key}") {{',
                          f"                None => defaults.{field},",
                          f"                Some(value) => {read},", "            },"))
        lines.extend(("        };", "        parsed.valid().then_some(parsed)" if checks else "        Some(parsed)",
                      "    }"))
        if checks:
            lines.extend(("", "    fn valid(&self) -> bool {", "        " + checks[0]))
            lines.extend("            && " + check for check in checks[1:])
            lines.append("    }")
    else:
        lines.extend(("    pub(crate) fn read_value(value: &serde_json::Value) -> Self {",
                      "        let defaults = Self::default();", "        Self {"))
        for field, key, _, kind, _ in fields:
            method = "as_bool" if kind == "bool" else "as_i64"
            lines.append(f'            {field}: value.get("{key}").and_then(serde_json::Value::{method})'
                         f'.unwrap_or(defaults.{field}),')
        lines.extend(("        }", "    }"))
    lines.append("}")
    return lines


def json_group_fields(chosen, policy):
    """Reuse only already selected literal primary defaults and their exact reviewed bounds."""
    groups = json_group_specs(policy)
    rules = legacy_json_rules(policy)
    result = []
    for group in groups:
        if "mode" in group:
            result.append((group, json_extended_fields(chosen, policy, group)))
            continue
        fields = []
        for source in group["fields"]:
            evidence, declared = chosen.get(source), rules.get(source, [])
            if (not evidence or evidence.get("group") is not None or evidence.get("startup")
                    or evidence.get("template_only") or len(declared) != 1
                    or evidence.get("keys") != [source] or len(evidence.get("defaults", ())) != 1
                    or not isinstance(declared[0], list) or not declared[0]):
                raise ValueError(f"{source}: JSON group needs an existing exact legacy scalar")
            kind, *bounds = declared[0]
            if not isinstance(kind, str) or evidence.get("types") != [kind]:
                raise ValueError(f"{source}: JSON group scalar type changed")
            value, = evidence["defaults"]
            if not ((kind == "bool" and type(value) is bool and not bounds)
                    or (kind in LIMITS and type(value) is int and len(bounds) == 2
                        and all(type(n) is int for n in bounds)
                        and 0 <= bounds[0] <= value <= bounds[1] <= LIMITS[kind])):
                raise ValueError(f"{source}: JSON group needs a reviewed boolean or bounded unsigned scalar")
            name = rust_setting(source).lower()
            # Do not invent a native alias: serde camelCase must recover the selected key.
            first, *rest = name.split("_")
            if first + "".join(part.capitalize() for part in rest) != source:
                raise ValueError(f"{source}: ambiguous JSON field spelling")
            if name in {"as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
                        "extern", "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match",
                        "mod", "move", "mut", "pub", "ref", "return", "self", "static", "struct", "super",
                        "trait", "true", "type", "unsafe", "use", "where", "while", "yield", "abstract",
                        "become", "box", "do", "final", "macro", "override", "priv", "try", "typeof",
                        "unsized", "virtual", "union"}:
                raise ValueError(f"{source}: reserved JSON field spelling")
            fields.append((name, rust_setting(source), kind, bounds))
        result.append((group, fields))
    return result


def json_group_module(chosen, policy):
    lines = []
    for group, fields in json_group_fields(chosen, policy):
        if "mode" in group:
            lines.extend(json_extended_module(group, fields))
            continue
        name = "Json" + group["name"]
        traits = "Clone, Copy, serde::Deserialize" if group["copy"] else "serde::Deserialize"
        deny = ", deny_unknown_fields" if group["deny_unknown"] else ""
        lines.extend(("", f"#[derive({traits})]", f'#[serde(default, rename_all = "camelCase"{deny})]',
                      f"pub(crate) struct {name} {{"))
        lines.extend(f"    pub(crate) {field}: {kind}," for field, _, kind, _ in fields)
        lines.extend(("}", "", "#[rustfmt::skip]", f"impl Default for {name} {{",
                      "    fn default() -> Self {", "        Self {"))
        lines.extend(f"            {field}: {constant}," for field, constant, _, _ in fields)
        lines.extend(("        }", "    }", "}"))
        checks = [f"({bounds[0]}..={bounds[1]}).contains(&self.{field})"
                  for field, _, _, bounds in fields if bounds]
        if checks:
            lines.extend(("", "#[rustfmt::skip]", f"impl {name} {{",
                          "    pub(crate) fn valid(&self) -> bool {", "        " + checks[0]))
            lines.extend("            && " + check for check in checks[1:])
            lines.extend(("    }", "}"))
    return lines


def render_locked_json_groups(old, before, after):
    """Render pure native bindings of already locked literals; never extract or infer values."""
    prior, current = check_json_group_extension(before, after)
    if (not isinstance(old, bytes) or not old.startswith(
            b"// Generated by scripts/port_settings.py from reviewed release defaults.\n")
            or not old.endswith(b"\n")):
        raise ValueError("expected the exact locked generated settings module")
    text = old.decode("utf-8")
    chosen = {}
    primitive = r"(?:bool|u8|u16|u32|u64|usize)"
    literal = r"(?:true|false|0|[1-9][0-9]{0,19})"

    def value(kind, raw):
        if (kind == "bool") != (raw in ("true", "false")):
            raise ValueError("invalid locked JSON literal type")
        return raw == "true" if kind == "bool" else int(raw)

    for group in current:
        for field in group["fields"]:
            source = field if isinstance(field, str) else field["source"]
            parameter = None if isinstance(field, str) else field.get("parameter")
            constant = rust_setting(source)
            lines = re.findall(rf"(?m)^pub\(crate\) const {constant}\b[^\r\n]*$", text)
            if len(lines) != 1:
                raise ValueError(f"{source}: missing or ambiguous locked scalar constant")
            if parameter is None:
                match = re.fullmatch(rf"pub\(crate\) const {constant}: ({primitive}) = ({literal});", lines[0])
                if match is None:
                    raise ValueError(f"{source}: expected an exact previously generated scalar literal")
                kind, raw = match.groups()
                evidence = dict(group=None, keys=[source], types=[kind], defaults=[value(kind, raw)])
            else:
                child, parameters = json_forwarded_profile(after, source)
                match = re.fullmatch(
                    rf"pub\(crate\) const {constant}: \(({primitive}(?:, {primitive})+)\) = "
                    rf"\(({literal}(?:, {literal})+)\);", lines[0])
                if match is None:
                    raise ValueError(f"{source}: expected an exact previously generated tuple literal")
                kinds, values = (part.split(", ") for part in match.groups())
                keys = [p[0] for p in parameters]
                if len(kinds) != len(values) or kinds != [p[1] for p in parameters]:
                    raise ValueError(f"{source}: locked tuple arity or type changed")
                evidence = dict(group=child, keys=keys, types=kinds,
                                defaults=[value(kind, raw) for kind, raw in zip(kinds, values, strict=True)])
            if chosen.setdefault(source, evidence) != evidence:
                raise ValueError(f"{source}: inconsistent retained JSON binding evidence")
    # This revalidates exact prior/current native key, declared type and reviewed bounds
    # using the same renderer as normal original-release generation.
    suffix = ("\n".join(json_group_module(chosen, after)) + "\n").encode()
    base = old
    if prior:
        previous = ("\n".join(json_group_module(chosen, before)) + "\n").encode()
        if not old.endswith(previous):
            raise ValueError("locked previous JSON settings group bytes do not reproduce")
        base = old[:-len(previous)]
    result = base + suffix
    if not result.startswith(old) or result == old:
        raise ValueError("JSON setting rendering must preserve the exact old output prefix")
    return result


def startup_fields(chosen, bindings):
    """Validate field names, scalar conversions and finite tier-array order."""
    reserved = set("as async await become box break const continue crate do dyn else enum extern false final fn "
                   "for gen if impl in let loop macro match mod move mut override priv pub ref return self "
                   "static struct super trait true try type typeof union unsafe unsized use virtual where "
                   "while yield".split())
    if not isinstance(bindings, dict) or not 1 <= len(bindings) <= 256:
        raise ValueError("expected a bounded nonempty startup binding map")
    selected, seen = {}, set()
    for name, row in bindings.items():
        if (not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", name) or name in reserved
                or not isinstance(row, dict) or not {"type", "source"} <= row.keys()
                or row.keys() - {"type", "source", "optional"}
                or type(row.get("optional", False)) is not bool):
            raise ValueError(f"invalid native startup field {name}")
        sources = row["source"]
        scalar = isinstance(sources, str)
        if scalar:
            sources = [sources]
        if (not isinstance(sources, list) or not 1 <= len(sources) <= 16
                or any(not isinstance(s, str) for s in sources)
                or len(set(sources)) != len(sources) or seen.intersection(sources)):
            raise ValueError(f"{name}: expected unique, ordered startup settings")
        native = row["type"]
        if not isinstance(native, str):
            raise ValueError(f"{name}: expected a native numeric or boolean type")
        kinds = set()
        for source in sources:
            if (not (evidence := chosen.get(source)) or evidence.get("startup_reader") != "toml"
                    or evidence.get("template_only")):
                raise ValueError(f"{name}: not a selected TOML startup scalar: {source}")
            kind, = evidence["types"]
            kinds.add(kind)
            low, high = evidence.get("bounds", (0, 0))
            if not (kind == native or (kind, native) in {("i32", "i64"), ("f64", "i32")}
                    or (kind == "i32" and native in ("u16", "u32", "usize") and 0 <= low <= high <= LIMITS[native])
                    or (kind, native) == ("f64", "f32") and 0 <= low
                    and evidence["defaults"][0] <= 3.4028234663852886e38):
                raise ValueError(f"{name}: unreviewed conversion from {kind} to {native}")
        if len(kinds) != 1:
            raise ValueError(f"{name}: interleaved release scalar types")
        seen.update(sources)
        selected[name] = (sources, next(iter(kinds)), native, scalar, row.get("optional", False))
    return selected


def binding_module(chosen, bindings):
    fields = startup_fields(chosen, bindings)
    lines = ["", "#[derive(Clone, Copy, Debug, PartialEq)]", "pub(crate) struct StartupSettings {"]
    for name, (sources, _, native, scalar, optional) in fields.items():
        if optional:
            lines.append("    #[allow(dead_code)] // Optional release integration.")
        ty = native if scalar else f"[{native}; {len(sources)}]"
        lines.append(f"    pub(crate) {name}: {ty},")
    lines.extend(["}", "", "#[rustfmt::skip]", "impl StartupSettings {",
                  "    pub(crate) const DEFAULT: Self = Self {"])
    for is_default in (True, False):
        indent = "        " if is_default else "            "
        for name, (sources, kind, native, scalar, _) in fields.items():
            values = []
            for source in sources:
                value = rust_setting(source) + (".default" if is_default else ".or_default(root)")
                if (kind, native) == ("f64", "f32") and not is_default:
                    value += ".min(f64::from(f32::MAX))"
                if kind != native:
                    value += f" as {native}"
                values.append(value)
            if scalar:
                lines.append(f"{indent}{name}: {values[0]},")
            else:
                lines.extend([f"{indent}{name}: [", *(f"{indent}    {value}," for value in values), f"{indent}],"])
        if is_default:
            lines.extend(["    };", "", "    pub(crate) fn read(root: &toml::Table) -> Self {", "        Self {"])
    return [*lines, "        }", "    }", "}"]


def startup_toml(chosen):
    """Emit installed TOML from the same checked paths and defaults as runtime."""
    values = {}
    for row in chosen.values():
        if row.get("startup_reader") != "toml":
            continue
        path = tuple(row["config_path"])
        value, = row["defaults"]
        if (not 1 <= len(path) <= 9 or any(not isinstance(p, str) or not p or not p.isprintable() or len(p) > 128
                                            for p in path)
                or path in values or type(value) not in (bool, int, float)
                or type(value) is float and not math.isfinite(value)):
            raise ValueError("invalid or ambiguous startup TOML value")
        values[path] = value
    if not values or any(path[:n] in values for path in values for n in range(1, len(path))):
        raise ValueError("startup TOML requires disjoint scalar and table paths")

    def toml_key(key):
        return key if re.fullmatch(r"[A-Za-z0-9_-]+", key) else json.dumps(key, ensure_ascii=False)

    lines = ["# Generated from the release startup configuration. Restart after editing."]
    current = ()
    for path, value in sorted(values.items(), key=lambda entry: (entry[0][:-1], entry[0][-1])):
        if path[:-1] != current:
            current = path[:-1]
            lines.extend(["", "[" + ".".join(map(toml_key, current)) + "]"])
        lines.append(f"{toml_key(path[-1])} = {json.dumps(value)}")
    return "\n".join(lines) + "\n"


def module(chosen, *, startup_bindings=None, startup_template=False, json_policy=None):
    if not startup_template and any(row.get("template_only") for row in chosen.values()):
        raise ValueError("template-only scalars require a startup template")
    lines = ["// Generated by scripts/port_settings.py from reviewed release defaults."]
    if any(row.get("startup_reader") for row in chosen.values()):
        lines.extend(("", "pub(crate) use moddedmc_startup_settings::StartupScalar;", ""))
    elif any(row.get("startup") for row in chosen.values()):
        lines.extend((
            "",
            "#[derive(Clone, Copy)]",
            "pub(crate) struct StartupScalar<T> {",
            "    pub(crate) section: &'static [&'static str],",
            "    pub(crate) key: &'static str,",
            "    pub(crate) default: T,",
            "    pub(crate) bounds: Option<(T, T)>,",
            "}",
            "",
        ))
    names = {"STARTUP_DEFAULTS_TOML"} if startup_template else set()
    previous = None
    for field, row in sorted(chosen.items(), key=lambda pair: (pair[1]["group"] or "", pair[0])):
        if row.get("template_only"):
            continue
        name = rust_setting(field)
        emitted = {name, name + "_MIN", name + "_MAX"} if "bounds" in row and not row.get("startup") else {name}
        if not re.fullmatch(r"[A-Z][A-Z0-9_]*", name) or emitted & names:
            raise ValueError(f"invalid or ambiguous settings identifier {field}")
        names.update(emitted)
        values = [str(v).lower() for v in row["defaults"]]
        if row["group"]:
            if previous != row["group"]:
                previous = row["group"]
                lines.extend(["", "// " + ", ".join(row["keys"])])
        if "&[&str]" in row["types"]:
            lines.append(provider.render_lists(name, row))
            continue
        if len(values) > 1:
            kind, title = "(" + ", ".join(row["types"]) + ")", "(" + ", ".join(values) + ")"
        else:
            kind, title = row["types"][0], values[0]
        if row.get("startup"):
            *section, leaf = row["config_path"]
            limits = "None"
            if "bounds" in row:
                low, high = row["bounds"]
                limits = f"Some(({low}, {high}))"
            lines.extend((
                f"pub(crate) const {name}: StartupScalar<{kind}> = StartupScalar {{",
                f"    section: &{json.dumps(section)},",
                f"    key: {json.dumps(leaf)},",
                f"    default: {title},",
                f"    bounds: {limits},",
                "};",
            ))
            continue
        lines.append(f"pub(crate) const {name}: {kind} = {title};")
        if "bounds" in row:
            low, high = row["bounds"]
            lines.extend((f"pub(crate) const {name}_MIN: {kind} = {low};",
                          f"pub(crate) const {name}_MAX: {kind} = {high};"))
    if startup_bindings is not None:
        lines.extend(binding_module(chosen, startup_bindings))
    if startup_template:
        template = startup_toml(chosen)
        marks = "#"
        while '"' + marks in template:
            marks += "#"
        lines.extend(["", f'pub(crate) const STARTUP_DEFAULTS_TOML: &str = r{marks}"{template}"{marks};'])
    if json_policy is not None:
        lines.extend(json_group_module(chosen, json_policy))
    return ("\n".join(lines) + "\n").encode()


def module_for_policy(chosen, policy):
    return module(chosen, startup_bindings=policy.get("startup_bindings"),
                  startup_template=policy.get("startup_template", False),
                  json_policy=policy if "json_groups" in policy else None)


def drafts(report, policy=None):
    """Propose independent settings policies. Only reviewed rules can select a module."""
    import port_config_fields

    selected = set()
    if policy:
        for section in policy.get("sections", [policy]):
            for source in ("startup_scalars", "static_specs", "ranged_static_specs", "literals",
                           "catnip_bools", "values", "initializers", "reviewed_leaves"):
                selected.update((section["owner"], name) for name in section.get(source, {}))
            for owner, fields in section.get("additional_values", {}).items():
                selected.update((owner, name) for name in fields)
            for group in section.get("provider", {}).get("groups", {}).values():
                selected.update((section["owner"], name) for name in group["fields"])

    suggestions, review, count = {}, {}, 0
    for owner, row in sorted(report["owners"].items()):
        # Preserve exact-key scalar drafts and their existing collision checks.
        if row.get("aliases"):
            row = dict(row, values=row["values"] | row["aliases"])
        pending = {name: reason if isinstance(reason, str) else reason["reason"].removeprefix(f"{name}: ")
                   for name, reason in row["review"].items() if (owner, name) not in selected}
        if row.get("startup_review"):
            pending["<startup>"] = row["startup_review"]
        if row.get("versioned_owner"):
            pending["<owner>"] = f"{owner}: review versioned settings owner"
            review[owner] = pending
            continue
        keys = Counter(value["key"] for source in ("values", "initializers")
                       for value in row.get(source, {}).values())
        rules, seen = {}, set()
        for source in ("startup_scalars", "literals", "catnip_bools", "values", "initializers"):
            for name, value in sorted(row.get(source, {}).items()):
                if (owner, name) in selected or name in seen:
                    continue
                seen.add(name)
                if source == "catnip_bools":
                    rule = value[0]
                elif source == "literals":
                    if "auto_config" in row:
                        native = port_config_fields.AUTO_TYPES.get(value["descriptor"])
                        if not native:
                            pending[name] = "unsupported AutoConfig primitive"
                            continue
                        rule = [native]
                    elif value["descriptor"] == "Z":
                        rule = ["bool"]
                    else:
                        pending[name] = "annotated integer needs reviewed consumer bounds"
                        continue
                else:
                    startup = source == "startup_scalars"
                    kind = type(value["operand"])
                    if kind not in (bool, int, float):
                        pending[name] = "unsupported scalar type"
                        continue
                    if not startup and keys[value["key"]] != 1:
                        pending[name] = "repeated key without a verified startup path"
                        continue
                    if kind is int and not startup and (not value["bounds"] or value["bounds"][0] < 0):
                        pending[name] = "integer needs nonnegative bounds or an exact startup path"
                        continue
                    native = {bool: "bool", float: "f64", int: "i32" if startup else "u32"}[kind]
                    rule = [native, *value["bounds"]]
                    if startup:
                        rule = dict(path=value["path"], rule=rule)
                    elif kind is float or value["key"] != name:
                        rule = dict(key=value["key"], rule=rule)
                rules.setdefault(source, {})[name] = rule
                pending.pop(name, None)
        if rules:
            if "auto_config" in row:
                rules["auto_config"] = row["auto_config"]
            # Catnip boolean keys are a separate selection from path-proven scalars.
            if "catnip_bools" in rules and len(rules) > 1:
                boolean = dict(owner=owner, catnip_bools=rules.pop("catnip_bools"))
                draft = dict(sections=[dict(owner=owner, **rules), boolean])
            else:
                draft = dict(owner=owner, **rules)
            try:
                chosen = select(report, draft)
                module(chosen)
            except ValueError as error:
                pending["<draft>"] = str(error)
            else:
                suggestions[owner] = draft
                count += len(chosen)
        if pending:
            review[owner] = pending
    return dict(fields=count, suggestions=suggestions, review=review)


class _SurveyVisitor:
    __slots__ = ("visit", "visit_selector", "sources", "refusal")

    def __init__(self, visit, sources):
        self.visit = visit
        self.visit_selector = None if visit is None else type(visit).__dict__.get("wants_release_member")
        self.sources = sources
        self.refusal = None

    def wants_release_member(self, kind, name):
        return (kind == "class"
                or (self.visit is not None
                    and (self.visit_selector is None or self.visit_selector(self.visit, kind, name))))

    def __call__(self, kind, name, raw):
        if self.visit is not None and (self.visit_selector is None or self.visit_selector(self.visit, kind, name)):
            self.visit(kind, name, raw)
        if kind == "class" and self.refusal is None:
            try:
                self.sources(kind, name, raw)
            except ValueError as error:
                self.refusal = str(error)


def survey_from(release, sources, refusal=None):
    """Finish settings draft discovery from an already-visited release."""
    if refusal is None:
        if not (sources.reg.classes or sources.annotated.classes):
            return {}
        try:
            return drafts(analyze(release, sources))
        except (OSError, ValueError, zipfile.BadZipFile) as error:
            refusal = str(error)
    return dict(fields=0, suggestions={}, review={"<release>": refusal})


def survey(jar, visit):
    """Collect draft inputs during the hook pass. A settings refusal must not discard unrelated hooks."""
    sources = SettingsSources()
    both = _SurveyVisitor(visit, sources)
    release = Release.visit_members(jar, both)
    return release, survey_from(release, sources, both.refusal)


def toml_draft(report, draft):
    """Bind each exact scalar to its own same-type field when the port opts into TOML."""
    sections = draft.get("sections", [draft])
    scalars = next((s["startup_scalars"] for s in sections if "startup_scalars" in s), None)
    if not scalars:
        raise ValueError("no verified startup paths for a TOML reader")
    rules = [dict(s, startup_reader="toml") if "startup_scalars" in s else s for s in sections]
    bindings = {rust_setting(name).lower(): dict(type=entry["rule"][0], source=name)
                for name, entry in scalars.items()}
    policy = dict(rules[0] if len(rules) == 1 else dict(sections=rules),
                  startup_template=True, startup_bindings=bindings)
    chosen = select(report, policy)
    if len({chosen[name]["spec"] for name in scalars}) != 1:
        raise ValueError("separate startup specs need independent TOML readers")
    module(chosen, startup_bindings=bindings, startup_template=True)
    return policy


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    destination = parser.add_mutually_exclusive_group()
    destination.add_argument("--port", type=Path, help="select using settings-rules.json")
    destination.add_argument("--draft", nargs="?", const="", metavar="OWNER",
                             help="show scalar drafts and refusals, or print one owner's proposed rules")
    parser.add_argument("--toml", action="store_true",
                        help="include a TOML template and typed bindings with --draft OWNER")
    destination.add_argument("--source-facades", action="store_true",
                             help="include literal cross-loader arguments in read-only inspection")
    parser.add_argument("--provider", type=Path, help="verify and capture an exact library settings release")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="create a new reviewed module")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--scenario", type=Path, help="create a block settings and restart check")
    args = parser.parse_args(argv)
    if (args.write or args.check or args.scenario or args.provider) and not args.port:
        parser.error("expected --port")
    if args.toml and not args.draft:
        parser.error("--toml requires --draft OWNER")
    try:
        report = scan(args.jar, source_facades=args.source_facades)
        if args.draft is not None:
            result = dict(sha256=report["sha256"], **drafts(report))
            if args.draft:
                if args.draft not in result["suggestions"]:
                    raise ValueError(f"{args.draft}: no scalar draft available, inspect --draft for refusals")
                if args.draft in result["review"]:
                    print("This owner has unresolved settings. Inspect --draft for details.", file=sys.stderr)
                result = result["suggestions"][args.draft]
                if args.toml:
                    result = toml_draft(report, result)
            print(json.dumps(result, indent=2, sort_keys=True))
            return 0
        if not args.port:
            del report["blockstates"]
            print(json.dumps(report, indent=2, sort_keys=True))
            return 0
        rules = safe_path(args.port / "settings-rules.json")
        policy = decode(rules.read_bytes(), rules)[0]
        outputs = {}
        proof = None
        if args.provider:
            if not isinstance(policy, dict) or "provider" not in policy or not isinstance(policy.get("owner"), str):
                raise ValueError("expected a reviewed provider policy and owner")
            owner = report["owners"].get(policy["owner"])
            if not owner:
                raise ValueError("missing provider settings owner")
            proof = provider.capture(args.provider, owner, policy["provider"])
            outputs[args.port / provider.RECEIPT] = provider.encode(proof)
        elif isinstance(policy, dict) and "provider" in policy:
            proof = provider.load(args.port)
        chosen = select(report, policy, proof=proof)
        outputs[args.port / OUTPUT] = module_for_policy(chosen, policy)
        changes = changed_files(outputs, {}, args.write)
        if args.write:
            write_files(changes)
        if args.scenario:
            from port_probe import package_name
            if changes or args.scenario.suffix != ".txt" or safe_path(args.scenario).exists():
                raise ValueError("expected a matching module and new .txt scenario")
            write_files({args.scenario: port_settings_probe.scenario(chosen, package_name(args.port))})
        print(f"{len(chosen)} fields, {sum(len(s['defaults']) for s in chosen.values())} defaults, "
              f"{len(changes)} files changed.")
        return int(args.check and bool(changes))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
