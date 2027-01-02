"""Translate direct Java goal registrations into reviewed native SDK calls."""

import json
import math
import re
import struct
from collections import Counter

import port_goal_bindings
import port_goal_checks
import port_goal_dispatch
import port_tempt
from port_classfile import class_members
from port_items import MAX_REGISTRATION_BYTES, method_groups
from port_jar import Release, changed_files, decode, lang, write_files
from port_spawns import resource

AI = "net/minecraft/world/entity/ai/goal/"
ENTITY = "net/minecraft/world/entity/"
SELECTOR = AI + "GoalSelector"


class GoalMethods:
    def __init__(self):
        self.classes = bytearray()
        self.paths = set()
        self.names = set()
        self.lang_bytes = 0

    LANG = re.compile(r"assets/([a-z0-9_.-]+)/lang/en_us\.json")

    def wants_release_member(self, kind, name):
        # Only an optional warm visitor filter; the complete release was
        # already hashed. Keep every actual non-versioned class for marker
        # inspection and every language row the cold visitor consumes.
        return ((kind == "class" and not name.startswith("META-INF/"))
                or (kind == "assets" and GoalMethods.LANG.fullmatch(name) is not None))

    def __call__(self, kind, name, raw):
        if kind == "assets" and (match := GoalMethods.LANG.fullmatch(name)):
            self.lang_bytes += len(raw)
            namespace = match[1]
            prefix = f"entity.{namespace}."
            for key, value in lang(raw, name).items():
                if isinstance(value, str) and key.startswith(prefix):
                    self.names.add(namespace + ":" + key[len(prefix):])
        if (kind != "class" or name.startswith("META-INF/")
                or not (b"Goal" in raw or b"m_8099_" in raw
                        or b"net/minecraft/world/entity/ai/navigation/WaterBoundPathNavigation" in raw
                        or b"Lnet/minecraft/world/entity/ai/control/MoveControl;" in raw
                        or b"(Lnet/minecraft/world/phys/Vec3;)V" in raw and (b"travel" in raw or b"m_7023_" in raw)
                        or b"/registries/DeferredRegister" in raw or b"isFood" in raw or b"m_6898_" in raw
                        or b"canTargetItem" in raw or b"onGetItem" in raw or b"TamableAnimal" in raw
                        or b"getBreedOffspring" in raw or b"m_142606_" in raw
                        or b"(Ljava/lang/String;)Lnet/minecraft/tags/TagKey;" in raw
                        or b"Lnet/minecraft/tags/TagKey;" in raw and b"<clinit>" in raw)):
            return
        if len(self.classes) + 4 + len(raw) > MAX_REGISTRATION_BYTES:
            raise ValueError("goal classes exceed 64 MiB")
        self.classes.extend(struct.pack(">I", len(raw)))
        self.classes.extend(raw)
        self.paths.add(name.removesuffix(".class"))

# Each row specifies the vanilla constructor's exact argument types after the owner.
# Subclasses and extra arguments can change timing, targeting or movement.
MOB = "L" + ENTITY + "Mob;"
PATHFINDER = "L" + ENTITY + "PathfinderMob;"
TAME = "L" + ENTITY + "TamableAnimal;"
ANIMAL = "L" + ENTITY + "animal/Animal;"
PLAYER = "L" + ENTITY + "player/Player;"
CLASS = "Ljava/lang/Class;"
EMPTY_CLASSES = [("INT", "0"), ("ANEWARRAY", "java/lang/Class")]
PREDICATE = "Ljava/util/function/Predicate;"
NEAREST = "target/NearestAttackableTargetGoal"
# The host matches exact vanilla types, not Java superclasses or logical mobs
# that happen to use the same carrier.
TARGETS = {
    PLAYER: "minecraft:player",
    "L" + ENTITY + "animal/IronGolem;": "minecraft:iron_golem",
    "L" + ENTITY + "animal/SnowGolem;": "minecraft:snow_golem",
    "L" + ENTITY + "monster/Husk;": "minecraft:husk",
}
BOOL = {("INT", "0"): False, ("INT", "1"): True}
TAG_KEY = "Lnet/minecraft/tags/TagKey;"
SIGNATURES = {
    "FloatGoal": MOB,
    "TryFindWaterGoal": PATHFINDER,
    "TryFindLiquidGoal": PATHFINDER + TAG_KEY,
    "RandomLookAroundGoal": MOB,
    "LookAtPlayerGoal": MOB + CLASS + "F",
    "SitWhenOrderedToGoal": TAME,
    "LeapAtTargetGoal": MOB + "F",
    "FollowOwnerGoal": TAME + "DFF",
    "MeleeAttackGoal": PATHFINDER + "DZ",
    "target/OwnerHurtByTargetGoal": TAME,
    "target/OwnerHurtTargetGoal": TAME,
    "target/HurtByTargetGoal": PATHFINDER + "[" + CLASS,
    "PanicGoal": PATHFINDER + "D",
    "WaterAvoidingRandomStrollGoal": PATHFINDER + "D",
    "RandomStrollGoal": (PATHFINDER + "D", PATHFINDER + "DI"),
    NEAREST: tuple(MOB + CLASS + suffix for suffix in ("Z", "ZZ", "Z" + PREDICATE, "IZZ" + PREDICATE)),
    "RandomSwimmingGoal": PATHFINDER + "DI",
    "MoveTowardsRestrictionGoal": PATHFINDER + "D",
    "FollowParentGoal": ANIMAL + "D",
    "BreedGoal": ANIMAL + "D",
    "TemptGoal": tuple(PATHFINDER + "D" + ty + "Z" for ty in (port_tempt.INGREDIENT_TYPE, PREDICATE)),
}
SIMPLE = {"FloatGoal": "Swim", "TryFindWaterGoal": "TryFindWater", "RandomLookAroundGoal": "LookAround",
          "SitWhenOrderedToGoal": "SitWhenOrderedTo", "target/OwnerHurtByTargetGoal": "OwnerHurtByTarget",
          "target/OwnerHurtTargetGoal": "OwnerHurtTarget"}
NAVIGATION = {"PanicGoal": "ESCAPE_DANGER", "WaterAvoidingRandomStrollGoal": "WATER_AVOIDING_WANDER",
              "RandomStrollGoal": "WANDER", "MoveTowardsRestrictionGoal": "MOVE_TOWARDS_RESTRICTION",
              "FollowParentGoal": "FOLLOW_PARENT"}
SELECTORS = {"goalSelector": "goals", "f_21345_": "goals", "targetSelector": "targets", "f_21346_": "targets"}
ADD = {("INVOKEVIRTUAL", SELECTOR, name, f"(IL{AI}Goal;)V") for name in ("addGoal", "m_25352_")}


def positive(op, literal):
    return op[0] == literal and float(op[1]) > 0


def nearest_flags(flags, signature):
    # The shorter vanilla constructors pass 10, mustSee, false, null.
    interval = 10
    if signature.endswith(PREDICATE):
        if not flags or flags[-1] != ("ACONST_NULL",):
            return None
        flags = flags[:-1]
    if signature.endswith("IZZ" + PREDICATE):
        if (not flags or len(flags[0]) != 2 or flags[0][0] != "INT"
                or not re.fullmatch(r"[0-9]{1,5}", flags[0][1])):
            return None
        interval = int(flags[0][1])
        if not 0 <= interval <= 65535:
            return None
        flags = flags[1:]
    flag_count = 2 if signature.removesuffix(PREDICATE).endswith("ZZ") else 1
    if len(flags) != flag_count or any(flag not in BOOL for flag in flags):
        return None
    return dict(check_interval=interval, check_visibility=BOOL[flags[0]],
                check_can_navigate=len(flags) == 2 and BOOL[flags[1]])


def class_literal(op):
    if len(op) == 2 and op[0] == "CLASS" and re.fullmatch(r"L[A-Za-z0-9_$]+(?:/[A-Za-z0-9_$]+)*;", op[1]):
        return op[1]
    return None


def nearest(args, signature):
    if (args and (target := TARGETS.get(class_literal(args[0])))
            and (flags := nearest_flags(args[1:], signature))):
        return dict(nearest=target, **flags)
    return None


def avoidance_operand(body):
    """Keep the exact overload and ordered values, not a binding to a native goal."""
    descriptor = f"({PATHFINDER}{CLASS}FDD)V"
    if (len(body) != 5 or body[-1] != ("INVOKESPECIAL", AI + "AvoidEntityGoal", "<init>", descriptor)
            or not (target := class_literal(body[0]))
            or any(len(op) != 2 or op[0] != kind for op, kind in zip(body[1:4], ("FLOAT", "DOUBLE", "DOUBLE")))):
        return None
    try:
        values = [float(op[1]) for op in body[1:4]]
    except ValueError:
        return None
    if not all(math.isfinite(v) and v > 0 for v in values):
        return None
    return dict(descriptor=descriptor, target=target, distance=values[0], speeds=values[1:])


def arguments(name, args, alert, signature, items):
    """Return a typed SDK operation. Values come only from literal JVM instructions."""
    if name == NEAREST:
        return nearest(args, signature)
    if name in SIMPLE and not args:
        return dict(native=SIMPLE[name])
    if name == "TryFindLiquidGoal" and args == [("GETSTATIC", "net/minecraft/tags/FluidTags", "WATER", TAG_KEY)]:
        return dict(native="TryFindWater")
    if name == "LookAtPlayerGoal" and len(args) == 2 and args[0] == ("CLASS", PLAYER) and positive(args[1], "FLOAT"):
        return dict(native="LookAt", target="minecraft:player", range=float(args[1][1]))
    if name == "LeapAtTargetGoal" and len(args) == 1 and positive(args[0], "FLOAT"):
        return dict(native="LeapAtTarget", motion=float(args[0][1]))
    if name == "target/HurtByTargetGoal" and args == EMPTY_CLASSES:
        return dict(native="Revenge", alert_others=alert)
    if not args or not positive(args[0], "DOUBLE"):
        return None
    speed = float(args[0][1])
    if name == "TemptGoal" and args[-1] in BOOL:
        if values := port_tempt.ingredient(args[1:-1], items):
            return dict(tempt=values, speed=speed, can_scare=BOOL[args[-1]])
    if name == "FollowOwnerGoal" and len(args) == 3 and positive(args[1], "FLOAT") and args[2][0] == "FLOAT":
        start, stop = float(args[1][1]), float(args[2][1])
        if 0 <= stop < start:
            return dict(native="FollowOwner", speed=speed, start=start, stop=stop)
    if name == "MeleeAttackGoal" and len(args) == 2 and args[1] in BOOL:
        return dict(native="MeleeAttack", speed=speed, long_memory=BOOL[args[1]])
    if name == "RandomStrollGoal" and signature == PATHFINDER + "DI":
        if len(args) == 2 and positive(args[1], "INT"):
            return dict(stroll=int(args[1][1]), speed=speed)
        return None
    if name in NAVIGATION and len(args) == 1:
        return dict(navigation=NAVIGATION[name], speed=speed)
    if name == "RandomSwimmingGoal" and len(args) == 2 and positive(args[1], "INT"):
        return dict(swimming=int(args[1][1]), speed=speed)
    if name == "BreedGoal" and len(args) == 1:
        return dict(breeding=True, speed=speed)
    return None


def target_plans(row):
    """Find a strict player priority and the next eligible class in a quiet, open arena."""
    plans = {}
    for kind, entity in row.get("entities", {}).get("supported", {}).items():
        owner = entity["class"]
        goals = row["classes"].get(owner, [])
        targets = [g for g in goals if g.get("selector") == "targets"]
        if not any(g.get("constructor") == AI + NEAREST for g in targets):
            continue
        ranked = sorted((dict(priority=g["priority"], **g["sdk"]) for g in targets
                         if g.get("sdk", {}).get("nearest")), key=lambda g: g["priority"])
        plan = plans[kind] = dict(owner=owner, targets=ranked)
        if (any("selector" not in g for g in goals)
                or any("nearest" not in g.get("sdk", {}) and g.get("sdk", {}).get("native") != "Revenge"
                       for g in targets)):
            plan["review"] = "indirect setup, custom target or unresolved predicate"
        elif len({g["nearest"] for g in ranked}) != len(ranked):
            plan["review"] = "repeated target class"
        elif len({g["priority"] for g in ranked}) != len(ranked):
            plan["review"] = "tied target priorities"
        elif not ranked or ranked[0]["nearest"] != "minecraft:player":
            plan["review"] = "no primary player target"
        elif any(g["check_interval"] > 10 or g["check_can_navigate"] for g in ranked):
            plan["review"] = "long interval or reachability predicate"
        else:
            plan["fallback"] = ranked[1]["nearest"] if len(ranked) > 1 else None
            # Ranking drives the scenario. Registration still follows the exact source order.
            plan["draft"] = {"class": owner, "goals": [g["constructor"].removeprefix(AI) for g in targets]}
    return plans


def registration(owner, code, items):
    field = code[1]
    selector = SELECTORS[field[2]]
    new = next((op[1] for op in code if op[0] == "NEW"), None)
    row = dict(selector=selector, constructor=new)
    if (len(code) < 8 or field[1] != owner or code[2][0] != "INT" or not 0 <= int(code[2][1]) <= 255
            or not new or code[3:6] != [("NEW", new), ("DUP",), ("ALOAD_0",)]):
        return dict(row, review="indirect goal or priority")
    row["priority"] = int(code[2][1])
    name = new.removeprefix(AI)
    if not new.startswith(AI) or name not in SIGNATURES:
        # Keep avoidance outside SIGNATURES: that table also gates policy selection.
        if new == AI + "AvoidEntityGoal" and selector == "goals" and (operand := avoidance_operand(code[6:-1])):
            row["class_operand"] = operand
        if not new.startswith(AI) and (args := port_goal_bindings.literal(new, code[6:-1], owner)):
            row["literal"] = args
        # Keep the constructor descriptor only for calls passing the mob itself,
        # including the implicit outer instance of a non-static member class.
        if not new.startswith(AI) and code[6:-2] in ([], [("ALOAD_0",)]):
            descriptor = "(" + ("L" + owner + ";") * (len(code) - 7) + ")V"
            if code[-2] == ("INVOKESPECIAL", new, "<init>", descriptor):
                row["init"] = descriptor
        return dict(row, review="custom or unsupported goal")
    if name.startswith("target/") != (selector == "targets"):
        return dict(row, review="nonstandard selector")
    signatures = SIGNATURES[name]
    if isinstance(signatures, str):
        signatures = (signatures,)
    body = code[6:-1]
    alert = False
    if name == "target/HurtByTargetGoal" and len(body) >= 4:
        if body[-3:-1] == EMPTY_CLASSES and body[-1] in {
            ("INVOKEVIRTUAL", new, m, "([" + CLASS + ")L" + new + ";")
            for m in ("setAlertOthers", "m_26044_")
        }:
            body = body[:-3]
            alert = True
    signature = next((s for s in signatures if body and body[-1] == ("INVOKESPECIAL", new, "<init>", f"({s})V")), None)
    if signature is None:
        return dict(row, review="nonstandard constructor or chained calls")
    if (name == "TemptGoal" and signature == PATHFINDER + "D" + port_tempt.INGREDIENT_TYPE + "Z"
            and len(body) >= 4 and positive(body[0], "DOUBLE") and body[-2] in BOOL
            and (fields := port_tempt.tag_fields(body[1:-2]))):
        return dict(row, tag_goal=dict(fields=fields, speed=float(body[0][1]), can_scare=BOOL[body[-2]]),
                    review="symbolic ingredient needs a tag-aware callback")
    sdk = arguments(name, body[:-1], alert, signature, items)
    if not sdk:
        # A class literal can denote an abstract family, not a registry ID. Preserve
        # review evidence but never make this a target plan or an SDK operation.
        if (name == NEAREST and (target := class_literal(body[0])) and target not in TARGETS
                and (flags := nearest_flags(body[1:-1], signature))):
            row["class_operand"] = dict(descriptor=body[-1][3], target=target, **flags)
        return dict(row, review="nonliteral or unsupported goal arguments")
    return dict(row, sdk=sdk)


def analyze(owner, ops, items):
    if ops == [("CONTROL_FLOW",)]:
        return [dict(review="conditional or exceptional registration")]
    rows = []
    start = 0
    for i, op in enumerate(ops):
        if op not in ADD:
            continue
        prefix = ops[start:i]
        starts = [j for j, ins in enumerate(prefix) if j + 1 < len(prefix) and ins == ("ALOAD_0",)
                  and prefix[j+1][0] == "GETFIELD" and prefix[j+1][2] in SELECTORS
                  and prefix[j+1][3] == "L" + SELECTOR + ";"]
        if len(starts) == 1:
            if starts[0]:
                rows.append(dict(review="other setup or superclass call"))
            rows.append(registration(owner, prefix[starts[0]:] + [op], items))
        else:
            rows.append(dict(review="indirect selector"))
        start = i + 1
    if ops[start:] != [("RETURN",)]:
        rows.append(dict(review="other setup or superclass call"))
    return rows


NAVIGATOR = ENTITY + "ai/navigation/"
NAVIGATORS = {"WaterBoundPathNavigation": "Swimming"}


def navigation_factory(methods):
    factories = [code for (name, _), code in methods.items() if name in {"m_6037_", "createNavigation"}]
    if len(factories) != 1 or any(name == "<dynamicNavigation>" for name, _ in methods):
        return None
    code, = factories
    if code and code[0][0] == "NEW":
        ty = code[0][1]
        if code == [("NEW", ty), ("DUP",), ("ALOAD_0",), ("ALOAD_1",),
                    ("INVOKESPECIAL", ty, "<init>", "(" + MOB + "Lnet/minecraft/world/level/Level;)V"),
                    ("ARETURN",)]:
            return ty
    return None


CONTROL = ENTITY + "ai/control/"
SMOOTH = CONTROL + "SmoothSwimmingMoveControl"


def swimming_controller(owner, methods):
    """Match only an unambiguous assignment to this.moveControl, not a helper or subclass."""
    constructors = [code for (name, _), code in methods.items() if name == "<init>"]
    if not constructors or any(name == "<dynamicController>" for name, _ in methods):
        return None
    result = None
    for code in constructors:
        stores = [i for i, op in enumerate(code) if op[0] == "PUTFIELD" and op[3] == "L" + CONTROL + "MoveControl;"]
        if len(stores) != 1 or stores[0] < 10:
            return None
        index, = stores
        store = code[index]
        if store[1] not in {owner, ENTITY + "Mob"} or store[2] not in {"moveControl", "f_21342_"}:
            return None
        if code[index-10:index-6] != [("ALOAD_0",), ("NEW", SMOOTH), ("DUP",), ("ALOAD_0",)]:
            return None
        if code[index-1] != ("INVOKESPECIAL", SMOOTH, "<init>", "(" + MOB + "IIFFZ)V"):
            return None
        pitch, yaw, water, land, gravity = code[index-6:index-1]
        if not (all(op[0] == "INT" and 0 <= int(op[1]) <= 180 for op in (pitch, yaw))
                and all(op[0] == "FLOAT" and 0 <= float(op[1]) <= 8 for op in (water, land))
                and gravity in BOOL):
            return None
        profile = dict(max_turn_x=int(pitch[1]), max_turn_y=int(yaw[1]), water_speed=float(water[1]),
                       land_speed=float(land[1]), apply_gravity=BOOL[gravity])
        if result is not None and result != profile:
            return None
        result = profile
    return result


def baby_escape(owner, row, parents, details):
    """Recognize a complete isBaby() && super.canUse() wrapper, including its captured receiver."""
    goal = row["constructor"]
    literal = row["literal"]
    base = AI + "PanicGoal"
    descriptor = f"({ANIMAL}D)V"
    if (parents.get(goal) != base or not literal.get("sha256") or row["selector"] != "goals"
            or literal["descriptor"] != descriptor or parents.get(owner) not in {ANIMAL[1:-1], TAME[1:-1]}
            or any(name == "<customAge>" for name, _ in details.get(owner, {}))):
        return None
    methods = details.get(goal, {})
    init = methods.get(("<init>", descriptor), [])
    if len(methods) != 2 or len(init) != 9 or len(init[7]) != 4 or init[7][2] == "?":
        return None
    field = (goal, init[7][2], ANIMAL)
    if init != [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
                ("INVOKESPECIAL", base, "<init>", f"({PATHFINDER}D)V"),
                ("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", *field), ("RETURN",)]:
        return None
    speed = float(literal["arguments"][0].split()[1])
    if speed <= 0:
        return None
    for start, age in (("canUse", "isBaby"), ("m_8036_", "m_6162_")):
        if methods.get((start, "()Z")) == [
                ("INSTANCE",), ("LOAD", "0"), ("GETFIELD", *field),
                ("INVOKEVIRTUAL", ANIMAL[1:-1], age, "()Z"), ("IFEQ", "9"),
                ("LOAD", "0"), ("INVOKESPECIAL", base, start, "()Z"), ("IFEQ", "9"),
                ("INT", "1"), ("GOTO", "10"), ("INT", "0"), ("IRETURN",)]:
            return dict(navigation="BABY_ESCAPE_DANGER", speed=speed)
    return None


def versioned_owner_review(row, fields, owner):
    """Keep raw base evidence available, without advertising it as a binding."""
    base = {field: row.pop(field) for field in fields if field in row}
    if base:
        row["base_evidence"] = base
    reason = f"versioned shadow of direct goal registration owner {owner}"
    prior = row.get("review")
    row["review"] = f"{prior}; {reason}" if prior else reason
    row["versioned_owner"] = owner


def goal_classes(visitor, methods, hashes):
    classes, details = {}, {}
    parents = {owner: desc for owner, name, desc in methods if name == "<parent>"}
    items = port_tempt.aliases(methods)
    for (owner, name, descriptor), code in methods.items():
        if name == "<parent>" or name in port_goal_dispatch.MARKERS:
            continue
        if name not in ("registerGoals", "m_8099_"):
            details.setdefault(owner, {})[name, descriptor] = code
            continue
        if owner not in visitor.paths or owner in classes:
            raise ValueError(f"ambiguous goal registration for {owner}")
        classes[owner] = analyze(owner, code, items)
    for owner, rows in classes.items():
        for row in rows:
            if "literal" in row:
                row["literal"].update(port_goal_bindings.lineage(row["constructor"], parents, hashes))
                if sdk := baby_escape(owner, row, parents, details):
                    row.pop("review")
                    row["sdk"] = sdk
            if signature := row.pop("init", None):
                name = row["constructor"]
                digest = hashes.get(("class", name + ".class"))
                if digest and (info := port_goal_bindings.binding(details.get(name, {}), row, signature, digest)):
                    row["binding"] = info
                    row["review"] = "needs custom Rust goal"
    controllers = {}
    for owner in sorted(classes):
        detail = details.get(owner, {})
        if any(method == "<init>" for method, _ in detail):
            params = swimming_controller(owner, detail)
            controllers[owner] = ({"smooth_swimming": params} if params else
                                  {"review": "conditional, replaced or nonliteral swimming control"})
        if any(method in {"m_6037_", "createNavigation"} for method, _ in detail):
            entry = controllers.setdefault(owner, {})
            navigator = navigation_factory(detail)
            if navigator in {NAVIGATOR + name for name in NAVIGATORS}:
                entry["navigator"] = navigator.removeprefix(NAVIGATOR)
            elif (parents.get(navigator) == NAVIGATOR + "WaterBoundPathNavigation"
                  and (digest := hashes.get(("class", navigator + ".class")))):
                entry["navigation_binding"] = dict(bind=navigator, sha256=digest)
                entry["navigation_review"] = "review water navigation overrides before choosing a host profile"
            else:
                entry["navigation_review"] = "custom, conditional or replaced navigator"
    port_goal_dispatch.attach(classes, methods, hashes)
    # The visitors inspect base class bytecode. A numeric release member
    # for this exact registration owner withholds every binding from it,
    # while preserving the already decoded base receipts for source review.
    for owner in sorted(classes.keys() & class_members(hashes).numeric_shadows):
        for row in classes[owner]:
            versioned_owner_review(row, ("sdk", "literal", "binding", "dispatch"), owner)
        versioned_owner_review(controllers.setdefault(owner, {}),
                               ("smooth_swimming", "navigator", "navigation_binding"), owner)
    return dict(sorted(classes.items())), controllers


def extract(jar):
    visitor = GoalMethods()
    release = Release(jar, visitor)
    methods, = method_groups([visitor], "--goals")
    classes, controllers = goal_classes(visitor, methods, release.hashes)
    return release, classes, visitor.names, controllers


def species_classes(classes, names, entities=None):
    """Prefer exact registered constructors over unambiguous label matches."""
    known = {key: row["class"] for key, row in (entities or {}).items()}
    bound = set(known.values())
    owners = {}
    ids = {}
    for key in sorted(names - known.keys()):
        ids.setdefault(key.split(":")[1], []).append(key)
    for owner in classes:
        base = owner.rsplit("/", 1)[-1].removeprefix("Entity").removesuffix("Entity")
        stem = re.sub(r"(?<!^)(?<!_)(?=[A-Z])", "_", base).lower()
        if owner not in bound and "$" not in owner and len(ids.get(stem, ())) == 1:
            owners.setdefault(ids[stem][0], []).append(owner)
    inferred = {key: matches[0] for key, matches in owners.items() if len(matches) == 1}
    inferred.update((key, owner) for key, owner in known.items() if owner in classes)
    return dict(sorted(inferred.items()))


def suggestions(classes, names, controllers=None, entities=None):
    draft = {}
    for key, owner in species_classes(classes, names, entities).items():
        goals = [row["constructor"].removeprefix(AI) for row in classes[owner] if "sdk" in row]
        if goals:
            rule = {"class": owner, "goals": goals}
            try:
                controls = (controllers or {}).get(owner, {})
                if "navigator" in controls:
                    rule["navigator"] = controls["navigator"]
                if "smooth_swimming" in controls:
                    rule["move_control"] = "SmoothSwimmingMoveControl"
                select(classes, {key: rule}, controllers)
            except ValueError:
                continue
            draft[key] = rule
    return draft


def select(classes, policy, controllers=None, *, baseline=False, adapters=None):
    if not isinstance(policy, dict) or not policy:
        raise ValueError("expected a nonempty map from species IDs to goal selections")
    result = {}
    for kind, rule in sorted(policy.items()):
        bindings = (adapters or {}).get(kind, {})
        shared = {k: v for k, v in bindings.items() if "navigator" not in v}
        if (not resource(kind) or not isinstance(rule, dict) or rule.keys() - {
                "class", "goals", "carrier", "carrier_breeding", "move_control", "navigator", "replace_carrier_goals"}
                or "carrier" in rule and not resource(rule["carrier"])
                or type(rule.get("replace_carrier_goals", False)) is not bool
                or rule.get("replace_carrier_goals") and kind.startswith("minecraft:")
                or not isinstance(rule.get("class"), str) or type(rule.get("carrier_breeding", False)) is not bool
                or not isinstance(rule.get("goals"), list) or not (rule["goals"] or bindings)):
            raise ValueError(f"invalid goal selection for {kind}")
        owner = rule["class"].replace(".", "/")
        if owner not in classes:
            raise ValueError(f"no goal method for {owner}")
        control = (controllers or {}).get(owner, {})
        if (control.get("versioned_owner") == owner
                or any(row.get("versioned_owner") == owner for row in classes[owner])):
            raise ValueError(f"{kind}: review versioned goal registration owner {owner}")
        wanted = rule["goals"]
        # A translated subclass keeps its exact binary name through release updates.
        wrappers = {r["constructor"] for r in classes[owner] if "literal" in r and "sdk" in r}
        if any(isinstance(n, str) and n not in SIGNATURES and n not in wrappers for n in wanted):
            raise ValueError(f"invalid goal selection for {kind}")
        names = [(name if name in wrappers else AI + name) if isinstance(name, str)
                 else port_goal_bindings.custom_name(name) for name in wanted]
        accepted = set(names)
        chosen = [row for row in classes[owner] if row.get("constructor") in accepted]
        if [row["constructor"] for row in chosen] != names:
            raise ValueError(f"{kind}: missing, unsupported or reordered goals for {owner}")
        chosen = [port_goal_bindings.bind(row, spec, baseline) if isinstance(spec, dict) else row
                  for row, spec in zip(chosen, wanted, strict=True)]
        if shared:
            if shared.keys() & accepted:
                raise ValueError(f"{kind}: goal selected twice")
            # Merge in source order, preserving the checks on the existing selection above.
            regular = iter(chosen)
            names = accepted | shared.keys()
            ordered = [row if row["constructor"] in shared else next(regular)
                       for row in classes[owner] if row.get("constructor") in names]
            chosen = port_goal_bindings.apply(kind, ordered, shared, baseline)
        if any("sdk" not in row for row in chosen):
            raise ValueError(f"{kind}: missing, unsupported or reordered goals for {owner}")
        breeders = [row for row in chosen if "breeding" in row["sdk"]]
        if len(breeders) > 1:
            # The SDK installs one goal. A later identical MOVE/LOOK search at
            # lower priority cannot win when the first search can start.
            first, *rest = breeders
            if any(row["sdk"] != first["sdk"] or row["priority"] <= first["priority"] for row in rest):
                raise ValueError(f"{kind}: conflicting breeding goals")
            chosen = [row for row in chosen if "breeding" not in row["sdk"] or row is first]
        if "carrier_breeding" in rule and not breeders:
            raise ValueError(f"{kind}: expected a breeding goal")
        # The host installs breeding, temptations, native goals, navigation and
        # custom goals in this order. Multiple ingredients coalesce into one goal.
        phases = {}
        temptations = set()
        for row in chosen:
            slot = row["selector"], row["priority"]
            sdk = row["sdk"]
            if "breeding" in sdk:
                phase = 0
            elif "tempt" in sdk:
                identity = row["priority"], sdk["speed"], sdk["can_scare"]
                if identity in temptations or kind.startswith("minecraft:"):
                    raise ValueError(f"{kind}: cannot preserve distinct temptation goals")
                temptations.add(identity)
                phase = 1
            elif "native" in sdk or "nearest" in sdk:
                phase = 2
            elif "stateful" in sdk:
                phase = 4
            else:
                phase = 3
            if phases.get(slot, 0) > phase:
                raise ValueError(f"{kind}: selector order requires manual registration at {slot}")
            phases[slot] = phase
        result[kind] = [dict(priority=row["priority"], sdk=row["sdk"] if "breeding" not in row["sdk"]
                             else dict(row["sdk"], carrier=rule.get("carrier_breeding", False))) for row in chosen]
        navigation = [v for v in bindings.values() if "navigator" in v]
        if navigation:
            contract = control.get("navigation_binding", {})
            if (len(navigation) != 1 or "navigator" in rule or contract.get("bind") != navigation[0]["bind"]
                    or not baseline and contract.get("sha256") != navigation[0]["sha256"]):
                raise ValueError(f"{kind}: missing, changed or ambiguous navigator for {owner}")
            result[kind].append(dict(sdk={"navigator": navigation[0]["navigator"]}))
        elif "navigator" in rule:
            if not control.get("navigator") or control["navigator"] != rule["navigator"]:
                raise ValueError(f"{kind}: missing or unsupported navigator for {owner}")
            result[kind].append(dict(sdk={"navigator": NAVIGATORS[control["navigator"]]}))
        if "move_control" in rule:
            if rule["move_control"] != "SmoothSwimmingMoveControl" or "smooth_swimming" not in control:
                raise ValueError(f"{kind}: missing or unsupported movement controller for {owner}")
            result[kind].append(dict(sdk={"smooth_swimming": control["smooth_swimming"]}))
    return result


# Only module receipt rendering uses this demand map. Full --plan/--goals
# keep the complete survey, including suggestions and release comparisons.
# In particular, a goal policy consumes breeding factory proof even when its
# native goal code would otherwise be identical.
MODULE_EVIDENCE = {
    "colors": {"entities"},
    "diet": {"classes", "controllers", "entities", "diets"},
    "egg": {"entities"},
    "entity": {"entities"},
    "entity_traits": {"entities"},
    "goal": {"classes", "controllers", "entities", "breeding"},
    "motion": {"entities", "motion"},
    "sound": {"sounds"},
    "spawn": {"entities", "spawns"},
}


def _scan_rows(paths, *, with_sounds, requested=None, preloaded=None):
    from port_native import registration_batches

    factory, mode = GoalMethods, "--goals"
    if with_sounds:
        from functools import partial
        import port_breeding
        import port_diets
        import port_entities
        import port_mob_sounds
        import port_motion
        import port_placements
        import port_spawns
        factory, mode = partial(port_mob_sounds.VoiceMethods, goals=True), "--behavior"

    for releases in registration_batches(paths, False, factory, preloaded=preloaded):
        groups = method_groups([visitor for _, visitor in releases], mode)
        for (release, visitor), methods in zip(releases, groups, strict=True):
            fields = next(requested, None) if requested is not None else None
            if requested is not None and fields is None:
                raise ValueError("unexpected behavior evidence release")
            full = fields is None
            row = dict(sha256=release.sha256)
            classes, controllers, entities = {}, {}, {}
            if full or "classes" in fields:
                classes, controllers = goal_classes(visitor, methods, release.hashes)
                row.update(classes=classes, controllers=controllers)
            if with_sounds:
                if full or "entities" in fields:
                    row["entities"] = port_entities.catalog(methods, release.hashes)
                    entities = row["entities"]["supported"]
                if full or "breeding" in fields:
                    row["breeding"] = port_breeding.analyze(methods, release.hashes, classes, entities)
                if full or "diets" in fields:
                    row["diets"] = port_diets.analyze(release, methods, classes, entities)
                if full or "motion" in fields:
                    row["motion"] = port_motion.analyze(methods, release.hashes, entities)
                if full or "spawns" in fields:
                    placements = port_placements.analyze(release, methods, entities)
                    row["spawns"] = port_spawns.candidates(release, placements)
                if full or "sounds" in fields:
                    profiles = port_mob_sounds.analyze(visitor, release, methods)
                    row["sounds"] = dict(classes=profiles)
                    if full:
                        row["sounds"]["suggestions"] = port_mob_sounds.suggestions(profiles, visitor.names, entities)
            if full:
                row["suggestions"] = suggestions(classes, visitor.names, controllers, entities)
                if with_sounds:
                    # A conflicting selector order elsewhere need not hide a safe single goal.
                    for kind, info in row["breeding"]["species"].items():
                        if kind in row["suggestions"] or info["factory"] != "same":
                            continue
                        rule = {"class": info["class"], "goals": ["BreedGoal"] * len(info["goals"])}
                        try:
                            select(classes, {kind: rule}, controllers)
                        except ValueError:
                            continue
                        row["suggestions"][kind] = rule
            yield row
    if requested is not None and next(requested, None) is not None:
        raise ValueError("missing behavior evidence release")


def module_rows(planned):
    """Stream exact class/data evidence only for each port's reviewed families.

    Use the same complete archive scan, visitor and JDK behavior view as the
    full plan; skip only unrelated derived analyses. No caller-supplied
    narrowed class selection, membership guess or cached receipt is admitted.
    """
    planned = [(row, frozenset(families)) for row, families in planned]
    if any(not families or families - MODULE_EVIDENCE.keys() for _, families in planned):
        raise ValueError("invalid behavior module evidence request")
    requested = iter([set().union(*(MODULE_EVIDENCE[name] for name in families))
                      for _, families in planned])
    results = _scan_rows((row["jar"] for row, _ in planned), with_sounds=True, requested=requested)
    for (entry, _), result in zip(planned, results, strict=True):
        yield dict(entry, **result)


def batch(entries, *, with_sounds=False, preloaded=None):
    if with_sounds:
        import port_diets
    paths = (entry[key] for entry in entries for key in ("jar", "against") if key in entry)
    results = _scan_rows(paths, with_sounds=with_sounds, preloaded=preloaded)
    rows = []
    support = Counter()
    review = Counter()
    for entry in entries:
        row = dict(entry, **next(results))
        classes = row["classes"]
        if "against" in entry:
            old = next(results)
            if with_sounds:
                prior, current = old["entities"]["supported"], row["entities"]["supported"]
                row["entities"]["changes"] = dict(added=sorted(current.keys() - prior.keys()),
                                                   removed=sorted(prior.keys() - current.keys()),
                                                   changed=sorted(k for k in current.keys() & prior.keys()
                                                                  if current[k] != prior[k]))
                before_eggs, eggs = old["entities"]["eggs"], row["entities"]["eggs"]
                row["entities"]["changed_eggs"] = sorted(k for k in before_eggs.keys() | eggs.keys()
                                                        if before_eggs.get(k) != eggs.get(k))
                old_rules, new_rules = old["spawns"]["placements"], row["spawns"]["placements"]
                row["spawns"]["changed"] = sorted(k for k in old_rules.keys() | new_rules.keys()
                                                  if old_rules.get(k) != new_rules.get(k))
                row["diets"]["changed"] = port_diets.changes(old["diets"], row["diets"])
                for family in ("motion", "breeding"):
                    before, after = old[family]["species"], row[family]["species"]
                    row[family]["changed"] = sorted(k for k in before.keys() | after.keys()
                                                    if before.get(k) != after.get(k))
            before = old["classes"]
            row["changes"] = dict(previous_sha256=old["sha256"], added=sorted(classes.keys() - before.keys()),
                                  removed=sorted(before.keys() - classes.keys()),
                                  changed=sorted(name for name in before.keys() & classes.keys()
                                                 if classes[name] != before[name] or
                                                 row["controllers"].get(name) != old["controllers"].get(name)))
        for declarations in classes.values():
            for declaration in declarations:
                if "sdk" in declaration:
                    support[declaration["constructor"].removeprefix(AI)] += 1
                else:
                    review[declaration.get("constructor") or declaration["review"]] += 1
        if not with_sounds:
            row["families"] = port_goal_bindings.families(classes)
        rows.append(row)
    if next(results, None) is not None:
        raise ValueError("unexpected release in goal batch")
    return {"releases": rows, "supported": support, "review": review}


def summary(report, limit):
    for row in report["releases"]:
        classes = row["classes"]
        supported = sum("sdk" in goal for rows in classes.values() for goal in rows)
        delta = ""
        if changes := row.get("changes"):
            delta = f" (+{len(changes['added'])} -{len(changes['removed'])} ~{len(changes['changed'])} classes)"
        controls = sum(("smooth_swimming" in c) + ("navigator" in c) for c in row["controllers"].values())
        print(f"{row['port']}  {len(classes)} goal methods, {supported} supported registrations, {controls} controllers, "
              f"{len(row['suggestions'])} suggested species{delta}")
    print(f"{report['supported'].total()} translated registrations. Review the remaining declarations and setup.")
    for name, count in report["review"].most_common(limit):
        print(f"{count:5} {name}")


def call(row):
    sdk = row["sdk"]
    if "navigator" in sdk:
        return f'ai.configure_navigator(registry, kind, moddedmc_api::abi::MobNavigator::{sdk["navigator"]})?;'
    if "smooth_swimming" in sdk:
        fields = ", ".join(f"{k}: {json.dumps(v)}" for k, v in sdk["smooth_swimming"].items())
        return f"steering.smooth_swimming(registry, kind, moddedmc_api::mob_ai::SmoothSwimming {{ {fields} }})?;"
    args = f'registry, kind, {row["priority"]}'
    if "stateful" in sdk:
        return port_goal_bindings.call(sdk, row["priority"])
    if "native" in sdk:
        goal = "NativeGoal::" + sdk["native"]
        params = [f"{k}: {json.dumps(v)}" for k, v in sdk.items() if k != "native"]
        if params:
            goal += " { " + ", ".join(params) + " }"
        return f"goals.add({args}, {goal})?;"
    if "nearest" in sdk:
        params = {"target": sdk["nearest"], **{k: v for k, v in sdk.items() if k != "nearest"}}
        fields = ", ".join(f"{k}: {json.dumps(v)}" for k, v in params.items())
        return f"timed.add_target({args}, moddedmc_api::mob_ai::NearestTarget {{ {fields} }})?;"
    if "tempt" in sdk:
        tail = f'{row["priority"]}, {sdk["speed"]}, {json.dumps(sdk["can_scare"])})?;'
        return "\n            ".join(f'ai.add_vanilla_tempt(registry, kind, "{item}", {tail}' for item in sdk["tempt"])
    if "stroll" in sdk:
        return f'timed.add_stroll({args}, {sdk["speed"]}, {sdk["stroll"]})?;'
    if "swimming" in sdk:
        return f'ai.add_random_swimming({args}, {sdk["speed"]}, {sdk["swimming"]})?;'
    if "navigation" in sdk:
        return (f'ai.add_navigation_goal(registry, kind, native_goal_kind::{sdk["navigation"]}, '
                f'{row["priority"]}, {sdk["speed"]})?;')
    method = "add_carrier_breeding_goal" if sdk["carrier"] else "add_breeding_goal"
    return f'mobs.{method}({args}, {sdk["speed"]})?;'


def module(chosen, policy=None):
    specs = [row["sdk"] for rows in chosen.values() for row in rows]
    needs = set().union(*(s.keys() for s in specs))
    uses = []
    requires = []
    bindings = []
    if "smooth_swimming" in needs:
        requires.append("    moddedmc_api::mob_ai::require_steering()?;")
        bindings.append("    let steering = moddedmc_api::mob_ai::require_steering().map_err(missing)?;")
    if "stateful" in needs:
        if any(s.get("controls") for s in specs):
            uses.append("use moddedmc_api::mob_ai::{Goal, goal_control};")
        else:
            uses.append("use moddedmc_api::mob_ai::Goal;")
        requires.append("    moddedmc_api::mob_ai::require_stateful_goals()?;")
        bindings.append("    let stateful = moddedmc_api::mob_ai::require_stateful_goals().map_err(missing)?;")
    if "native" in needs:
        uses.append("use moddedmc_api::mob_ai::NativeGoal;")
        requires.append("    moddedmc_api::mob_ai::require_goals()?;")
        bindings.append("    let goals = moddedmc_api::mob_ai::require_goals().map_err(missing)?;")
    if needs & {"nearest", "stroll"}:
        requires.append("    moddedmc_api::mob_ai::require_timed_goals()?;")
        bindings.append("    let timed = moddedmc_api::mob_ai::require_timed_goals().map_err(missing)?;")
    if "navigation" in needs:
        uses.append("use moddedmc_api::mob_ai::native_goal_kind;")
    if needs & {"navigation", "swimming", "navigator", "tempt"}:
        bindings.append("    let ai = moddedmc_api::mob_ai::require().map_err(missing)?;")
        for op, extension in [("navigation", "NavigationGoals"), ("swimming", "RandomSwimming"),
                              ("navigator", "NavigatorSelection"), ("tempt", "VanillaTempt")]:
            if op in needs:
                requires.append("    moddedmc_api::mob_ai::require()?.require_extension("
                                f"moddedmc_api::mob_ai::MobAiExtension::{extension})?;")
    if "breeding" in needs:
        bindings.append("    let mobs = moddedmc_api::mobs::require().map_err(missing)?;")
        for carrier in sorted({s["carrier"] for s in specs if "breeding" in s}):
            extension = "CarrierBreeding" if carrier else "LogicalBreeding"
            requires.append("    moddedmc_api::mobs::require()?.require_extension("
                            f"moddedmc_api::mobs::MobsExtension::{extension})?;")
    groups = {}
    for kind, rows in chosen.items():
        groups.setdefault(tuple(map(call, rows)), []).append(kind)
    code = []
    for calls, kinds in groups.items():
        pattern = " | ".join(json.dumps(kind) for kind in kinds)
        code += [f"        {pattern} => {{", *("            " + line for line in calls), "        }"]
    replace = [kind for kind in chosen if policy and policy[kind].get("replace_carrier_goals")]
    replacements = []
    if replace:
        requires.append("    moddedmc_api::mob_ai::require()?;")
        replacements = [
            "#[rustfmt::skip]",
            "pub(crate) fn register_replacements(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {",
            "    let ai = moddedmc_api::mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;",
            "    for kind in [", *(f'        "{kind}",' for kind in replace), "    ] {",
            "        ai.replace_goals(registry, kind)?;", "        register(registry, kind)?;",
            "    }", "    Ok(())", "}", "",
        ]
    return "\n".join([
        "// Generated by scripts/port_native.py from reviewed Java goal registrations.",
        *sorted(uses), "use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry};", "",
        *port_goal_bindings.parameter_tables(chosen),
        "#[rustfmt::skip]", "pub(crate) fn require() -> Result<(), InterfaceUnavailable> {",
        *requires, "    Ok(())", "}", "", *replacements,
        "#[rustfmt::skip]",
        "pub(crate) fn register(registry: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {",
        "    let missing = |_| RegistrationError::InvalidDefinition;", *bindings,
        "    match kind {", *code, "        _ => return Err(RegistrationError::InvalidDefinition),",
        "    }", "    Ok(())", "}", ""]).encode()


def run(args):
    client = getattr(args, "client_scenario", None)
    scenario = getattr(args, "scenario", None) or client
    eggs = {}
    if scenario and not client:
        # Collect the real spawn items in the same class-file pass as the AI.
        row, = batch([dict(jar=str(args.jar))], with_sounds=True)["releases"]
        classes, controllers = row["classes"], row["controllers"]
        digest, draft, eggs = row["sha256"], row["suggestions"], row["entities"]["eggs"]
    else:
        release, classes, names, controllers = extract(args.jar)
        digest, draft = release.sha256, suggestions(classes, names, controllers)
    policy = {} if args.goals is True else decode(args.goals.read_bytes(), args.goals)[0]
    chosen = {} if args.goals is True else select(classes, policy, controllers,
                                                 adapters=port_goal_bindings.adapters(args.goals, policy))
    if args.json:
        print(json.dumps(dict(sha256=digest, classes=classes, controllers=controllers,
                              selected=chosen, suggestions=draft, families=port_goal_bindings.families(classes)),
                         indent=2, sort_keys=True))
    else:
        found = Counter(row["constructor"].removeprefix(AI) for rows in classes.values() for row in rows if "sdk" in row)
        print(f"{len(classes)} goal methods, {found.total()} supported registrations. "
              f"Suggested {len(draft)} species. Selected {sum(map(len, chosen.values()))} "
              f"registrations for {len(chosen)} species.")
        for goal, count in found.most_common():
            print(f"{count:5} {goal}")
        review = Counter(row["review"] for rows in classes.values() for row in rows if "review" in row)
        for reason, count in review.most_common():
            print(f"{count:5} review: {reason}")
        bindings = sum("binding" in row for rows in classes.values() for row in rows)
        if bindings:
            print(f"{bindings} custom goals have known scheduling. Supply their reviewed Rust implementations.")
        if controllers:
            found = sum("smooth_swimming" in c for c in controllers.values())
            navigators = sum("navigator" in c for c in controllers.values())
            review = sum(("review" in c) + ("navigation_review" in c) for c in controllers.values())
            print(f"{found} supported swimming controllers and {navigators} navigators, {review} require review.")
        print("Check carrier goals, inherited behavior, priorities and custom goals before enabling.")
    if not (args.write or args.check or scenario):
        return 0
    if not chosen or not (args.port / "Cargo.toml").is_file():
        raise ValueError("provide a reviewed goal selection and an existing Rust port with Cargo.toml")
    path = args.port / "src/release_goals.rs"
    outputs, previous = {}, {}
    if args.write or args.check:
        outputs[path] = module(chosen, policy)
        if args.against:
            _, old, _, old_controls = extract(args.against)
            old_rules = getattr(args, "against_goals", None)
            baseline = decode(old_rules.read_bytes(), old_rules)[0] if old_rules else policy
            adapters = port_goal_bindings.adapters(old_rules or args.goals, baseline)
            previous[path] = module(select(old, baseline, old_controls, baseline=True, adapters=adapters), baseline)
    if scenario:
        if scenario.exists() or scenario.suffix != ".txt" or args.eat:
            raise ValueError("choose a new .txt movement scenario without --eat")
        cases = port_goal_checks.cases(policy, chosen, client=bool(client), eggs=eggs)
        if patterns := getattr(args, "select", None):
            import port_diet_checks
            matched = set()
            cases = port_diet_checks.filter_cases(cases, patterns, matched)
            if missing := set(patterns) - matched:
                raise ValueError(f"no reviewed movement check matched {min(missing)!r}")
        outputs[scenario] = (port_goal_checks.client_scenario(cases) if client
                             else port_goal_checks.scenario(args.port.name, cases))
    changes = changed_files(outputs, previous, not args.check)
    if args.check:
        return int(bool(changes))
    write_files(changes)
    return 0
