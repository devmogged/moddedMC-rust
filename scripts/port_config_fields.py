"""Direct primitive configuration defaults, independent of the module declaring them."""

import math
import re
from collections import Counter

from port_items import Registrations, method_groups
from port_jar import Release

ANNOTATIONS = ("Lorg/violetmoon/zeta/config/Config;",)
MARKERS = tuple(item.encode() for item in ANNOTATIONS) + (b"Lme/shedaniel/autoconfig/annotation/Config;",)
AUTO_TYPES = {"Z": "bool", "I": "i32", "F": "f32", "D": "f64"}


class FieldWriters(Registrations):
    markers = (b"",)

    def __init__(self, names):
        super().__init__()
        if not 1 <= len(names) <= 1024:
            raise ValueError("expected a bounded set of annotated setting names")
        self.names = tuple(name.encode() for name in sorted(names))
        # Every field reference and setter handle needs an exact CONSTANT_Utf8 name.
        # The reader emits ASCII symbols. Search their length-prefixed entries in one pass.
        self.pattern = re.compile(b"|".join(re.escape(b"\x01" + len(n).to_bytes(2, "big") + n)
                                           for n in self.names))

    def wants_release_member(self, kind, name):
        return kind == "class"

    def __call__(self, kind, name, raw):
        if kind != "class":
            return
        if name.startswith("META-INF/") and any(marker in raw for marker in self.names):
            raise ValueError(f"{name}: review version-specific settings writer")
        if self.pattern.search(raw):
            super().__call__(kind, name, raw)


def references(jar, digest, names):
    """A helper can use a subclass owner. Count all writes to each name and descriptor."""
    refs = FieldWriters(names)
    if Release.visit_members(jar, refs).sha256 != digest:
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
    literal_kind = {"D": "DOUBLE", "F": "FLOAT"}.get(kind, "INT")
    if (end < 2 or code[end - 1][0] != literal_kind
            or storage == "INSTANCE" and (end < 3 or code[end - 2] != ("LOAD", "0"))):
        raise ValueError("expected literal default on this field")
    operand = (int if literal_kind == "INT" else float)(code[end - 1][1])
    if not math.isfinite(operand):
        raise ValueError("expected a finite default")
    if kind == "Z":
        if operand not in (0, 1):
            raise ValueError("expected a literal boolean")
        operand = bool(operand)
    return dict(storage=storage, descriptor=kind, operand=operand)


def declared_autoconfig_ui(methods, owner, row):
    """Report explicit GUI annotation operands separately from admitted native defaults."""
    if "auto_config" not in row:
        return {}
    declarations = methods.get((owner, "<auto-config-ui>", "-"), [])
    counts = Counter(op[0] for op in declarations if op)
    result = {}
    for op in declarations:
        if len(op) not in (4, 5):
            continue
        name, kind, lower, upper, *category = op
        value = row["literals"].get(name)
        if (counts[name] != 1 or kind != "I" or name in row["review"] or not value
                or value["storage"] != "INSTANCE" or value["descriptor"] != "I"):
            continue
        if any(not re.fullmatch(r"-?(?:0|[1-9][0-9]{0,9})", n) for n in (lower, upper)):
            continue
        low, high = int(lower), int(upper)
        if not -(2**31) <= low <= high < 2**31:
            continue
        if category and not re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}", category[0]):
            continue
        metadata = dict(annotation="Lme/shedaniel/autoconfig/annotation/ConfigEntry$BoundedDiscrete;",
                        bounds=[low, high])
        if category:
            metadata.update(category=category[0],
                            category_annotation="Lme/shedaniel/autoconfig/annotation/ConfigEntry$Category;")
        result[name] = metadata
    return result


def profiles(jar, digest, annotated):
    if not annotated.classes:
        return {}
    methods = next(method_groups([annotated], "--config-fields"))
    fields = [(owner, storage, name, kind, model)
              for (owner, method, model), body in methods.items() if method == "<config>"
              for storage, name, kind, annotation in body
              if name != "?" and (annotation in ANNOTATIONS and kind in {"Z", "I"}
                                   or annotation == "AUTO_CONFIG" and model != "-" and len(kind) == 1)]
    if not fields:
        return {}
    writes = references(jar, digest, {name for _, _, name, _, _ in fields})
    constructors = Counter(owner for owner, name, _ in methods if name == "<init>")
    result = {}
    for owner, storage, name, kind, model in fields:
        row = result.setdefault(owner, dict(descriptor="annotated", groups={}, forwarded={}, values={},
                                            initializers={}, literals={}, review={}))
        if model != "-":
            row["auto_config"] = model
        try:
            if model != "-" and kind not in AUTO_TYPES:
                raise ValueError(f"unsupported AutoConfig primitive {kind}")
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
    for owner, row in result.items():
        if ui := declared_autoconfig_ui(methods, owner, row):
            row["declared_autoconfig_ui"] = ui
    return result


def select(row, fields, limits):
    """Bounds are reviewed consumer limits, not a claim about the Java config UI."""
    for name, rule in fields.items():
        value = row.get("literals", {}).get(name)
        if not value:
            reason = row["review"].get(name, {}).get("reason", "missing annotated setting")
            raise ValueError(f"{name}: {reason}")
        operand = value["operand"]
        descriptor = f"{value['storage']}:{value['descriptor']}"
        if "auto_config" in row:
            if rule != [AUTO_TYPES[value["descriptor"]]]:
                raise ValueError(f"{name}: expected the declared AutoConfig primitive type")
            descriptor = f"AutoConfig:{row['auto_config']}:{descriptor}"
        elif value["descriptor"] == "Z":
            if rule != ["bool"]:
                raise ValueError(f"{name}: review boolean setting")
        elif (not isinstance(rule, list) or len(rule) != 3 or not isinstance(rule[0], str)
              or not all(type(n) is int for n in rule[1:])
              or not 0 <= rule[1] <= operand <= rule[2] <= limits.get(rule[0], -1)):
            raise ValueError(f"{name}: default outside reviewed limits")
        yield name, dict(group=None, keys=[name], types=[rule[0]], defaults=[operand], descriptor=descriptor)
