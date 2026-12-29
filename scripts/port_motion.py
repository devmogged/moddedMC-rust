"""Match complete aquatic travel methods and bind their reviewed steering implementation."""

import json
import struct
from collections import defaultdict
from pathlib import Path

from port_classfile import class_members
from port_diets import digest
from port_goal_bindings import custom_name
from port_jar import changed_files, decode, write_files
from port_spawns import resource

ENTITY = "net/minecraft/world/entity/"
VEC = "net/minecraft/world/phys/Vec3"
VECTOR = f"L{VEC};"
MOVER = ENTITY + "MoverType"
MOVEMENT = "(Lnet/minecraft/world/entity/PathfinderMob;"
CONTROL = "Lnet/minecraft/world/entity/ai/control/MoveControl;"
TRAVEL = f"({VECTOR})V"
LOAD = ("LOAD", "0")
INPUT = ("LOAD", "1")
ZERO = ("DOUBLE", "0.0")


def controller(owner, methods, hashes):
    """Every constructor must store the same freshly created controller on this mob."""
    if any(name == "<dynamicController>" for name, _ in methods):
        raise ValueError("shadowed or replaced movement controller")
    result = None
    for (name, _), code in methods.items():
        if name != "<init>":
            continue
        stores = [i for i, op in enumerate(code) if op[0] == "PUTFIELD" and op[3] == CONTROL]
        if len(stores) != 1 or stores[0] < 6:
            raise ValueError("missing, conditional or repeated movement controller")
        i, = stores
        if code[i][1] not in {owner, ENTITY + "Mob"} or code[i][2] not in {"moveControl", "f_21342_"}:
            raise ValueError("unexpected movement field")
        call = code[i-1]
        if (call[0] != "INVOKESPECIAL" or call[2] != "<init>"
                or call[3] not in {MOVEMENT + "F)V", MOVEMENT + "FF)V"}):
            raise ValueError("unrecognized controller signature")
        helper = call[1]
        sha = hashes.get(("class", helper + ".class"))
        if not sha:
            raise ValueError("missing controller class")
        n = 2 if call[3].endswith("FF)V") else 1
        start = i - 5 - n
        if start < 0 or code[start:start+4] != [("ALOAD_0",), ("NEW", helper), ("DUP",), ("ALOAD_0",)]:
            raise ValueError("expected a new controller for this mob")
        args = code[start+4:i-1]
        if (any(op[0] != "FLOAT" for op in args) or not 0 < float(args[0][1]) <= 8
                or n == 2 and not 0 <= float(args[1][1]) <= 180):
            raise ValueError("unsupported steering operands")
        current = dict(helper=helper, sha256=sha, descriptor=call[3], speed=float(args[0][1]),
                       yaw=float(args[1][1]) if n == 2 else None)
        if result is not None and result != current:
            raise ValueError("inconsistent movement controllers")
        result = current
    if result is None:
        raise ValueError("no movement controller assignment")
    return result


def travel(owner, name, ops):
    """The two early exits must reach the super call. Only idle mobs sink."""
    if not ops or ops[0] != ("INSTANCE",):
        raise ValueError("missing travel body or exception handlers")
    code = ops[1:]
    end = len(code) - 1
    fallback = ("IFEQ", str(end - 3))

    def call(method, obfuscated, descriptor, target=owner):
        return "INVOKEVIRTUAL", target, (obfuscated if name == "m_7023_" else method), descriptor

    if (len(code) < 38 or code[:5] != [LOAD, call("isEffectiveAi", "m_21515_", "()Z"), fallback,
                                        LOAD, call("isInWater", "m_20069_", "()Z")]):
        raise ValueError("custom travel guards")
    lava = code[5] == ("IFNE", "9")
    if lava and code[6:9] != [LOAD, call("isInLava", "m_20077_", "()Z"), fallback]:
        raise ValueError("custom fluid condition")
    if not lava and code[5] != fallback:
        raise ValueError("custom water branch")
    motion = call("getDeltaMovement", "m_20184_", "()" + VECTOR)
    update = call("setDeltaMovement", "m_20256_", TRAVEL)
    move = [LOAD, LOAD, call("getSpeed", "m_6113_", "()F"), INPUT,
            call("moveRelative", "m_19920_", f"(F{VECTOR})V"), LOAD,
            ("GETSTATIC", MOVER, "SELF", f"L{MOVER};"), LOAD, motion,
            call("move", "m_6478_", f"(L{MOVER};{VECTOR})V")]
    pos = 9 if lava else 6
    if code[pos:pos+len(move)] != move:
        raise ValueError("custom motion or collision step")
    pos += len(move)
    # Some classes store vertical drag in a float local before promoting it to double.
    local = code[pos][0] == "FLOAT"
    if local:
        vertical = struct.unpack(">f", struct.pack(">f", float(code[pos][1])))[0]
        if code[pos+1] != ("STORE", "2"):
            raise ValueError("custom drag local")
        pos += 2
    if code[pos:pos+3] != [LOAD, LOAD, motion]:
        raise ValueError("custom post-move step")
    pos += 3
    if not local and code[pos+1] == call("scale", "m_82490_", f"(D){VECTOR}", VEC):
        drag = [code[pos]] * 3
        pos += 2
    else:
        count = 4 if local else 3
        if code[pos+count] != call("multiply", "m_82542_", f"(DDD){VECTOR}", VEC):
            raise ValueError("custom drag calculation")
        drag = code[pos:pos+count]
        if local:
            if drag[1:3] != [("LOAD", "2"), ("F2D",)]:
                raise ValueError("custom vertical drag")
            drag[1:3] = [("DOUBLE", str(vertical))]
        pos += count + 1
    if any(op[0] != "DOUBLE" or not 0 <= float(op[1]) <= 1 for op in drag):
        raise ValueError("nonliteral or unsupported drag")
    if len(code) != pos + 17:
        raise ValueError("additional travel effects")
    sink = code[pos+8]
    parent = code[-2]
    if (parent[0] != "INVOKESPECIAL" or parent[1] not in {ENTITY + "animal/WaterAnimal", ENTITY + "monster/Monster"}
            or parent[2:] != (name, TRAVEL) or sink[0] != "DOUBLE" or not -1 <= float(sink[1]) <= 0):
        raise ValueError("custom sink or fallback")
    target = code[pos+3]
    if (target not in {("IFNONNULL", str(end)), ("IFNONNULL", str(end - 4))}
            or code[pos:] != [update, LOAD, call("getTarget", "m_5448_", f"()L{ENTITY}LivingEntity;"), target,
                              LOAD, LOAD, motion, ZERO, sink, ZERO, call("add", "m_82520_", f"(DDD){VECTOR}", VEC),
                              update, ("GOTO", str(end)), LOAD, INPUT, parent, ("RETURN",)]):
        raise ValueError("custom sink or target branch")
    return dict(lava=lava, drag=[float(op[1]) for op in drag], sink=float(sink[1]), fallback=parent[1])


def analyze(methods, hashes, entities):
    shadows = class_members(hashes).numeric_shadows
    details = defaultdict(dict)
    for (owner, name, desc), code in methods.items():
        if name in ("<init>", "<dynamicController>", "travel", "m_7023_"):
            details[owner][name, desc] = code
    species = {}
    for kind, entity in sorted(entities.items()):
        owner = entity["class"]
        entries = details.get(owner, {})
        bodies = [(n, body) for (n, d), body in entries.items() if n in ("travel", "m_7023_") and d == TRAVEL]
        if not bodies:
            continue
        row = species[kind] = dict(owner=owner, sha256=hashes.get(("class", owner + ".class")))
        try:
            if len(bodies) != 1:
                raise ValueError("ambiguous travel methods")
            name, body = bodies[0]
            row.update(method=[owner, name, TRAVEL], digest=digest(body))
            row["travel"] = travel(owner, name, body)
        except ValueError as error:
            row["travel_review"] = str(error)
        try:
            row["control"] = controller(owner, entries, hashes)
        except ValueError as error:
            row["control_review"] = str(error)
        # Preserve the base travel and controller receipts, but they do not
        # qualify a native binding if either exact consulted class is shadowed.
        selected_owners = {owner}
        if "control" in row:
            selected_owners.add(row["control"]["helper"])
        if blocked := shadows & selected_owners:
            row["versioned_shadows"] = sorted(blocked)
    return dict(species=species, candidates={kind: row["owner"] for kind, row in species.items()
                                             if ("travel" in row and "control" in row
                                                 and "versioned_shadows" not in row)})


def select(report, policy):
    if (not isinstance(policy, dict) or policy.keys() != {"species", "controllers"}
            or not all(isinstance(v, dict) and v for v in policy.values())):
        raise ValueError("expected species and reviewed controller maps")
    result = {}
    used = set()
    for kind, spec in sorted(policy["species"].items()):
        custom = isinstance(spec, dict)
        owner = custom_name(spec, "travel") if custom else spec
        row = report["species"].get(kind)
        if not resource(kind) or not row or owner != row["owner"]:
            raise ValueError(f"{kind}: missing or changed entity factory")
        if blocked := row.get("versioned_shadows"):
            raise ValueError(f"{kind}: review versioned travel/controller classes: {', '.join(blocked)}")
        if custom:
            if spec["sha256"] != row["sha256"] or "digest" not in row:
                raise ValueError(f"{kind}: review changed or ambiguous travel method")
            body = dict(rust=spec["rust"])
        elif "travel" in row:
            body = row["travel"]
        else:
            raise ValueError(f"{kind}: {row['travel_review']}")
        if "control" not in row:
            raise ValueError(f"{kind}: {row['control_review']}")
        steering = row["control"]
        helper = steering["helper"]
        binding = policy["controllers"].get(helper)
        if (not isinstance(binding, dict) or binding.keys() != {"sha256", "default_yaw"}
                or binding["sha256"] != steering["sha256"]
                or type(binding["default_yaw"]) not in (float, int) or not 0 <= binding["default_yaw"] <= 180):
            raise ValueError(f"{kind}: review aquatic controller {helper} and its default turn limit")
        used.add(helper)
        yaw = steering["yaw"] if steering["yaw"] is not None else float(binding["default_yaw"])
        result[kind] = dict(speed=steering["speed"], yaw=yaw, **body)
    if set(policy["controllers"]) != used:
        raise ValueError("unused aquatic controller binding")
    return result


def module(chosen):
    template = Path(__file__).with_suffix(".rs.in").read_text(encoding="utf8")
    arms = []
    for kind, row in chosen.items():
        travel_fn = row.get("rust") or (f'|_, mob, input| swim(mob, input, false, {json.dumps(row["lava"])}, '
                                        f'{row["drag"]}, {row["sink"]})')
        arms.append(f'        "{kind}" => Swim {{ speed: {row["speed"]}, yaw: {row["yaw"]}, travel: {travel_fn} }},')
    return template.replace("@KINDS@", "\n".join(f'    "{kind}",' for kind in chosen)).replace(
        "@PROFILES@", "\n".join(arms)).encode()


def run(args):
    import port_goals

    inputs = [dict(jar=str(p)) for p in (args.jar, args.against) if p]
    result, *baseline = port_goals.batch(inputs, with_sounds=True)["releases"]
    report = result["motion"]
    policy = None if args.motion is True else decode(args.motion.read_bytes(), args.motion)[0]
    chosen = {} if args.motion is True else select(report, policy)
    if args.json:
        print(json.dumps(dict(report, sha256=result["sha256"], selected=chosen), indent=2, sort_keys=True))
    else:
        print(f"{len(report['candidates'])} swimming candidates, {len(chosen)} selected. "
              "Review each steering helper, fallback, and lifecycle before wiring the output.")
    if not (args.write or args.check):
        return 0
    if not chosen or not (args.port / "Cargo.toml").is_file():
        raise ValueError("provide reviewed motion rules and an existing port with Cargo.toml")
    path = args.port / "src/release_motion.rs"
    previous = {}
    if baseline:
        prior = args.against_motion
        old = decode(prior.read_bytes(), prior)[0] if prior else policy
        previous[path] = module(select(baseline[0]["motion"], old))
    pending = changed_files({path: module(chosen)}, previous, not args.check)
    if args.check:
        return int(bool(pending))
    write_files(pending)
    return 0
