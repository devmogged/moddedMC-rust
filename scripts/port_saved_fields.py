"""Read and render reviewed saved block fields from exact classfile evidence."""

import json
import re
import zipfile

from port_classfile import (
    control_edges as _saved_control,
    control_predecessors,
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


def _saved_policy(policy):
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
