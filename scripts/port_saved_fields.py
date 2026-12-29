"""Read and render reviewed saved block fields from exact classfile evidence."""

import json
import re
import zipfile

from port_classfile import (
    control_edges as _saved_control,
    control_predecessors,
    control_reachable,
    linear_predecessors,
    method_parameters,
    owned_control_scope as _saved_scope,
    parameter_slots,
)
from port_jar import MAX_MEMBER, Release, decode


_COMPOUND = "net/minecraft/nbt/CompoundTag"
_SAVED = {
    "Z": ("bool", "Byte", "false", {"getBoolean"}, {"putBoolean"}),
    "I": ("i32", "Int", "0", {"getInt", "m_128451_"}, {"putInt", "m_128405_"}),
    "J": ("i64", "Long", "0", {"getLong"}, {"putLong"}),
    "F": ("f32", "Float", "0.0", {"getFloat"}, {"putFloat"}),
}
_JAVA_NAME = r"[A-Za-z_$][A-Za-z0-9_$]*"
_NATIVE_FIELD = r"[a-z][a-z0-9_]*"
_RUST_WORDS = set(("as break const continue crate else enum extern false fn for if impl in let loop match "
                   "mod move mut pub ref return self static struct super trait true type unsafe use where while "
                   "async await dyn abstract become box do final gen macro override priv try typeof unsized "
                   "virtual yield").split())
_SAVED_KEYS = {"access", "missing", "name", "setter", "expose_key", "optional_read"}


def _saved_method(code):
    if code[:1] != [("INSTANCE",)] or not 1 < len(code) <= 4096:
        raise ValueError("missing bounded instance saved-field method")
    body = code[1:]
    if any(op[:2] in {("STORE", "0"), ("STORE", "1"), ("INC", "0"), ("INC", "1")} for op in body):
        raise ValueError("saved-field receiver or CompoundTag is reassigned")
    edges = _saved_control(body)
    return body, edges, control_predecessors(edges)


def _saved_pairs(code, owner, fields, guard, *, write):
    body, edges, predecessors = _saved_method(code)
    pairs = {}
    for pc in range(len(body) - 4):
        a, b, c, d, e = body[pc:pc + 5]
        if write:
            tag, literal, receiver, cell, call = a, b, c, d, e
        else:
            receiver, tag, literal, call, cell = a, b, c, d, e
        if (tag != ("LOAD", "1") or receiver != ("LOAD", "0") or len(cell) != 4
                or cell[:2] != ("GETFIELD" if write else "PUTFIELD", owner)
                or cell[2] not in fields or cell[3] not in _SAVED
                or len(literal) != 2 or literal[0] != "STRING"
                or not re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", literal[1])):
            continue
        field, kind = cell[2:]
        key = literal[1]
        _, _, _, getters, setters = _SAVED[kind]
        descriptor = f"(Ljava/lang/String;{kind})V" if write else f"(Ljava/lang/String;){kind}"
        if (len(call) != 4 or call[:2] != ("INVOKEVIRTUAL", _COMPOUND)
                or call[2] not in (setters if write else getters) or call[3] != descriptor
                or sum(op == literal for op in body) != 1
                or (not write and sum(op == cell for op in body) != 1)
                or not linear_predecessors(predecessors, pc, pc + 5)
                or not _saved_scope(body, edges, pc, owner, guard)):
            raise ValueError(f"unproved saved-field operand or scope: {field}")
        if field in pairs:
            raise ValueError(f"ambiguous saved field: {field}")
        pairs[field] = (key, kind)
    return pairs


def scalar_codec(methods, owner, policy):
    """One unconditionally loaded and stored native scalar; not an inferred capacity or payment."""
    kind = policy["scalar_codec"]
    rule, = policy["fields"].values()
    wire = "Int" if kind == "I" else "Long"
    match_pair = []
    for direction in ("read", "write"):
        name, desc = policy[direction]
        code = methods.get((owner, name, desc), [])
        write = direction == "write"
        if not code or code[0] not in {("INSTANCE",), ("STATIC",)} or len(code) > 96:
            raise ValueError("expected a small straight-line scalar codec")
        ops = code[1:]
        if (not ops or ops[-1] not in {("RETURN",), ("ARETURN",)} or any(op[0].startswith(("IF", "GOTO", "JSR"))
                or op[0].endswith(("SWITCH", "RETURN")) or op[0] in {"?", "RET", "ATHROW"} for op in ops[:-1])):
            raise ValueError("conditional, unknown or redirected scalar IO")
        args = method_parameters(desc)
        if args is None:
            raise ValueError("invalid scalar method descriptor")
        slots = parameter_slots(args, int(code[0] == ("INSTANCE",)))
        tags = {f"L{_COMPOUND};", "Lnet/minecraft/world/level/storage/Value" + ("Output;" if write else "Input;")}
        indices = [i for i, typ in enumerate(args) if typ in tags]
        if len(indices) != 1:
            raise ValueError("expected one named tag parameter")
        i, = indices
        tag = args[i][1:-1]
        slot = slots[i]
        if any(op[0] in {"STORE", "INC"} for op in ops):
            raise ValueError("scalar codec reassigns an input or local")
        if ops[-1] == ("ARETURN",) and (not write or len(ops) < 2 or ops[-2] != ("LOAD", str(slot))):
            raise ValueError("writer does not return its original tag")
        operation = ("put" if write else "get") + wire
        opcode = "INVOKEVIRTUAL" if tag == _COMPOUND else "INVOKEINTERFACE"
        result = kind if tag == _COMPOUND else "Ljava/util/Optional;"
        if not write and rule.get("optional_read") and tag == _COMPOUND:
            raise ValueError("optional saved scalar requires the released optional input")
        target = (opcode, tag, operation, f"(Ljava/lang/String;{kind})V" if write else f"(Ljava/lang/String;){result}")
        if ops.count(target) != 1:
            raise ValueError("missing or ambiguous typed scalar operation")
        pc = ops.index(target)
        keys = [(i, op[1]) for i, op in enumerate(ops[:pc]) if i and len(op) == 2 and op[0] == "STRING"
                and ops[i-1] == ("LOAD", str(slot)) and re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", op[1])]
        if len(keys) != 1 or ops.count(("STRING", keys[0][1])) != 1:
            raise ValueError("literal key not anchored to the selected tag")
        index, key = keys[0]
        # Exact argument, direct field, or a stored object's typed getter.
        value = ops[index+1:pc]
        arg_slots = {str(slot): typ for slot, typ in zip(slots, args, strict=True)}
        rest = ops[pc+1:]
        if write:
            if not (index == 1 and 1 <= len(value) <= 3 and value[0][0] == "LOAD"
                    and (len(value) != 1 or arg_slots.get(value[0][1]) == kind)
                    and (len(value) == 1 or value[0] == ("LOAD", "0") and value[1][:2] == ("GETFIELD", owner))
                    and (len(value) != 2 or value[1][-1] == kind)
                    and (len(value) != 3 or value[2][0] in {"INVOKEVIRTUAL", "INVOKEINTERFACE"}
                         and value[1][-1] == f"L{value[2][1]};" and value[2][-1] == f"(){kind}")):
                raise ValueError("unsupported scalar writer operand")
        elif value or pc + 1 >= len(ops):
            raise ValueError("invalid scalar read value")
        elif result == kind:
            sink = ops[pc+1]
            receiver = ops[:index-1]
            anchored = receiver == [("LOAD", "0")] and len(sink) == 4 and sink[1] == owner
            if (len(receiver) == 2 and receiver[0] == ("LOAD", "0") and receiver[1][:2] == ("GETFIELD", owner)
                    and len(sink) == 4 and receiver[1][3] == f"L{sink[1]};"):
                anchored = True
            if not anchored or sink[0] not in {"INVOKEVIRTUAL", "INVOKEINTERFACE"} or not sink[3].startswith(f"({kind})"):
                raise ValueError("scalar is not passed directly to a typed setter")
            returned = sink[3].split(")")[1]
            pop = [] if returned == "V" else [("POP2",)] if returned in ("J", "D") else [("POP",)]
            if rest[1:1+len(pop)] != pop:
                raise ValueError("scalar setter result is transformed")
            rest = rest[1+len(pop):]
        elif not (index == 1 and pc + 3 < len(ops) and ops[pc+1][0] == "LOAD" and ops[pc+2][:2] == ("LAMBDA", "accept")
                  and len(ops[pc+2]) == 7 and ops[pc+2][3:5] == ("STATIC", owner) and ops[pc+3] == ("INVOKEVIRTUAL", "java/util/Optional",
                        "ifPresent", "(Ljava/util/function/Consumer;)V")):
            raise ValueError("optional scalar is not consumed by the owner's callback")
        else:
            callback = ops[pc+2]
            body = methods.get((owner, *callback[5:]), [])
            box = "Integer" if kind == "I" else "Long"
            unbox = ("INVOKEVIRTUAL", "java/lang/" + box, "intValue" if kind == "I" else "longValue", f"(){kind}")
            signature = re.fullmatch(rf"\(L([\w$/]+);Ljava/lang/{box};\)V", callback[6])
            tail = body[4:]
            # Optional snapshots may pass an enum indicating execution; never
            # turn a filter, transformed number or other receiver into a plain read.
            token = tail[0][-1] if tail and tail[0][0] == "GETSTATIC" else ""
            action = policy.get("scalar_action")
            if (bool(token) != bool(action) or token and tail[0] != ("GETSTATIC", *action, f"L{action[0]};")):
                raise ValueError("optional callback does not use the reviewed execution action")
            if token:
                tail = tail[1:]
            call = tail[0] if tail else ()
            suffix = tail[1:]
            if (not signature or arg_slots.get(ops[pc+1][1]) != f"L{signature[1]};" or body[:4] != [("STATIC",), ("LOAD", "0"), ("LOAD", "1"), unbox]
                    or len(call) != 4 or call[0] not in {"INVOKEVIRTUAL", "INVOKEINTERFACE"}
                    or call[1] != signature[1] or not call[3].startswith(f"({kind}{token})")
                    or suffix != ([("RETURN",)] if call[3].endswith(")V") else
                                  [("POP2",), ("RETURN",)] if call[3].endswith((")J", ")D")) else
                                  [("POP",), ("RETURN",)])):
                raise ValueError("optional scalar callback does not forward the original typed value")
            rest = ops[pc+4:]
        # Do not ignore extra stores, post-load mutations or forwarded arbitrary
        # helpers. Create kinetic codecs may finish by passing unchanged original
        # arguments to the corresponding superclass save/load method.
        final = [("LOAD", str(slot)), ("ARETURN",)] if ops[-1] == ("ARETURN",) else [("RETURN",)]
        if rest != final:
            loads = [("LOAD", "0"), *(("LOAD", idx) for idx in arg_slots)]
            parent = rest[len(loads)] if len(rest) > len(loads) else ()
            if (code[0] != ("INSTANCE",) or rest[:len(loads)] != loads or len(parent) != 4
                    or parent[0] != "INVOKESPECIAL" or parent[1] == owner or parent[2:] != (name, desc)
                    or rest[len(loads)+1:] != final or final != [("RETURN",)]):
                raise ValueError("unexpected work after scalar IO")
        match_pair.append(key)
    if match_pair[0] != match_pair[1]:
        raise ValueError("stored and loaded scalar keys disagree")
    return {rule["name"]: dict(key=match_pair[0], kind=kind, missing=rule["missing"], take=False,
                               setter=rule.get("setter", False), **({"expose_key": True} if rule.get("expose_key") else {}),
                               **({"optional_read": True} if rule.get("optional_read") else {}))}


_VALUE_INPUT = "net/minecraft/world/level/storage/ValueInput"
_VALUE_OUTPUT = "net/minecraft/world/level/storage/ValueOutput"
_VALUE_TYPES = {"Z": "Boolean", "I": "Int"}


def _value_policy(policy):
    """Direct ValueInput defaults: release evidence and native representation are separate."""
    required = {"owner", "read", "write", "map", "fields", "value_defaults"}
    if (not required <= policy.keys() or policy.keys() - required - {"child", "peer_class"}
            or policy["value_defaults"] is not True
            or not isinstance(policy["owner"], str)
            or not re.fullmatch(rf"{_JAVA_NAME}(/{_JAVA_NAME})+", policy["owner"])
            or policy["map"] not in ("HashMap", "BTreeMap")
            or not isinstance(policy["fields"], dict) or not 1 <= len(policy["fields"]) <= 32):
        raise ValueError("invalid direct value-default policy")
    if "child" in policy and (not isinstance(policy["child"], str)
                              or not re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", policy["child"])):
        raise ValueError("invalid direct value-default child key")
    if "peer_class" in policy:
        peer = policy["peer_class"]
        if ("child" not in policy or not isinstance(peer, dict) or peer.keys() != {"owner", "sha256"}
                or not isinstance(peer["owner"], str) or not re.fullmatch(rf"{_JAVA_NAME}(/{_JAVA_NAME})+", peer["owner"])
                or peer["owner"] == policy["owner"] or not isinstance(peer["sha256"], str)
                or not re.fullmatch(r"[0-9a-f]{64}", peer["sha256"])):
            raise ValueError("invalid direct value-default reviewed peer class")
    for direction, tag in (("read", _VALUE_INPUT), ("write", _VALUE_OUTPUT)):
        ref = policy[direction]
        if (not isinstance(ref, list) or len(ref) != 2 or not isinstance(ref[0], str)
                or not re.fullmatch(_JAVA_NAME, ref[0]) or ref[1] != f"(L{tag};)V"):
            raise ValueError(f"invalid direct value-default {direction} signature")
    if policy["read"][0] == policy["write"][0]:
        raise ValueError("direct value-default reader and writer must differ")
    names = set()
    for java, rule in policy["fields"].items():
        if (not isinstance(java, str) or not re.fullmatch(_JAVA_NAME, java)
                or not isinstance(rule, dict)
                or not {"name", "native_read", "native_write"} <= rule.keys()
                or rule.keys() - {"name", "native_read", "native_write", "boolean", "expected_default", "expected_key"}
                or not isinstance(rule["name"], str) or not re.fullmatch(_NATIVE_FIELD, rule["name"])
                or rule["name"] in names | _RUST_WORDS or "child" in policy and rule["name"] == "child"
                or rule["native_read"] not in ("default", "reject", "required", "none")
                or rule["native_write"] not in ("explicit", "omit_default", "none")
                or rule["native_read"] == rule["native_write"] == "none"
                or "boolean" in rule and rule["boolean"] != "nonzero"
                or "expected_default" in rule and type(rule["expected_default"]) not in (bool, int)
                or "expected_key" in rule and (not isinstance(rule["expected_key"], str)
                                               or not re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", rule["expected_key"]))):
            raise ValueError(f"invalid direct value-default binding: {java}")
        names.add(rule["name"])
    return policy["owner"], policy["fields"], None


def _value_method(code):
    body, edges, predecessors = _saved_method(code)
    # A literal pair is not a whole-codec translation. Restrict its containing
    # method to bounded, forward, explicit flow with a normal completion.
    if (any("?" in op or any(target <= pc for target in edges[pc])
            for pc, op in enumerate(body))
            or not any(body[pc] == ("RETURN",) for pc in control_reachable(edges, 0))):
        raise ValueError("opaque or non-forward direct value-default method")
    return body, edges, predecessors


def _value_child(body, edges, predecessors, owner, child, *, write):
    # A reviewed single direct child of the original tag; never infer a
    # nested path, follow aliases or accept a partially initialized local.
    tag = _VALUE_OUTPUT if write else _VALUE_INPUT
    call = ("INVOKEINTERFACE", tag, "child" if write else "childOrEmpty", f"(Ljava/lang/String;)L{tag};")
    literal = ("STRING", child)
    anchors = [pc for pc in range(len(body) - 3)
               if body[pc:pc + 3] == [("LOAD", "1"), literal, call]
               and len(body[pc + 3]) == 2 and body[pc + 3][0] == "STORE"]
    if len(anchors) != 1 or body.count(literal) != 1:
        raise ValueError("missing or ambiguous direct value-default child")
    pc = anchors[0]
    slot = body[pc + 3][1]
    alias = ("LOAD", slot)
    if (not slot.isdigit() or int(slot) < 2 or alias in body[:pc + 4]
            or sum(op[:2] in {("STORE", slot), ("INC", slot)} for op in body) != 1
            or not linear_predecessors(predecessors, pc, pc + 4)
            or not _saved_scope(body, edges, pc, owner, None)
            or any(body[i] == alias and (body[i + 1][0] == "STORE"
                   or i + 2 < len(body) and body[i + 1][0] == "STRING"
                   and body[i + 2][:3] in {("INVOKEINTERFACE", tag, "child"),
                                          ("INVOKEINTERFACE", tag, "childOrEmpty")})
                   for i in range(pc + 4, len(body) - 1))):
        raise ValueError("unproved direct value-default child alias")
    return pc, alias


def _value_pairs(code, owner, fields, *, write, reads=None, child=None):
    body, edges, predecessors = _value_method(code)
    anchor, tag_slot = (None, ("LOAD", "1")) if child is None else _value_child(
        body, edges, predecessors, owner, child, write=write)
    pairs = {}
    width = 5 if write else 6
    for pc in range(len(body) - width + 1):
        ops = body[pc:pc + width]
        if write:
            tag, literal, receiver, cell, call = ops
        else:
            receiver, tag, literal, default, call, cell = ops
        if (receiver != ("LOAD", "0") or tag != tag_slot
                or len(cell) != 4 or cell[:2] != ("GETFIELD" if write else "PUTFIELD", owner)
                or cell[2] not in fields or cell[3] not in _VALUE_TYPES
                or len(literal) != 2 or literal[0] != "STRING"
                or not re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", literal[1])):
            continue
        java, kind = cell[2:]
        key = literal[1]
        target = ("INVOKEINTERFACE", _VALUE_OUTPUT if write else _VALUE_INPUT,
                  ("put" if write else "get") + _VALUE_TYPES[kind] + ("" if write else "Or"),
                  f"(Ljava/lang/String;{kind})" + ("V" if write else kind))
        if (call != target or body.count(literal) != 1 or java in pairs
                or not linear_predecessors(predecessors, pc, pc + width)
                or anchor is not None and (pc < anchor + 4 or pc in control_reachable(edges, 0, anchor))):
            raise ValueError(f"unproved or ambiguous direct value-default operand: {java}")
        if write:
            entry = reads.get(java)
            if entry is None or (key, kind) != entry[:2] or ("PUTFIELD", *cell[1:]) in body:
                raise ValueError(f"unpaired or changed direct value-default writer: {java}")
            # Exactly one unconditional store, or a single same-field boolean
            # branch skipping that store precisely at its proved default.
            store = "always"
            count = 1
            if not _saved_scope(body, edges, pc, owner, None):
                guard = pc - 3
                skip = ("IFNE" if entry[2] else "IFEQ", str(pc + width))
                if (kind != "Z" or guard < 0 or body[guard:pc] != [("LOAD", "0"), cell, skip]
                        or not linear_predecessors(predecessors, guard, pc + width)
                        or not _saved_scope(body, edges, guard, owner, None)):
                    raise ValueError(f"unproved default-only direct value writer guard: {java}")
                store, count = "nondefault", 2
            if body.count(cell) != count:
                raise ValueError(f"ambiguous direct value-default field writer: {java}")
            pairs[java] = (key, kind, store)
        else:
            if (len(default) != 2 or default[0] != "INT"
                    or not re.fullmatch(r"-?[0-9]{1,10}", default[1])
                    or body.count(cell) != 1 or not _saved_scope(body, edges, pc, owner, None)):
                raise ValueError(f"unproved direct value-default reader: {java}")
            value = int(default[1])
            if not -(1 << 31) <= value < 1 << 31 or kind == "Z" and value not in (0, 1):
                raise ValueError(f"invalid typed direct value default: {java}")
            pairs[java] = (key, kind, bool(value) if kind == "Z" else value)
    if set(pairs) != set(fields):
        raise ValueError("missing direct value-default field pair")
    return pairs


def _value_defaults(methods, owner, policy):
    fields = policy["fields"]
    child = policy.get("child")
    read = _value_pairs(methods.get((owner, *policy["read"]), []), owner, fields, write=False, child=child)
    write = _value_pairs(methods.get((owner, *policy["write"]), []), owner, fields, write=True, reads=read, child=child)
    if len({entry[0] for entry in read.values()}) != len(fields):
        raise ValueError("duplicate direct value-default key")
    result = {}
    for java, rule in fields.items():
        key, kind, default = read[java]
        store = write[java][2]
        if "expected_key" in rule and rule["expected_key"] != key:
            raise ValueError(f"reviewed direct value key changed: {java}")
        if "expected_default" in rule and (type(rule["expected_default"]) is not type(default)
                                           or rule["expected_default"] != default):
            raise ValueError(f"reviewed direct value default changed: {java}")
        if (("boolean" in rule) != (kind == "Z" and rule["native_read"] != "none")
                or rule["native_write"] == "omit_default" and store != "nondefault"):
            raise ValueError(f"invalid typed native representation for direct value default: {java}")
        result[rule["name"]] = dict(key=key, kind=kind, default=default, released_write=store,
                                    native_read=rule["native_read"], native_write=rule["native_write"],
                                    **({"boolean": rule["boolean"]} if "boolean" in rule else {}),
                                    **({"child": child} if child is not None else {}))
    return result


def _value_default_module(fields, policy):
    _, rules, _ = _value_policy(policy)
    rules = {rule["name"]: rule for rule in rules.values()}
    if fields.keys() != rules.keys():
        raise ValueError("direct value-default renderer field mismatch")
    container = policy["map"]
    rows = ["//! Generated by the release importer's saved-field renderer. Do not edit.",
            "", f"use std::collections::{container};", "", "use fastnbt::Value;"]
    if "child" in policy:
        rows += ["", f"pub(crate) const CHILD_KEY: &str = {json.dumps(policy['child'])};"]
    for name, field in fields.items():
        rule = rules[name]
        kind, default = field["kind"], field["default"]
        if (kind not in _VALUE_TYPES or type(default) is not (bool if kind == "Z" else int)
                or kind == "I" and not -(1 << 31) <= default < 1 << 31
                or not isinstance(field["key"], str) or not re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", field["key"])
                or field["native_read"] != rule["native_read"] or field["native_write"] != rule["native_write"]
                or field.get("boolean") != rule.get("boolean") or field.get("child") != policy.get("child")
                or "expected_key" in rule and rule["expected_key"] != field["key"]
                or "expected_default" in rule and (type(rule["expected_default"]) is not type(default)
                                                   or rule["expected_default"] != default)
                or field["released_write"] not in ("always", "nondefault")
                or rule["native_write"] == "omit_default" and field["released_write"] != "nondefault"
                or ("boolean" in field) != (kind == "Z" and rule["native_read"] != "none")):
            raise ValueError(f"invalid direct value-default renderer representation: {name}")
        ty, variant, *_ = _SAVED[kind]
        key_name, default_name = f"{name.upper()}_KEY", f"{name.upper()}_DEFAULT"
        rows += ["", f"pub(crate) const {key_name}: &str = {json.dumps(field['key'])};",
                 f"pub(crate) const {default_name}: {ty} = {str(default).lower()};"]
        read, write = rule["native_read"], rule["native_write"]
        if read != "none":
            value = "*value != 0" if kind == "Z" else "*value"
            fallible = read in ("reject", "required")
            rows += ["", f"pub(crate) fn read_{name}(nbt: &{container}<String, Value>) -> "
                     f"{'Option<' + ty + '>' if fallible else ty} {{",
                     f"    match nbt.get({key_name}) {{"]
            if fallible:
                rows.append(f"        Some(Value::{variant}(value)) => Some({value}),")
                if read == "reject":
                    rows.append(f"        None => Some({default_name}),")
                rows.append("        _ => None,")
            else:
                rows += [f"        Some(Value::{variant}(value)) => {value},", f"        _ => {default_name},"]
            rows += ["    }", "}"]
        if write != "none":
            value = "i8::from(value)" if kind == "Z" else "value"
            setter = f"nbt.insert({key_name}.into(), Value::{variant}({value}));"
            rows += ["", f"pub(crate) fn set_{name}(nbt: &mut {container}<String, Value>, value: {ty}) {{"]
            if write == "omit_default":
                rows += [f"    if value == {default_name} {{", f"        nbt.remove({key_name});",
                         "    } else {", f"        {setter}", "    }"]
            else:
                rows.append(f"    {setter}")
            rows.append("}")
    return "\n".join([*rows, ""]).encode()


def _saved_policy(policy):
    if isinstance(policy, dict) and "value_defaults" in policy:
        return _value_policy(policy)
    if (not isinstance(policy, dict)
            or not {"owner", "read", "write", "map", "fields"} <= policy.keys()
            or policy.keys() - {"owner", "read", "write", "map", "fields", "guard", "read_via", "scalar_codec", "scalar_action"}):
        raise ValueError("invalid saved-field policy")
    owner, fields = policy["owner"], policy["fields"]
    guard = policy.get("guard")
    if (not isinstance(owner, str) or not re.fullmatch(rf"{_JAVA_NAME}(/{_JAVA_NAME})+", owner)
            or guard is not None and (not isinstance(guard, str) or not re.fullmatch(_JAVA_NAME, guard))
            or policy["map"] not in ("HashMap", "BTreeMap", "serde")
            or not isinstance(fields, dict) or not 1 <= len(fields) <= 32):
        raise ValueError("invalid saved-field owner, scope or container")
    scalar = "scalar_codec" in policy
    serde = policy["map"] == "serde"
    if serde and (scalar or guard is not None or "read_via" in policy):
        raise ValueError("serde saved fields require direct unguarded assignments")
    if "scalar_action" in policy:
        action = policy["scalar_action"]
        if (not scalar or not isinstance(action, list) or len(action) != 2
                or not all(isinstance(v, str) for v in action)
                or not re.fullmatch(r"[A-Za-z0-9_$/]+", action[0]) or not re.fullmatch(_JAVA_NAME, action[1])):
            raise ValueError("invalid scalar execution action")
    if scalar and (policy["scalar_codec"] not in ("I", "J") or len(fields) != 1
            or guard is not None or "read_via" in policy
            or any(isinstance(rule, dict) and "access" in rule for rule in fields.values())):
        raise ValueError("expected one non-destructive signed scalar codec")
    for name in ("read", "write"):
        ref = policy[name]
        if (not isinstance(ref, list) or len(ref) != 2 or not all(isinstance(s, str) for s in ref)
                or not re.fullmatch(_JAVA_NAME, ref[0])
                or not re.fullmatch((r"\((?:[ZBCSIJFD]|L[\w$/]+;)+\)(?:V|Lnet/minecraft/nbt/CompoundTag;)"
                                     if scalar else rf"\(L{_COMPOUND};(?:[A-Z]|L[A-Za-z0-9_$/]+;)*\)V"), ref[1])):
            raise ValueError(f"invalid saved-field {name} signature")
    if policy["read"] == policy["write"]:
        raise ValueError("saved-field reader and writer must differ")
    if "read_via" in policy:
        via = policy["read_via"]
        if (not isinstance(via, str) or not re.fullmatch(_JAVA_NAME, via)
                or via in (policy["read"][0], policy["write"][0])
                or policy["read"][1] != f"(L{_COMPOUND};)V"):
            raise ValueError("invalid saved-field load delegate")
    names = set()
    for java, rule in fields.items():
        if (not re.fullmatch(_JAVA_NAME, java) or not isinstance(rule, dict)
                or not {"missing", "name"} <= rule.keys() or rule.keys() - _SAVED_KEYS
                or rule["missing"] not in ("required", "zero")
                or rule.get("access", "borrow") not in ("borrow", "take")
                or type(rule.get("setter", False)) is not bool
                or type(rule.get("expose_key", False)) is not bool
                or type(rule.get("optional_read", False)) is not bool
                or not isinstance(rule["name"], str) or not re.fullmatch(_NATIVE_FIELD, rule["name"])
                or rule["name"] in names | _RUST_WORDS):
            raise ValueError(f"invalid saved-field binding: {java}")
        if rule.get("optional_read") and (not scalar or rule["missing"] != "required"):
            raise ValueError("optional read requires one required scalar field")
        if serde and (rule["missing"] != "zero" or rule.get("access", "borrow") != "borrow"
                      or rule.get("setter", False) or rule.get("expose_key", False)):
            raise ValueError("serde saved fields require plain zero-default borrowed fields")
        names.add(rule["name"])
    if any(rule.get("access") == "take" for rule in fields.values()) and any(
            rule["missing"] == "required" for rule in fields.values()):
        raise ValueError("destructive read cannot precede a fallible field read")
    return owner, fields, guard


def saved_fields(methods, policy):
    """Select literal Java save/load pairs under the reviewed native access contract."""
    owner, fields, guard = _saved_policy(policy)
    if policy.get("value_defaults") is True:
        return _value_defaults(methods, owner, policy)
    if "scalar_codec" in policy:
        return scalar_codec(methods, owner, policy)
    load = methods.get((owner, *policy["read"]), [])
    wrapper = []
    if via := policy.get("read_via"):
        # A private, direct same-tag tail call cannot select overridable code or
        # hide an early normal return. All the scalar assignments are in its body.
        descriptor = policy["read"][1]
        target = (owner, via, descriptor)
        wrapper, edges, predecessors = _saved_method(load)
        pc = len(wrapper) - 4
        if ((owner, "<private>", via + descriptor) not in methods or pc < 0
                or wrapper[pc:pc + 2] != [("LOAD", "0"), ("LOAD", "1")]
                or wrapper[-2][0] not in {"INVOKEVIRTUAL", "INVOKESPECIAL"} or wrapper[-2][1:] != target
                or wrapper[-1] != ("RETURN",)
                or sum(op[1:] == target for op in wrapper) != 1
                or not linear_predecessors(predecessors, pc, pc + 4)
                or not _saved_scope(wrapper, edges, pc, owner, None)
                or any(op[:2] == ("PUTFIELD", owner) and op[2] in fields for op in wrapper)):
            raise ValueError("unproved private saved-field load delegate")
        load = methods.get(target, [])
    read = _saved_pairs(load, owner, fields, guard, write=False)
    if any(op == ("STRING", key) for op in wrapper for key, _ in read.values()):
        raise ValueError("saved-field wrapper also accesses a selected key")
    write = _saved_pairs(methods.get((owner, *policy["write"]), []), owner, fields, guard, write=True)
    if any(field not in read or write.get(field) != read[field] for field in fields):
        raise ValueError("unpaired or changed saved-field key, type or receiver")
    if len({key for key, _ in read.values()}) != len(fields):
        raise ValueError("duplicate persisted key")
    if policy["map"] == "serde" and any(kind not in ("I", "J") for _, kind in read.values()):
        raise ValueError("serde saved fields require signed integer wire types")
    return {rule["name"]: dict(key=read[java][0], kind=read[java][1], missing=rule["missing"],
                               take=rule.get("access") == "take", setter=rule.get("setter", False),
                               **({"expose_key": True} if rule.get("expose_key") else {}))
            for java, rule in fields.items()}


def select_saved_fields(jar, policy, *, expected):
    raw_profiles = policy.get("profiles", {}) if isinstance(policy, dict) else {}
    multiple = isinstance(policy, dict) and "profiles" in policy
    if multiple and (
            not isinstance(raw_profiles, dict) or not 1 <= len(raw_profiles) <= 16
            or any(not isinstance(name, str) or not re.fullmatch(_NATIVE_FIELD, name)
                   or name in _RUST_WORDS for name in raw_profiles)):
        raise ValueError("invalid saved-field profiles")
    primary = {k: v for k, v in policy.items() if k != "profiles"} if multiple else policy
    profiles = [primary, *(raw_profiles[name] for name in sorted(raw_profiles))]
    from port_factory_receivers import ClassIndex

    owners = {_saved_policy(profile)[0] for profile in profiles}
    release = Release.members(jar)
    if release.sha256 != expected:
        raise ValueError("release changed during saved-field analysis")
    mode = ("--tables", "--private-members") if any("read_via" in profile for profile in profiles) else "--tables"
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {mode: "<type>"}, max_member=MAX_MEMBER)
        # A separately reviewed same-release peer (including an opaque codec)
        # is raw class custody only; do not parse it or infer a second pair.
        for profile in profiles:
            if peer := profile.get("peer_class"):
                owner = peer["owner"]
                if (release.hashes.get(("class", owner + ".class")) != peer["sha256"]
                        or index.read_class(owner) is None):
                    raise ValueError("missing, changed or version-specific direct value-default peer class: " + owner)
        index.require(owners)
        # A second reviewed profile is not new permission to follow its owner
        # from the first. Preserve the original per-owner proof boundary.
        methods = {owner: {key: body for key, body in index.tables[mode].items() if key[0] == owner}
                   for owner in owners}
    selected = [saved_fields(methods[profile["owner"]], profile) for profile in profiles]
    if not multiple:
        return selected[0]
    return dict(primary=selected[0], profiles=dict(zip(sorted(raw_profiles), selected[1:], strict=True)))


def saved_module(fields, policy):
    """Emit typed Rust; conversions, range constraints and inventory stay in the caller."""
    if "profiles" in policy:
        primary = {k: v for k, v in policy.items() if k != "profiles"}
        output = [saved_module(fields["primary"], primary).decode()]
        for name, profile in sorted(policy["profiles"].items()):
            body = saved_module(fields["profiles"][name], profile).decode().splitlines()[2:]
            output.append(f"\npub(crate) mod {name} {{\n")
            output.extend(f"    {line}\n" if line else "\n" for line in body)
            output.append("}\n")
        return "".join(output).encode()
    if policy.get("value_defaults") is True:
        return _value_default_module(fields, policy)
    if policy["map"] == "serde":
        # Preserve the existing native direct-serde record contract: a missing
        # field defaults individually, a malformed field rejects the record.
        # This is not a change to the Java numeric conversion policy.
        if any(field["kind"] not in ("I", "J") or field["missing"] != "zero"
               or field["take"] or field["setter"] or field.get("expose_key") for field in fields.values()):
            raise ValueError("invalid serde saved-field representation")
        rows = ["//! Generated by the release importer's saved-field renderer. Do not edit.",
                "", "use serde::{Deserialize, Serialize};", "",
                "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]",
                "#[serde(default)]", "pub(crate) struct SavedFields {"]
        for name, field in fields.items():
            rows += [f"    #[serde(rename = {json.dumps(field['key'])})]",
                     f"    pub(crate) {name}: {_SAVED[field['kind']][0]},"]
        return "\n".join([*rows, "}", ""]).encode()
    fallible = any(v["missing"] == "required" for v in fields.values())
    mutable = "mut " if any(v["take"] for v in fields.values()) else ""
    container = policy["map"]
    rows = ["//! Generated by the release importer's saved-field renderer. Do not edit.",
            "", f"use std::collections::{container};", "", "use fastnbt::Value;", "",
            "pub(crate) struct SavedFields {"]
    exposed = [f"pub(crate) const {name.upper()}_KEY: &str = {json.dumps(field['key'])};"
               for name, field in fields.items() if field.get("expose_key")]
    if exposed:
        rows[-1:-1] = exposed + [""]
    rows.extend(f"    pub(crate) {name}: {_SAVED[field['kind']][0]}," for name, field in fields.items())
    rows += ["}", "", "impl SavedFields {",
             f"    pub(crate) fn read(nbt: &{mutable}{container}<String, Value>) -> "
             f"{'Option<Self>' if fallible else 'Self'} {{",
             "        Some(Self {" if fallible else "        Self {"]
    for name, field in fields.items():
        _, variant, zero, _, _ = _SAVED[field["kind"]]
        access = "remove" if field["take"] else "get"
        key = json.dumps(field["key"])
        if field["kind"] == "Z" and field["missing"] == "zero":
            rows.append(f"            {name}: matches!(nbt.{access}({key}), Some(Value::Byte(1))),")
            continue
        value = "value" if field["take"] else "*value"
        fallback = "return None" if field["missing"] == "required" else zero
        rows += [f"            {name}: match nbt.{access}({key}) {{",
                 f"                Some(Value::{variant}(value)) => {value}{' == 1' if field['kind'] == 'Z' else ''},",
                 f"                _ => {fallback},",
                 "            },"]
    rows += ["        })" if fallible else "        }", "    }"]
    optional = [(name, field) for name, field in fields.items() if field.get("optional_read")]
    if optional:
        if len(fields) != 1 or not fallible or mutable or len(optional) != 1:
            raise ValueError("invalid optional saved-field representation")
        name, field = optional[0]
        key = f"{name.upper()}_KEY" if field.get("expose_key") else json.dumps(field["key"])
        rows += ["", f"    pub(crate) fn read_optional(nbt: &{container}<String, Value>) -> Option<Option<Self>> {{",
                 f"        if nbt.contains_key({key}) {{", "            Self::read(nbt).map(Some)",
                 "        } else {", "            Some(None)", "        }", "    }"]
    rows += ["", f"    pub(crate) fn write_to(self, nbt: &mut {container}<String, Value>) {{"]
    for name, field in fields.items():
        if field["setter"]:
            rows.append(f"        Self::set_{name}(nbt, self.{name});")
        else:
            _, variant, _, _, _ = _SAVED[field["kind"]]
            access = f"i8::from(self.{name})" if field["kind"] == "Z" else f"self.{name}"
            rows.append(f"        nbt.insert({json.dumps(field['key'])}.into(), Value::{variant}({access}));")
    rows += ["    }"]
    for name, field in fields.items():
        if field["setter"]:
            ty, variant, _, _, _ = _SAVED[field["kind"]]
            value = "i8::from(value)" if field["kind"] == "Z" else "value"
            rows += ["", f"    pub(crate) fn set_{name}(nbt: &mut {container}<String, Value>, value: {ty}) {{",
                     f"        nbt.insert({json.dumps(field['key'])}.into(), Value::{variant}({value}));",
                     "    }"]
    rows += ["}", ""]
    return "\n".join(rows).encode()
