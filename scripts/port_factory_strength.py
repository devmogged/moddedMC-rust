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
    result = _literal_chain(ops)
    if not forwarded(code[-2], methods):
        raise ValueError("unverified properties forwarding")
    return result


def _literal_chain(ops):
    """Shared closed properties-chain reader, independent of the receiving object."""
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



# This opted-in locked family emits only literal constructor/factory
# arguments, not final inherited block material or executed Java behavior.
OUTPUT = "src/release_block_strengths.rs"
IDENTIFIER = "Lnet/minecraft/resources/Identifier;"
KEY = "Lnet/minecraft/resources/ResourceKey;"
PROPERTIES = f"L{P};"


def _released_method(index, owner, name, descriptor, mode, *, other_descriptors=()):
    from port_classfile import owner_method_items

    index.require({owner})
    methods = index.tables["--typed-tables"]
    declared = list(owner_method_items(methods, owner, name))
    expected = {descriptor, *other_descriptors}
    if len(declared) != len(expected) or {key[2] for key, _ in declared} != expected:
        raise ValueError("missing or ambiguous released strength method")
    body = methods[owner, name, descriptor]
    if not 2 <= len(body) <= 512 or body[0] != (mode,) or any("?" in op for op in body):
        raise ValueError("missing or opaque released strength method")
    return methods, body[1:]


def _released_parent(index, methods, owner, parent):
    from port_classfile import owner_method_items

    rows = list(owner_method_items(methods, owner, "<type>"))
    if len(rows) != 1 or rows[0][0][2] != parent:
        raise ValueError("released strength constructor parent changed")
    if parent.startswith("net/minecraft/") and (
            ("class", parent + ".class") in index.hashes or parent in index.versioned):
        raise ValueError("release shadows reviewed vanilla strength parent")


def _literal_argument_body(ops, identifier_slot):
    ops = [blocks.named(op) for op in ops]
    if not ops or ops[0] != ("INVOKESTATIC", P, "of", f"(){PROPERTIES}"):
        raise ValueError("released strength must start from fresh properties")
    if identifier_slot is not None:
        suffix = [("GETSTATIC", "net/minecraft/core/registries/Registries", "BLOCK", KEY),
                  ("LOAD", str(identifier_slot)),
                  ("INVOKESTATIC", "net/minecraft/resources/ResourceKey", "create", f"({KEY}{IDENTIFIER}){KEY}"),
                  ("INVOKEVIRTUAL", P, "setId", f"({KEY}){PROPERTIES}")]
        if ops[-len(suffix):] != suffix:
            raise ValueError("unproved released strength identifier suffix")
        ops = ops[:-len(suffix)]
    return _literal_chain(ops)


def _constructor_argument(index, owner, descriptor, parent):
    if descriptor not in {"()V", f"({IDENTIFIER})V"}:
        raise ValueError("unsupported literal strength constructor descriptor")
    methods, body = _released_method(index, owner, "<init>", descriptor, "INSTANCE")
    _released_parent(index, methods, owner, parent)
    supers = [i for i, op in enumerate(body) if op[:3] == ("INVOKESPECIAL", parent, "<init>")]
    if (len(supers) != 1 or body[:1] != [("LOAD", "0")] or body[-1:] != [("RETURN",)]
            or body[supers[0]] != ("INVOKESPECIAL", parent, "<init>", CTOR)):
        raise ValueError("unproved literal strength superclass argument")
    # Decode this initial argument only, never infer final superclass behavior.
    return _literal_argument_body(body[1:supers[0]], 1 if descriptor != "()V" else None)


def _self_constructor_argument(index, field_methods, owner, descriptor, parent):
    """One explicit Identifier -> own Properties overload -> external parent.

    Only a direct forwarding overload with optional unambiguous literal own
    primitive field initializers is admitted. The parent implementation and
    effective block material remain unproved.
    """
    from port_classfile import straight_line

    if descriptor != f"({IDENTIFIER})V":
        raise ValueError("unsupported self-delegated strength constructor")
    methods, body = _released_method(index, owner, "<init>", descriptor, "INSTANCE",
                                     other_descriptors=(CTOR,))
    _released_parent(index, methods, owner, parent)
    if ("class", parent + ".class") in index.hashes or parent in index.versioned:
        raise ValueError("self-delegated strength requires the reviewed external parent")
    self_call = ("INVOKESPECIAL", owner, "<init>", CTOR)
    if (body[:1] != [("LOAD", "0")] or body[-2:] != [self_call, ("RETURN",)]
            or body.count(self_call) != 1 or not straight_line(body)):
        raise ValueError("unproved literal strength self-constructor argument")
    values, overload = _literal_argument_body(body[1:-2], 1)

    _, forwarded = _released_method(index, owner, "<init>", CTOR, "INSTANCE",
                                    other_descriptors=(descriptor,))
    super_call = ("INVOKESPECIAL", parent, "<init>", CTOR)
    if (forwarded[:3] != [("LOAD", "0"), ("LOAD", "1"), super_call]
            or forwarded[-1:] != [("RETURN",)] or forwarded.count(super_call) != 1
            or not straight_line(forwarded)):
        raise ValueError("self-delegated strength does not forward original properties")
    tail = forwarded[3:-1]
    if len(tail) % 3 or len(tail) > 24:
        raise ValueError("unreviewed self-delegated strength constructor tail")
    fields = field_methods.get((owner, "<fields>", "-"))
    writes = field_methods.get((owner, "<writes>", "-"))
    if fields is None or writes is None:
        raise ValueError("missing self-delegated strength field authority")
    ranges = {"Z": (0, 1), "B": (-128, 127), "S": (-32768, 32767),
              "C": (0, 65535), "I": (-2**31, 2**31 - 1)}
    seen = set()
    for at in range(0, len(tail), 3):
        receiver, literal, assignment = tail[at:at + 3]
        if (receiver != ("LOAD", "0") or len(literal) != 2 or literal[0] != "INT"
                or len(assignment) != 4 or assignment[:2] != ("PUTFIELD", owner)
                or assignment[3] not in ranges or assignment[2] in seen
                or not any((kind, *assignment[2:]) in fields for kind in ("INSTANCE", "MUTABLE"))
                or writes.count(assignment) != 1 or sum(
                    op[0] in {"PUTFIELD", "SETTER"} and op[1:3] == assignment[1:3]
                    for op in writes) != 1):
            raise ValueError("unreviewed self-delegated strength field initializer")
        lo, hi = ranges[assignment[3]]
        if not lo <= int(literal[1]) <= hi:
            raise ValueError("invalid self-delegated strength field literal")
        seen.add(assignment[2])
    return values, overload


def _helper_argument(index, owner, name, descriptor):
    if descriptor != f"({IDENTIFIER}){PROPERTIES}":
        raise ValueError("unsupported static strength factory descriptor")
    _, body = _released_method(index, owner, name, descriptor, "STATIC")
    if body[-1:] != [("ARETURN",)]:
        raise ValueError("unproved returned literal strength properties")
    return _literal_argument_body(body[:-1], 0)


def _forwarded_constructor(index, rule, producer):
    if (rule["parent"] != producer["owner"] or rule["descriptor"] != producer["descriptor"]
            or rule["descriptor"] != f"({IDENTIFIER})V" or rule["identifier"] != "forward"):
        raise ValueError("unproved released strength forwarding selection")
    methods, body = _released_method(index, rule["owner"], "<init>", rule["descriptor"], "INSTANCE")
    _released_parent(index, methods, rule["owner"], rule["parent"])
    if body != [("LOAD", "0"), ("LOAD", "1"),
                ("INVOKESPECIAL", rule["parent"], "<init>", rule["descriptor"]), ("RETURN",)]:
        raise ValueError("unproved direct released strength forwarding constructor")


def _helper_consumer_prefix(rule, params):
    from port_classfile import parameter_slots
    from port_factory_receivers import OWNER
    from re import fullmatch

    identifier = rule["identifier"]
    if identifier == "parameter":
        if not params or params[0] != IDENTIFIER:
            raise ValueError("strength helper identifier is not the first parameter")
        return [("LOAD", "0"), ("LOAD", "1")], [
            ("LOAD", str(slot)) for slot in parameter_slots(params, 1)[1:]], params[1:]
    if not isinstance(identifier, dict) or set(identifier) != {"enum", "field", "ids", "normal", "other"}:
        raise ValueError("invalid strength helper identifier choice")
    enum, field, ids = identifier["enum"], identifier["field"], identifier["ids"]
    if (not all(isinstance(value, str) and OWNER.fullmatch(value) for value in (enum, ids))
            or not all(isinstance(identifier[key], str) and fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", identifier[key])
                       for key in ("field", "normal", "other"))
            or identifier["normal"] == identifier["other"] or not params or params[0] != f"L{enum};"):
        raise ValueError("unproved strength helper identifier choice")
    # Both exact ternary branches supply one Identifier to the same helper;
    # the identifier operand is never a material parameter.
    return [("LOAD", "0"), ("LOAD", "1"), ("GETSTATIC", enum, field, f"L{enum};"),
            ("IF_ACMPNE", "6"), ("GETSTATIC", ids, identifier["normal"], IDENTIFIER),
            ("GOTO", "7"), ("GETSTATIC", ids, identifier["other"], IDENTIFIER)], [], []


def _helper_consumer(index, rule, producer):
    from port_classfile import method_parameters

    methods, body = _released_method(index, rule["owner"], "<init>", rule["descriptor"], "INSTANCE")
    _released_parent(index, methods, rule["owner"], rule["parent"])
    params = method_parameters(rule["descriptor"])
    if params is None or any(not param.startswith("L") for param in params):
        raise ValueError("unsupported released strength helper consumer parameters")
    prefix, tail, inherited = _helper_consumer_prefix(rule, params)
    call = ("INVOKESTATIC", producer["owner"], producer["method"], producer["descriptor"])
    super_call = ("INVOKESPECIAL", rule["parent"], "<init>", f"({PROPERTIES}{''.join(inherited)})V")
    expected = [*prefix, call, *tail, super_call]
    if (body[:len(expected)] != expected or body.count(call) != 1 or body[-1:] != [("RETURN",)]
            or sum(op[:3] == super_call[:3] for op in body) != 1):
        raise ValueError("unproved released strength helper consumer constructor")



def _strength_policy(policy):
    import re
    from port_factory_receivers import OWNER

    if (not isinstance(policy, dict) or policy.keys() != {"namespace", "classes", "bindings"}
            or not isinstance(policy["namespace"], str) or not re.fullmatch(r"[a-z][a-z0-9_.-]*", policy["namespace"])
            or not isinstance(policy["classes"], dict) or not isinstance(policy["bindings"], dict)
            or not 1 <= len(policy["bindings"]) <= 16 or not 1 <= len(policy["classes"]) <= 32):
        raise ValueError("invalid released strength policy")
    owners, producers = set(), set()
    required = {"owner", "method", "descriptor", "parent", "emit", "consumers"}
    for key, rule in policy["bindings"].items():
        if (not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", key) or not isinstance(rule, dict)
                or rule.keys() not in (required, required | {"self_properties"})
                or not isinstance(rule["owner"], str) or not OWNER.fullmatch(rule["owner"])
                or not isinstance(rule["method"], str) or not isinstance(rule["descriptor"], str)
                or rule["emit"] not in [["hardness"], ["resistance"], ["hardness", "resistance"]]
                or not isinstance(rule["consumers"], list) or len(rule["consumers"]) > 16):
            raise ValueError("invalid released strength binding")
        if "self_properties" in rule and (rule["self_properties"] is not True or rule["method"] != "<init>"
                                          or rule["descriptor"] != f"({IDENTIFIER})V"):
            raise ValueError("invalid self-delegated strength constructor selection")
        producer = rule["owner"], rule["method"], rule["descriptor"]
        if producer in producers:
            raise ValueError("repeated literal strength producer")
        producers.add(producer)
        owners.add(rule["owner"])
        if rule["method"] == "<init>":
            if not isinstance(rule["parent"], str) or not OWNER.fullmatch(rule["parent"]):
                raise ValueError("invalid released strength constructor parent")
        elif (rule["parent"] is not None or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", rule["method"])
              or not rule["consumers"]):
            raise ValueError("invalid released strength helper binding")
        consumers = set()
        for row in rule["consumers"]:
            if (not isinstance(row, dict) or row.keys() != {"owner", "parent", "descriptor", "identifier"}
                    or not all(isinstance(row[name], str) and OWNER.fullmatch(row[name]) for name in ("owner", "parent"))
                    or not isinstance(row["descriptor"], str) or not row["descriptor"].endswith(")V")
                    or row["owner"] == rule["owner"] or row["owner"] in consumers):
                raise ValueError("invalid released strength consumer")
            consumers.add(row["owner"])
        owners.update(consumers)
    if owners != policy["classes"].keys() or any(
            not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{64}", value)
            for value in policy["classes"].values()):
        raise ValueError("released strength classes must exactly cover selected declarations")


def extension_bindings(before, after):
    """New bindings only; every selected existing class pin and proof stays exact."""
    _strength_policy(before)
    _strength_policy(after)
    if before["namespace"] != after["namespace"]:
        raise ValueError("strength extension requires the unchanged primary namespace")
    for family in ("classes", "bindings"):
        if any(name not in after[family] or after[family][name] != row
               for name, row in before[family].items()):
            raise ValueError("strength extension cannot edit or retire existing class pins or bindings")
    added = after["bindings"].keys() - before["bindings"].keys()
    if not added:
        raise ValueError("strength extension needs at least one new binding")
    return added


def strength_module(selected):
    """Render the exact selected literal bits; also used for old-proof projection."""
    lines = ["// Generated from released literal block properties strength arguments.",
             "// Native material registration and superclass behavior remain caller-owned.", ""]
    for key, row in sorted(selected.items()):
        # The policy permits only hardness, resistance, or hardness then resistance.
        # Projection therefore preserves the original ordering for every old binding.
        for component in ("hardness", "resistance"):
            if component in row["bits"]:
                exact = row["bits"][component]
                lines.append(f"pub(crate) const {key.upper()}_{component.upper()}: f32 = "
                             f"f32::from_bits(0x{exact[:4]}_{exact[4:]});")
    return ("\n".join(lines) + "\n").encode()


def released_strength_module(jar, policy, expected):
    """Render only opted-in exact-source strength arguments as finite f32 bits."""
    import struct
    import zipfile
    from port_factory_receivers import ClassIndex
    from port_jar import Release, MAX_MEMBER
    from port_probe import java_ids

    _strength_policy(policy)
    release = Release(jar, normalize=False)
    if release.sha256 != expected or policy["namespace"] not in java_ids(jar):
        raise ValueError("changed released strength source or namespace")
    if any(release.hashes.get(("class", owner + ".class")) != digest
           for owner, digest in policy["classes"].items()):
        raise ValueError("changed released strength class pin")
    selected = {}
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"},
                           max_classes=32, max_member=MAX_MEMBER)
        if any(("class", owner + ".class") in index.hashes or owner in index.versioned
               for owner in (P, blocks.BEHAVIOUR, blocks.BLOCK, *DECORATORS,
                             "net/minecraft/resources/Identifier", "net/minecraft/resources/ResourceKey",
                             "net/minecraft/core/registries/Registries")):
            raise ValueError("release shadows reviewed vanilla strength operands")
        # One bounded grouped reader call across all explicitly selected classes.
        index.require(policy["classes"])
        self_owners = {row["owner"] for row in policy["bindings"].values() if row.get("self_properties")}
        fields = {}
        if self_owners:
            # Only the newly selected forwarding owners need field authority.
            field_index = ClassIndex(archive, release.hashes, {"--settings": "<fields>"},
                                     max_classes=32, max_member=MAX_MEMBER)
            field_index.require(self_owners)
            fields = field_index.tables["--settings"]
        for key, rule in sorted(policy["bindings"].items()):
            owner = rule["owner"]
            if rule["method"] == "<init>":
                if rule.get("self_properties"):
                    values, overload = _self_constructor_argument(
                        index, fields, owner, rule["descriptor"], rule["parent"])
                else:
                    values, overload = _constructor_argument(index, owner, rule["descriptor"], rule["parent"])
                for row in rule["consumers"]:
                    _forwarded_constructor(index, row, rule)
            else:
                values, overload = _helper_argument(index, owner, rule["method"], rule["descriptor"])
                for row in rule["consumers"]:
                    _helper_consumer(index, row, rule)
            bits = {}
            for component in rule["emit"]:
                try:
                    raw = struct.pack(">f", values[component])
                except OverflowError as error:
                    raise ValueError("released strength is not a finite f32") from error
                if not math.isfinite(struct.unpack(">f", raw)[0]):
                    raise ValueError("released strength is not a finite f32")
                exact = raw.hex()
                bits[component] = exact
            selected[key] = dict(owner=owner, method=rule["method"], descriptor=rule["descriptor"],
                                 arguments=overload, bits=bits)
    return strength_module(selected), selected
