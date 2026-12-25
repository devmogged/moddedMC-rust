"""Check settings owned by another release without linking or executing its classes."""

import json
import math
import re

from port_items import Registrations, method_groups
from port_jar import Release, decode, safe_path

RECEIPT = "settings-provider.json"
STRING = "Ljava/lang/String;"
ID = re.compile(r"[a-zA-Z_][a-zA-Z_0-9]*")


def builder_call(builder, name, args=""):
    return ("INVOKEVIRTUAL", builder, name, f"({args})L{builder};")


def numeric(value, kind):
    if type(value) is not kind:
        return False
    return math.isfinite(value) if kind is float else -(2**31) <= value < 2**31


def prefixes(desc):
    """A parent can take an unchanged leading subset of the caller's integers."""
    base, sep, tail = desc.rpartition(";")
    if not sep or not re.fullmatch(r"I*\)V", tail):
        raise ValueError("expected an integer settings constructor")
    return [base + ";" + "I" * n + ")V" for n in range(len(tail) - 1)]


LIST = "Ljava/util/List;"
SUPPLIER = "Ljava/util/function/Supplier;"
PREDICATE = "Ljava/util/function/Predicate;"


def strings(value):
    # List.of has distinct, non-varargs overloads up to ten values.
    return (isinstance(value, list) and len(value) <= 10 and
            all(isinstance(s, str) and re.fullmatch(r"[A-Za-z0-9_./-]{1,64}", s) for s in value))


def check_lists(name, old, new):
    if "&[&str]" not in old.get("types", ()):
        return
    for a, b in zip(old["defaults"], new["defaults"], strict=True):
        if isinstance(a, list) and a != b:
            raise ValueError(f"review changed provider list for {name}")


def render_lists(name, profile):
    """Keep case in reviewed tokens and render them as Rust slice literals."""
    def group(parts):
        return parts[0] if len(parts) == 1 else "(" + ", ".join(parts) + ")"

    values = [("&" if isinstance(v, list) else "") + json.dumps(v) for v in profile["defaults"]]
    declaration = f"pub(crate) const {name}: {group(profile['types'])} ="
    title = group(values)
    gap = "\n    " if len(declaration) + len(title) + 2 > 100 else " "
    return f"{declaration}{gap}{title};"


def supplied_strings(methods, owner, default, sample, predicate, *, check=strings):
    """Prove only the primary list. The example and validator are not defaults."""
    def local(op, name, interface, descriptor):
        return (len(op) == 7 and op[:5] == ("LAMBDA", name, "()" + interface, "STATIC", owner)
                and op[5] != "?" and op[6] == descriptor)

    if (not local(sample, "get", SUPPLIER, "()" + STRING)
            or not local(predicate, "test", PREDICATE, "(Ljava/lang/Object;)Z")):
        raise ValueError(f"{owner}: expected unbound sample and validator")
    empty = {
        ("LAMBDA", "get", "()" + SUPPLIER, "INTERFACE_STATIC", "java/util/List", "of", "()" + LIST),
        ("LAMBDA", "get", "()" + SUPPLIER, "CONSTRUCTOR", "java/util/ArrayList", "<init>", "()V"),
    }
    if default in empty:
        return []
    if not local(default, "get", SUPPLIER, "()" + LIST):
        raise ValueError(f"{owner}: expected local list supplier")
    body = methods.get(default[4:], ())
    size = len(body) - 3
    if (not 0 <= size <= 10 or body[0] != ("STATIC",) or body[-1] != ("ARETURN",)
            or body[-2] != ("INVOKESTATIC", "java/util/List", "of", "(" + "Ljava/lang/Object;" * size + ")" + LIST)
            or any(len(op) != 2 or op[0] != "STRING" for op in body[1:-2])):
        raise ValueError(f"{owner}: expected a literal List.of")
    values = [op[1] for op in body[1:-2]]
    if not check(values):
        raise ValueError(f"{owner}: unsupported list literal")
    return values


def skip_empty_caches(code, child, fields):
    """Permit only direct null initialization of distinct mutable collection fields."""
    seen = set()
    while code[:2] == [("LOAD", "0"), ("ACONST_NULL",)]:
        write = code[2] if len(code) > 2 else ()
        if (len(write) != 4 or write[:2] != ("PUTFIELD", child) or write[2] in seen
                or write[3] not in (LIST, "Ljava/util/Map;") or ("MUTABLE", *write[2:]) not in fields):
            raise ValueError(f"{child}: unsupported null initializer")
        seen.add(write[2])
        code = code[3:]
    return code


def assignment(code, child, fields, builder, methods):
    """Read the complete key/default/call/store sequence after any field metadata."""
    spec = builder.removesuffix("$Builder")
    if len(code) < 4 or len(code[0]) != 2 or code[0][0] != "STRING" or not ID.fullmatch(code[0][1]):
        raise ValueError(f"{child}: expected a literal config key")
    key = code[0][1]
    result = f"L{spec}$BooleanValue;"
    config = f"L{spec}$ConfigValue;"
    list_call = ("INVOKEVIRTUAL", builder, "defineList", f"({STRING}{SUPPLIER}{SUPPLIER}{PREDICATE}){config}")
    if len(code) >= 6 and code[4] == list_call:
        if ("STRING_LIST", *code[5][2:]) not in fields:
            raise ValueError(f"{child}.{key}: missing literal string list signature")
        value = supplied_strings(methods, child, *code[1:4])
        low, high, width, result = None, None, 6, config
    elif code[2] == ("INVOKEVIRTUAL", builder, "define", f"({STRING}Z){result}"):
        if code[1] not in (("INT", "0"), ("INT", "1")):
            raise ValueError(f"{child}.{key}: expected a literal boolean")
        value, low, high = code[1][1] == "1", None, None
        width = 4
    else:
        double = code[1][0] == "DOUBLE"
        kind, primitive, literal = ("DoubleValue", "D", "DOUBLE") if double else ("IntValue", "I", "INT")
        result = f"L{spec}${kind};"
        call = ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}{primitive * 3}){result}")
        forwarded = not double and code[1][0] == "LOAD"
        if (len(code) < 6 or code[4] != call
                or any(len(op) != 2 or op[0] != literal for op in code[2 if forwarded else 1:4])):
            raise ValueError(f"{child}.{key}: expected a literal range")
        convert = float if double else int
        low, high = (convert(op[1]) for op in code[2:4])
        value = {"argument": int(code[1][1]) - 4} if forwarded else convert(code[1][1])
        if not all(numeric(v, convert) for v in (low, high)) or low > high:
            raise ValueError(f"{child}.{key}: invalid provider range")
        if not forwarded and not low <= value <= high:
            raise ValueError(f"{child}.{key}: default outside provider range")
        width = 6
    write = code[width - 1]
    if (len(write) != 4 or write[:2] != ("PUTFIELD", child) or write[3] != result
            or ("INSTANCE", write[2], result) not in fields or not ID.fullmatch(write[2])):
        raise ValueError(f"{child}.{key}: expected an assigned final field")
    return [child, key, write[2], value, low, high], code[width:]


def configuration(methods, parents, child, desc, trail=()):
    """Prove every assignment on the builder path, including inherited and forwarded values."""
    if child in trail or len(trail) >= 8:
        raise ValueError(f"{child}: recursive or overly deep settings inheritance")
    code = methods.get((child, "<init>", desc), ())
    parent = parents.get(child)
    if not parent or not code or code[0] != ("INSTANCE",) or code[-1] != ("RETURN",):
        raise ValueError(f"{child}: expected a provider constructor")
    inherited_paths = prefixes(desc)
    builder = desc[2:desc.index(";")]
    fields = set(methods[child, "<fields>", "-"])
    path = [("LOAD", "3"), builder_call(builder, "push", STRING), ("POP",)]
    close = [("LOAD", "1"), builder_call(builder, "pop"), ("POP",)]
    code = code[1:-1]
    if parent == "java/lang/Object":
        if code[:2] != [("LOAD", "0"), ("INVOKESPECIAL", parent, "<init>", "()V")]:
            raise ValueError(f"{child}: unrecognized builder setup")
        code = skip_empty_caches(code[2:], child, fields)
        if not code or code[0] != ("LOAD", "1"):
            raise ValueError(f"{child}: missing builder")
        code = code[1:]
        if code[:3] == [("LOAD", "2"), ("LABEL_TEXT",), builder_call(builder, "comment", STRING)]:
            code = code[3:]
        if code[:3] != path:
            raise ValueError(f"{child}: expected the caller's config path")
        code = code[3:]
        values = []
    else:
        for slots, inherited in enumerate(inherited_paths, 4):
            start = [("LOAD", str(i)) for i in range(slots)] + [("INVOKESPECIAL", parent, "<init>", inherited)]
            if code[:len(start)] == start:
                break
        else:
            raise ValueError(f"{child}: expected unchanged arguments to parent")
        values, closed = configuration(methods, parents, parent, inherited, (*trail, child))
        if closed:
            raise ValueError(f"{child}: parent already closed the config path")
        code = skip_empty_caches(code[len(start):], child, fields)

    closed = code[-3:] == close
    if closed:
        code = code[:-3]
    while code:
        if code[:2] != [("LOAD", "0"), ("LOAD", "1")]:
            raise ValueError(f"{child}: nonliteral provider assignment")
        code = code[2:]
        while code:
            if code[:3] == [("LOAD", "2"), ("LABEL_TEXT",), builder_call(builder, "comment", STRING)]:
                code = code[3:]
            elif (len(code) >= 2 and code[0][0] in ("TEXT", "STRING")
                  and code[1] in (builder_call(builder, "comment", STRING), builder_call(builder, "translation", STRING))):
                code = code[2:]
            else:
                break
        row, code = assignment(code, child, fields, builder, methods)
        _, key, field, *_ = row
        if any(key == v[1] or field == v[2] for v in values):
            raise ValueError(f"{child}.{key}: ambiguous key or backing field")
        values.append(row)
    arguments = [v[3] for v in values if isinstance(v[3], dict)]
    if arguments != [{"argument": i} for i in range(len(inherited_paths) - 1)]:
        raise ValueError(f"{child}: expected one assignment per integer argument, in order")
    if not values:
        raise ValueError(f"{child}: no settings")
    return values, closed


def verify_factory(methods, child, desc, factory, closed):
    if not factory:
        if not closed:
            raise ValueError(f"{child}: unclosed builder path")
        return
    builder = desc[2:desc.index(";")]
    body = [("STATIC",), ("NEW", child), ("DUP",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
            ("INVOKESPECIAL", child, "<init>", desc)]
    if not closed:
        body += [("STORE", "3"), ("LOAD", "0"), builder_call(builder, "pop"), ("POP",), ("LOAD", "3")]
    if methods.get(tuple(factory)) != [*body, ("ARETURN",)]:
        raise ValueError(f"{child}: unresolved or substituting provider factory")


def bindings(row, policy):
    if (not isinstance(policy, dict) or policy.keys() != {"sha256", "groups"}
            or not isinstance(policy["sha256"], str) or not re.fullmatch("[a-f0-9]{64}", policy["sha256"])
            or not isinstance(policy["groups"], dict) or not policy["groups"]):
        raise ValueError("expected a pinned settings provider and selected groups")
    for child, group in policy["groups"].items():
        if (not isinstance(group, dict) or group.keys() != {"fields", "parameters"}
                or not isinstance(group["fields"], list) or not group["fields"]
                or not all(isinstance(name, str) for name in group["fields"])
                or not isinstance(group["parameters"], list) or not group["parameters"]):
            raise ValueError(f"{child}: expected provider fields and parameter rules")
        calls = {}
        for name in group["fields"]:
            note = row["review"].get(name)
            source = note.get("call") if isinstance(note, dict) else None
            if note is None:
                # A consumer proves the integer operands, but only the pinned
                # provider can name them or supply additional literal defaults.
                source = row.get("forwarded", {}).get(name)
                if source and ("parameters" in source or source["factory"] is not None):
                    raise ValueError(f"{child}.{name}: expected an external constructor")
            if (not source or source["group"] != child or name in calls
                    or any(c["descriptor"] != source["descriptor"] or c["factory"] != source["factory"]
                           for c in calls.values())):
                raise ValueError(f"{child}.{name}: missing or ambiguous provider route")
            calls[name] = source
        yield child, group["parameters"], calls


def bind_arguments(values, source):
    """Substitute each caller's own integer defaults once and in declaration order."""
    args = source.get("defaults", ())
    used, bound = 0, []
    for entry in values:
        if not isinstance(entry, list) or len(entry) != 6:
            raise ValueError("invalid provider assignment")
        owner, key, field, default, low, high = entry
        if isinstance(default, dict):
            if (default.keys() != {"argument"} or type(default["argument"]) is not int
                    or default["argument"] != used or used >= len(args)
                    or not all(numeric(n, int) for n in (low, args[used], high))
                    or not low <= args[used] <= high):
                raise ValueError(f"{key}: expected the next in-range caller argument")
            default = args[used]
            used += 1
        bound.append((owner, key, field, default, low, high))
    if used != len(args):
        raise ValueError("unused settings provider argument")
    return bound


def capture(jar, row, policy):
    """Record only the selected rules, never provider bytecode or descriptive text."""
    profiles = list(bindings(row, policy))
    reg = Registrations()
    reg.markers = tuple({desc.encode() for _, _, calls in profiles for c in calls.values()
                         for desc in prefixes(c["descriptor"])})

    def visit(kind, name, raw):
        if kind == "class":
            if name.startswith("META-INF/") and any(m in raw for m in reg.markers):
                raise ValueError(f"{name}: review version-specific provider")
            reg(kind, name, raw)

    if Release(jar, visit, normalize=False).sha256 != policy["sha256"]:
        raise ValueError("settings provider digest mismatch")
    methods = next(method_groups([reg], "--settings"))
    parents = {c: base for c, n, base in methods if n == "<type>"}
    groups = {}
    for child, _, calls in profiles:
        call = next(iter(calls.values()))
        desc, factory = call["descriptor"], call["factory"]
        values, closed = configuration(methods, parents, child, desc)
        verify_factory(methods, child, desc, factory, closed)
        for source in calls.values():
            bind_arguments(values, source)
        groups[child] = dict(descriptor=desc, factory=factory, values=values)
    return dict(sha256=policy["sha256"], groups=groups)


def load(port):
    path = safe_path(port / RECEIPT)
    if not path.is_file():
        raise ValueError(f"{path}: expected a reviewed provider receipt")
    return decode(path.read_bytes(), path)[0]


def encode(receipt):
    return (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode()


def resolve(row, policy, proof, native_type):
    sources = list(bindings(row, policy))
    if (not isinstance(proof, dict) or proof.keys() != {"sha256", "groups"}
            or proof["sha256"] != policy["sha256"] or not isinstance(proof["groups"], dict)
            or proof["groups"].keys() != policy["groups"].keys()):
        raise ValueError("missing or mismatched settings provider receipt")
    for child, rules, calls in sources:
        call = next(iter(calls.values()))
        group = proof["groups"][child]
        if (not isinstance(group, dict) or group.keys() != {"descriptor", "factory", "values"}
                or group["descriptor"] != call["descriptor"] or group["factory"] != call["factory"]
                or not isinstance(group["values"], list) or len(group["values"]) != len(rules)):
            raise ValueError(f"{child}: review provider route or parameter count")
        for name, source in calls.items():
            keys, types, parameters, defaults = [], [], [], []
            for entry, rule in zip(bind_arguments(group["values"], source), rules, strict=True):
                if not isinstance(rule, list) or len(rule) not in (2, 4):
                    raise ValueError(f"{child}: expected a parameter and reviewed native bounds")
                owner, key, field, default, low, high = entry
                if rule[1] == "strings":
                    valid = len(rule) == 2 and strings(default) and low is None and high is None
                    bounds = []
                elif rule[1] == "bool":
                    valid = type(default) is bool and low is None and high is None
                    bounds = []
                else:
                    kind = float if rule[1] == "f64" else int
                    valid = all(numeric(n, kind) for n in (default, low, high)) and low <= default <= high
                    bounds = [low, high]
                if (not all(isinstance(s, str) and s for s in (owner, key, field))
                        or not ID.fullmatch(key) or not ID.fullmatch(field) or key != rule[0] or key in keys
                        or any(p["field"] == field for p in parameters) or not valid):
                    raise ValueError(f"{child}: invalid provider key, value or range")
                param = dict(owner=owner, key=key, field=field, bounds=bounds)
                types.append("&[&str]" if rule[1] == "strings" else native_type(param, rule[1:]))
                parameters.append(param)
                keys.append(key)
                defaults.append(default)
            yield name, source | dict(keys=keys, types=types, parameters=parameters, defaults=defaults)
