"""Direct primitive configuration defaults, independent of the module declaring them."""

from collections import Counter

from port_items import Registrations, method_groups
from port_jar import Release

ANNOTATIONS = ("Lorg/violetmoon/zeta/config/Config;",)
MARKERS = tuple(item.encode() for item in ANNOTATIONS)


def references(jar, digest, names):
    """A helper can use a subclass owner. Count all writes to each name and descriptor."""
    if len(names) > 1024:
        raise ValueError("too many annotated setting names")
    refs = Registrations()
    refs.markers = tuple(name.encode() for name in sorted(names))

    def visit(kind, name, raw):
        if kind != "class":
            return
        if name.startswith("META-INF/") and any(marker in raw for marker in refs.markers):
            raise ValueError(f"{name}: review version-specific settings writer")
        refs(kind, name, raw)

    if Release(jar, visit, normalize=False).sha256 != digest:
        raise ValueError("release changed during configuration writer analysis")
    index = next(method_groups([refs], "--config-writes"))
    return Counter(op[2:] for (_, method, _), body in index.items() if method == "<writes>" for op in body)


def literal(code, owner, storage, name, kind, writes):
    """Pin the assigning method and exact operand; a nearby constant is not evidence."""
    if (not code or code[0] != (storage,) or code[-1] != ("RETURN",)
            or any(op[0].startswith(("IF", "GOTO", "JSR")) or op[0] in {
                "RETURN", "ATHROW", "RET", "TABLESWITCH", "LOOKUPSWITCH"
            } for op in code[:-1])):
        raise ValueError("missing or conditional initializer")
    if writes[name, kind] != 1:
        raise ValueError("missing or ambiguous annotated setting writer")
    store = "PUTSTATIC" if storage == "STATIC" else "PUTFIELD"
    target = (store, owner, name, kind)
    if target not in code:
        raise ValueError("not assigned by the declaring initializer")
    end = code.index(target)
    if (end < 2 or code[end - 1][0] != "INT"
            or storage == "INSTANCE" and (end < 3 or code[end - 2] != ("LOAD", "0"))):
        raise ValueError("expected literal default on this field")
    operand = int(code[end - 1][1])
    if kind == "Z":
        if operand not in (0, 1):
            raise ValueError("expected a literal boolean")
        operand = bool(operand)
    return dict(storage=storage, descriptor=kind, operand=operand)


def profiles(jar, digest, annotated):
    if not annotated.classes:
        return {}
    methods = next(method_groups([annotated], "--config-fields"))
    fields = [(owner, storage, name, kind)
              for (owner, method, _), body in methods.items() if method == "<config>"
              for storage, name, kind, annotation in body
              if annotation in ANNOTATIONS and kind in {"Z", "I"} and name != "?"]
    if not fields:
        return {}
    writes = references(jar, digest, {name for _, _, name, _ in fields})
    constructors = Counter(owner for owner, name, _ in methods if name == "<init>")
    result = {}
    for owner, storage, name, kind in fields:
        row = result.setdefault(owner, dict(descriptor="annotated", groups={}, forwarded={}, values={},
                                            initializers={}, literals={}, review={}))
        try:
            if name in row["literals"] or name in row["review"]:
                row["literals"].pop(name, None)
                raise ValueError("duplicate annotated name")
            if storage == "INSTANCE" and constructors[owner] != 1:
                raise ValueError("ambiguous constructor")
            method = "<clinit>" if storage == "STATIC" else "<init>"
            code = methods.get((owner, method, "()V"))
            row["literals"][name] = literal(code, owner, storage, name, kind, writes)
        except ValueError as error:
            row["review"][name] = dict(type=kind, reason=str(error))
    return result


def select(row, fields, limits):
    """Bounds are reviewed consumer limits, not a claim about the Java config UI."""
    for name, rule in fields.items():
        value = row.get("literals", {}).get(name)
        if not value:
            reason = row["review"].get(name, {}).get("reason", "missing annotated setting")
            raise ValueError(f"{name}: {reason}")
        operand = value["operand"]
        if value["descriptor"] == "Z":
            if rule != ["bool"]:
                raise ValueError(f"{name}: review boolean setting")
        elif (not isinstance(rule, list) or len(rule) != 3 or not isinstance(rule[0], str)
              or not all(type(n) is int for n in rule[1:])
              or not 0 <= rule[1] <= operand <= rule[2] <= limits.get(rule[0], -1)):
            raise ValueError(f"{name}: default outside reviewed limits")
        yield name, dict(group=None, keys=[name], types=[rule[0]], defaults=[operand],
                         descriptor=f"{value['storage']}:{value['descriptor']}")
