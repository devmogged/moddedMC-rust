"""Match loader spawn events and complete habitat tests, including their branch targets."""

from collections import defaultdict

from port_classfile import class_members
from port_entities import CATEGORY, ENTITY, HOLDERS, JAVA_SUPPLIER, TYPE, EntityMethods, catalog, declarations
from port_items import method_groups
from port_jar import Release

FORGE = "net/minecraftforge/event/entity/SpawnPlacementRegisterEvent"
NEO = "net/neoforged/neoforge/event/entity/RegisterSpawnPlacementsEvent"
PREDICATE = ENTITY + "SpawnPlacements$SpawnPredicate"
HEIGHT = "net/minecraft/world/level/levelgen/Heightmap$Types"
MONSTER = ENTITY + "monster/Monster"
LEVEL = "net/minecraft/world/level/ServerLevelAccessor"
POS = "net/minecraft/core/BlockPos"
RANDOM = "net/minecraft/util/RandomSource"
FLUID = "net/minecraft/world/level/material/FluidState"
TAG = "net/minecraft/tags/TagKey"
SIGNATURES = {f"(L{TYPE};L{LEVEL};L{ENTITY}{reason};L{POS};L{RANDOM};)Z"
              for reason in ("MobSpawnType", "EntitySpawnReason")}


def boolean_result(body):
    return body[-4:] == [("INT", "1"), ("GOTO", str(len(body) - 1)), ("INT", "0"), ("IRETURN",)]


def roll(tail, reject):
    if (len(tail) == 4 and tail[0] == ("LOAD", "4") and tail[1][0] == "INT"
            and 0 < int(tail[1][1]) <= 2**31 - 1
            and tail[2] in {("INVOKEINTERFACE", RANDOM, name, "(I)I") for name in ("nextInt", "m_188503_")}
            and tail[3] == ("IFNE", reject)):
        return dict(one_in=int(tail[1][1]))
    if (len(tail) == 3 and tail[0] == ("LOAD", "4") and tail[2] == ("IFEQ", reject)
            and tail[1] in {("INVOKEINTERFACE", RANDOM, name, "()Z") for name in ("nextBoolean", "m_188499_")}):
        return dict(coin=True)
    raise ValueError("custom spawn roll")


def registration(event, code, index):
    place = ENTITY + ("SpawnPlacements$Type" if event == FORGE else "SpawnPlacementType")
    op = event + "$Operation"
    register = f"(L{TYPE};L{place};L{HEIGHT};L{PREDICATE};L{op};)V"
    receiver, field, get, cast, location, height, fn, mode, call = code[index-8:index+1]
    owner = field[3][1:-1]
    invoke = "INVOKEINTERFACE" if owner == JAVA_SUPPLIER else "INVOKEVIRTUAL"
    if (receiver != ("LOAD", "0" if code[0] == ("STATIC",) else "1")
            or owner not in {*HOLDERS.values(), JAVA_SUPPLIER}
            or get != (invoke, owner, "get", "()Ljava/lang/Object;") or cast != ("CHECKCAST", TYPE)
            or height != ("GETSTATIC", HEIGHT, "MOTION_BLOCKING_NO_LEAVES", f"L{HEIGHT};")
            or fn[:4] not in {("LAMBDA", name, f"()L{PREDICATE};", "STATIC") for name in ("test", "m_217080_")}
            or fn[6] not in SIGNATURES
            or mode not in {("GETSTATIC", op, action, f"L{op};") for action in ("AND", "REPLACE")}
            or call != ("INVOKEVIRTUAL", event, "register", register)):
        raise ValueError("custom spawn event arguments")
    if (location[:2] != ("GETSTATIC", place if event == FORGE else place + "s")
            or location[3] != f"L{place};"):
        raise ValueError("custom spawn location")
    return location[2], fn[4:], mode[2]


def monster_rule(methods, parents, fn, body):
    # javac may name a subclass as the owner of an inherited static call.
    def monster(target):
        owner, name, signature = target
        if signature != fn[2] or name not in ("checkMonsterSpawnRules", "m_219013_"):
            return False
        return (owner == MONSTER or (parents.get(owner) == MONSTER and target not in methods))

    if monster(fn):
        return {}
    if (body[:5] == [("LOAD", str(i)) for i in range(5)] and len(body) >= 7
            and body[5][0] == "INVOKESTATIC" and monster(body[5][1:])):
        if body[6:] == [("IRETURN",)]:
            return {}
        reject = str(len(body) - 2)
        if body[6] == ("IFEQ", reject) and boolean_result(body):
            return roll(body[7:-4], reject)
    raise ValueError("custom ground predicate")


def water_rule(body):
    # Water tag && y < seaLevel - depth. Every jump must target the false return.
    if len(body) < 17 or not boolean_result(body):
        raise ValueError("custom water predicate")
    reject = str(len(body) - 2)
    if (body[:2] != [("LOAD", "1"), ("LOAD", "3")]
            or body[2] not in {("INVOKEINTERFACE", LEVEL, name, f"(L{POS};)L{FLUID};")
                               for name in ("getFluidState", "m_6425_")}
            or body[3] not in {("GETSTATIC", "net/minecraft/tags/FluidTags", name, f"L{TAG};")
                               for name in ("WATER", "f_13131_")}
            or body[4] not in {("INVOKEVIRTUAL", FLUID, name, f"(L{TAG};)Z") for name in ("is", "m_205070_")}
            or body[5:7] != [("IFEQ", reject), ("LOAD", "3")]
            or body[7] not in {("INVOKEVIRTUAL", POS, name, "()I") for name in ("getY", "m_123342_")}
            or body[8] != ("LOAD", "1")
            or body[9] not in {("INVOKEINTERFACE", LEVEL, name, "()I") for name in ("getSeaLevel", "m_5736_")}
            or body[10][0] != "INT" or not 0 <= int(body[10][1]) <= 4096
            or body[11:13] != [("ISUB",), ("IF_ICMPGE", reject)]):
        raise ValueError("custom water predicate")
    rule = dict(fluid_tag="minecraft:water", below_sea_level=int(body[10][1]))
    tail = body[13:-4]
    return rule | roll(tail, reject) if tail else rule


def analyze(release, methods, entities):
    shadows = class_members(release.hashes).numeric_shadows
    holders = {field: kind for kind, field, _ in declarations(methods)}
    parents = {owner: desc for owner, name, desc in methods if name == "<parent>"}
    placements = defaultdict(list)
    unresolved = []
    for key, code in methods.items():
        event = key[2][2:-3]
        if event not in (FORGE, NEO) or key[2] != f"(L{event};)V":
            continue
        shadowed_event = key[0] in shadows
        if shadowed_event:
            # The base handler cannot establish the complete registration set.
            unresolved.append(dict(event=key, reason="version-specific spawn event"))
        if (code[-1:] != [("RETURN",)] or any(op[0].startswith("IF") or op[0] in
                ("GOTO", "GOTO_W", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW", "RETURN")
                for op in code[:-1])):
            unresolved.append(dict(event=key, reason="conditional or unreadable event"))
            continue
        for index, op in enumerate(code):
            if op[:3] != ("INVOKEVIRTUAL", event, "register"):
                continue
            field = code[index-7] if index >= 9 else ()
            mob = holders.get(field[1:]) if field and field[0] == "GETSTATIC" else None
            if not mob:
                unresolved.append(dict(event=key, reason="unresolved entity holder"))
                continue
            row = dict(event=key, holder=field[1:], event_sha256=release.hashes.get(("class", key[0] + ".class")))
            placements[mob].append(row)
            if code[index-2][0] == "LAMBDA":
                fn = code[index-2][4:]
                row.update(predicate=fn, predicate_sha256=release.hashes.get(("class", fn[0] + ".class")))
            try:
                location, fn, operation = registration(event, code, index)
                row.update(location=location, operation=operation)
                if shadowed_event:
                    raise ValueError("version-specific spawn event")
                if fn[0] in shadows:
                    raise ValueError("version-specific spawn predicate")
                entity = entities.get(mob)
                if not entity:
                    raise ValueError("unresolved entity properties")
                if any(opt[0] == "immuneTo" for opt in entity["options"]):
                    raise ValueError("block immunity needs a reviewed placement")
                body = methods.get(fn, [])
                if body and body[0] != ("STATIC",):
                    raise ValueError("unreadable predicate")
                if location == "ON_GROUND":
                    if any(opt[0] in ("fireImmune", "m_20719_") for opt in entity["options"]):
                        raise ValueError("fire-immune floor rules")
                    extra = monster_rule(methods, parents, fn, body[1:])
                    row["rule"] = dict(location="on_ground_default_mob", carrier_rules=False, monster_dark=True, **extra)
                elif location == "IN_WATER":
                    row["rule"] = dict(location="in_water", carrier_rules=False, **water_rule(body[1:]))
                else:
                    raise ValueError("unsupported spawn location")
            except ValueError as error:
                row["review"] = str(error)
    suggestions, review = {}, {}
    for mob, rows in placements.items():
        if len(rows) != 1 or unresolved:
            review[mob] = "multiple placements or unresolved event"
        elif "rule" not in rows[0]:
            review[mob] = rows[0]["review"]
        else:
            suggestions[mob] = rows[0]["rule"]
    categories = {mob: entity["category"].removeprefix(CATEGORY + ".").lower()
                  for mob, entity in entities.items() if entity["category"].startswith(CATEGORY + ".")}
    return dict(placements=placements, suggestions=suggestions, review=review, unresolved=unresolved, categories=categories)


def scan(path):
    visitor = EntityMethods()
    release = Release(path, visitor, normalize=False)
    methods, = method_groups([visitor], "--entities")
    return release, analyze(release, methods, catalog(methods)["supported"])
