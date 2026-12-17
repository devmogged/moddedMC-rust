"""Review-only absent-component defaults returned by a whole ItemStack getter."""

from collections import defaultdict
import hashlib

from port_factory_named_sources import HOLDER, SUPPLIER
from port_factory_receivers import ClassIndex, MAX_CLASSES, MAX_RECEIVER_CLASS

STACK = "net/minecraft/world/item/ItemStack"
GET = ("INVOKEVIRTUAL", STACK, "getOrDefault", f"({SUPPLIER}Ljava/lang/Object;)Ljava/lang/Object;")
SCALARS = {"Z": ("java/lang/Boolean", "booleanValue"), "I": ("java/lang/Integer", "intValue")}


def absent_default(method, code, fields):
    """Reject mutators, computed defaults, fallback branches and non-argument receivers."""
    if len(code) != 9:
        return
    static, load, field, literal, box, lookup, cast, unbox, end = code
    desc = method[2]
    scalar = desc[-1:]
    if (scalar not in SCALARS or desc != f"(L{STACK};){scalar}"
            or static not in (("STATIC",), ("INSTANCE",))
            or load != ("LOAD", "0" if static == ("STATIC",) else "1")
            or field[0] != "GETSTATIC" or field[1:] not in fields or field[3] not in (SUPPLIER, HOLDER)
            or literal[0] != "INT" or lookup != GET or end != ("IRETURN",)):
        return
    boxed, value = SCALARS[scalar]
    if (box, cast, unbox) != (("INVOKESTATIC", boxed, "valueOf", f"({scalar})L{boxed};"),
                              ("CHECKCAST", boxed), ("INVOKEVIRTUAL", boxed, value, "()" + scalar)):
        return
    if scalar == "Z" and literal[1] not in ("0", "1"):
        return
    fallback = literal[1] == "1" if scalar == "Z" else int(literal[1])
    return field[1:], fallback


def attach(archive, release, rows):
    direct = defaultdict(list)
    for row in rows:
        if row.get("registration") == "neoforge_deferred_register":
            direct[row["field"]].append(row)
    if not direct:
        return
    owners = tuple(field.encode() for field in sorted({key[0] for key in direct}))
    candidates = set()
    for member in archive.infolist():
        path = member.filename
        if not path.endswith(".class") or path.startswith("META-INF/") or member.file_size > MAX_RECEIVER_CLASS:
            continue
        raw = archive.read(member)
        if b"getOrDefault" in raw and STACK.encode() in raw and any(owner in raw for owner in owners):
            if hashlib.sha256(raw).hexdigest() != release.hashes.get(("class", path)):
                raise ValueError("release changed during component getter analysis")
            candidates.add(path[:-6])
    if not candidates or len(candidates) > 2 * MAX_CLASSES:
        return
    selected = sorted(candidates)
    for offset in range(0, len(selected), MAX_CLASSES):
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.add(selected[offset:offset + MAX_CLASSES])
        for method, code in sorted(index.tables["--tables"].items()):
            if result := absent_default(method, code, direct):
                field, value = result
                for row in direct[field]:
                    row.setdefault("literal_read_defaults", []).append(dict(
                        method=method, absent=value, source=release.hashes["class", method[0] + ".class"]))
