"""Conservative reader for literal villager item-set and food-point additions.

This recognizes the straight-line Mojang-mapped Guava/HashMap setup pattern.
It reports declared table entries, not runtime registration after other mods.
"""
from dataclasses import dataclass
import hashlib
from pathlib import Path
import re
import zipfile

import port_items
from port_classfile import CLASS_OWNER, index_class_members
from port_jar import MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL, _release_stamp

VILLAGER = "net/minecraft/world/entity/npc/Villager"
ITEM = "net/minecraft/world/item/Item"
MAX_PICKUPS = 256
MAX_NUTRITION = 64
KEY = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")


@dataclass(frozen=True)
class SelectedRelease:
    source_path: Path
    sha256: str


def selected_classes(path, digest, owners):
    """Read only selected top-level classes from a pinned, unchanged release.

    No JVM loader, external resolution, or unrelated archive member payload.
    """
    if (not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest)
            or not isinstance(owners, (tuple, list)) or not 1 <= len(owners) <= 16
            or any(not isinstance(owner, str) or not CLASS_OWNER.fullmatch(owner) for owner in owners)
            or len(set(owners)) != len(owners)):
        raise ValueError("invalid pinned digest or class selection")
    path = Path(path)
    wanted = {owner + ".class" for owner in owners}
    reader = port_items.Registrations()
    reader.markers = (b"",)
    with path.open("rb") as source:
        stamp = _release_stamp(source)
        if hashlib.file_digest(source, "sha256").hexdigest() != digest or _release_stamp(source) != stamp:
            raise ValueError("expected the pinned release before analysis")
        source.seek(0)
        with zipfile.ZipFile(source) as archive:
            infos = archive.infolist()
            if len(infos) > MAX_ENTRIES or sum(info.file_size for info in infos) > MAX_TOTAL:
                raise ValueError("release exceeds import limits")
            members = {}
            paths = []
            for info in infos:
                if info.is_dir():
                    continue
                name = info.orig_filename
                if (name != info.filename or len(name) > 1024 or "\0" in name or "\\" in name
                        or info.file_size > MAX_MEMBER or name in members):
                    raise ValueError("invalid or duplicate release member")
                members[name] = info
                if name.endswith(".class"):
                    paths.append(name)
            if set(owners) & index_class_members(paths, ()).conservative_shadows:
                raise ValueError("versioned class selection requires separate review")
            if wanted - members.keys():
                raise ValueError("missing selected release class")
            for name in sorted(wanted):
                reader("class", name, archive.read(members[name]))
        source.seek(0)
        if hashlib.file_digest(source, "sha256").hexdigest() != digest or _release_stamp(source) != stamp:
            raise ValueError("pinned release changed during analysis")
    return SelectedRelease(path, digest), reader


def additions(code, fields):
    """Read the complete reviewed straight-line literal set + map update."""
    index = 0

    def take(*ops):
        nonlocal index
        if list(code[index:index + len(ops)]) != list(ops):
            raise ValueError("villager setup changed; review the source")
        index += len(ops)

    def next_op():
        return code[index] if index < len(code) else ()

    def literal(maximum):
        op = next_op()
        if (len(op) != 2 or op[0] != "INT" or not re.fullmatch(r"[1-9][0-9]{0,8}", op[1])
                or not 1 <= int(op[1]) <= maximum):
            raise ValueError("unsupported literal villager count")
        take(op)
        return int(op[1])

    def item():
        field = next_op()
        name = fields.get(field)
        if not isinstance(name, str) or len(name) > 256 or not KEY.fullmatch(name):
            raise ValueError("unresolved item supplier")
        take(field, ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;"),
             ("CHECKCAST", ITEM))
        return name

    take(("STATIC",))
    count = literal(MAX_PICKUPS)
    take(("ARRAY", ITEM))
    diet = {}
    for ordinal in range(count):
        take(("DUP",), ("INT", str(ordinal)))
        name = item()
        if name in diet:
            raise ValueError("duplicate villager pickup item")
        diet[name] = None
        take(("AASTORE",))
    take(("INVOKESTATIC", "com/google/common/collect/Sets", "newHashSet", "([Ljava/lang/Object;)Ljava/util/HashSet;"),
         ("STORE", "0"), ("LOAD", "0"), ("GETSTATIC", VILLAGER, "WANTED_ITEMS", "Ljava/util/Set;"),
         ("INVOKEINTERFACE", "java/util/Set", "addAll", "(Ljava/util/Collection;)Z"), ("POP",), ("LOAD", "0"),
         ("INVOKESTATIC", "com/google/common/collect/ImmutableSet", "copyOf",
          "(Ljava/util/Collection;)Lcom/google/common/collect/ImmutableSet;"),
         ("PUTSTATIC", VILLAGER, "WANTED_ITEMS", "Ljava/util/Set;"),
         ("NEW", "java/util/HashMap"), ("DUP",), ("INVOKESPECIAL", "java/util/HashMap", "<init>", "()V"),
         ("STORE", "1"))
    closing = (("LOAD", "1"), ("GETSTATIC", VILLAGER, "FOOD_POINTS", "Ljava/util/Map;"),
               ("INVOKEVIRTUAL", "java/util/HashMap", "putAll", "(Ljava/util/Map;)V"),
               ("LOAD", "1"), ("INVOKESTATIC", "com/google/common/collect/ImmutableMap", "copyOf",
                               "(Ljava/util/Map;)Lcom/google/common/collect/ImmutableMap;"),
               ("PUTSTATIC", VILLAGER, "FOOD_POINTS", "Ljava/util/Map;"), ("RETURN",))
    for _ in range(count):
        if tuple(code[index:index + 2]) == closing[:2]:
            break
        take(("LOAD", "1"))
        key = item()
        if key not in diet or diet[key] is not None:
            raise ValueError("ambiguous villager food points")
        diet[key] = {"nutrition": literal(MAX_NUTRITION)}
        take(("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
             ("INVOKEVIRTUAL", "java/util/HashMap", "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"),
             ("POP",))
    take(*closing)
    if index != len(code):
        raise ValueError("unexpected trailing setup")
    return diet
