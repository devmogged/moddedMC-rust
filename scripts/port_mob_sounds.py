"""Extract mob voice overrides without loading or executing the release."""

import json
import re
import struct
from collections import Counter

import port_entities
from port_classfile import class_members, control_edges, control_predecessors, control_reachable, linear_predecessors
from port_crafting import item
from port_goals import GoalMethods, species_classes
from port_items import MAX_REGISTRATION_BYTES, method_groups
from port_jar import Release, changed_files, decode, identifier, safe_path, write_files
from port_spawns import resource

SOUND = "net/minecraft/sounds/SoundEvent"
LOCATION = "net/minecraft/resources/ResourceLocation"
DAMAGE = "Lnet/minecraft/world/damagesource/DamageSource;"
STRING = "Ljava/lang/String;"
FORGE = "net/minecraftforge/registries/"
NEO = "net/neoforged/neoforge/registries/"
HOLDERS = {FORGE + "RegistryObject": FORGE, NEO + "DeferredHolder": NEO}
SIGNATURES = {
    ("ambient", f"()L{SOUND};"): {"getAmbientSound", "m_7515_"},
    ("hurt", f"({DAMAGE})L{SOUND};"): {"getHurtSound", "m_7975_"},
    ("death", f"()L{SOUND};"): {"getDeathSound", "m_5592_"},
    ("volume", "()F"): {"getSoundVolume", "m_6121_"},
}
GETTERS = {(name, signature): field for (field, signature), names in SIGNATURES.items() for name in names}
MARKERS = [name.encode() for name, _ in GETTERS] + [b"SOUND_EVENT"]


class VoiceMethods(GoalMethods):
    def __init__(self, *, goals=False):
        super().__init__()
        self.goals = goals
        self.events = {}
        self.invalid = {}

    SOUNDS = re.compile(r"assets/([a-z0-9_.-]+)/sounds\.json")

    def wants_release_member(self, kind, name):
        # Audio file membership comes from the already verified Release
        # hashes. The visitor parses only sound definitions, never audio.
        return (super().wants_release_member(kind, name)
                or (kind == "assets" and VoiceMethods.SOUNDS.fullmatch(name) is not None))

    def __call__(self, kind, name, raw):
        if kind == "assets" or self.goals:
            super().__call__(kind, name, raw)
        if kind == "assets" and (match := VoiceMethods.SOUNDS.fullmatch(name)):
            self.lang_bytes += len(raw)
            try:
                catalog, _ = decode(raw, name)
                if not isinstance(catalog, dict):
                    raise ValueError(f"{name}: expected sound event definitions")
            except ValueError as error:
                # A bad optional sound definition must not hide the whole pack plan.
                self.invalid[match[1]] = str(error)[:512]
                return
            for event, data in catalog.items():
                self.events[f"{match[1]}:{event}"] = data
        if kind != "class" or name.startswith("META-INF/") or name.removesuffix(".class") in self.paths:
            return
        if not ((SOUND.encode() in raw and any(m in raw for m in MARKERS))
                or (self.goals and any(m in raw for m in port_entities.MARKERS))):
            return
        if len(self.classes) + 4 + len(raw) > MAX_REGISTRATION_BYTES:
            raise ValueError("sound classes exceed 64 MiB")
        self.classes.extend(struct.pack(">I", len(raw)))
        self.classes.extend(raw)
        self.paths.add(name.removesuffix(".class"))


# Bounds constrain the metadata proof, not the original game's playback rules.
MAX_SOUND_ALIAS_HOPS = 16
MAX_SOUND_ALIAS_EVENTS = 256
MAX_SOUND_ALIAS_REFS = 4096


def _sound_resource(value):
    # Match the native pack's valid resource spelling, not a path that can
    # traverse out of its declared asset root or silently default to vanilla.
    if not isinstance(value, str) or len(value) > 1024 or not resource(value):
        return False
    namespace, path = value.split(":")
    return all(identifier(part) for part in (namespace, *path.split("/")))


def available(event, catalog, hashes):
    """Prove metadata and terminal file membership only, never read audio.

    The host follows selected aliases in local_sounds and serves all event
    definitions in a registered namespace. Admit a complete same-namespace
    closure from the one verified release. Keep cross-namespace event/stock
    inference for review; direct explicit files still require exact membership.
    This is not decoding, playback, licensing or a served-archive witness.
    """
    if not _sound_resource(event):
        return False
    event_namespace = event.split(":")[0]
    active, verified = set(), {}
    references = 0

    def visit(key, hops):
        nonlocal references

        if hops > MAX_SOUND_ALIAS_HOPS or key in active:
            return None
        if key in verified:
            height = verified[key]
            return height if hops + height <= MAX_SOUND_ALIAS_HOPS else None
        if len(active) + len(verified) >= MAX_SOUND_ALIAS_EVENTS:
            return None
        node = catalog.get(key)
        sounds = node.get("sounds") if isinstance(node, dict) else None
        if not isinstance(sounds, list) or not sounds or references + len(sounds) > MAX_SOUND_ALIAS_REFS:
            return None
        references += len(sounds)
        active.add(key)
        height = 0
        try:
            for sound in sounds:
                kind = "file"
                if isinstance(sound, dict):
                    kind, sound = sound.get("type", "file"), sound.get("name")
                if not _sound_resource(sound):
                    return None
                namespace, path = sound.split(":")
                if kind == "event":
                    if namespace != event_namespace:
                        return None
                    child = visit(sound, hops + 1)
                    if child is None:
                        return None
                    height = max(height, child + 1)
                elif kind != "file" or ("assets", f"assets/{namespace}/sounds/{path}.ogg") not in hashes:
                    return None
        finally:
            active.remove(key)
        verified[key] = height
        return height

    return visit(event, 0) is not None


def factory(methods, register, namespace, holder, call):
    """Prove the helper uses the same literal for the registry key and sound location."""
    if len(call) != 4 or call[0] != "INVOKESTATIC" or call[3] != f"({STRING})L{holder};":
        return False
    code = methods.get(call[1:], [])
    if len(code) != 6 or code[3][0] != "PATH_SUPPLIER" or code[3][-1] != f"({STRING})L{SOUND};":
        return False
    registry = HOLDERS[holder] + "DeferredRegister"
    if code != [("GETSTATIC", *register), ("ALOAD_0",), ("ALOAD_0",), code[3],
                ("INVOKEVIRTUAL", registry, "register", f"({STRING}Ljava/util/function/Supplier;)L{holder};"),
                ("ARETURN",)]:
        return False
    body = methods.get(code[3][1:], [])
    path = [("STRING", namespace), ("ALOAD_0",)]
    args = f"({STRING}{STRING})"
    if len(body) < 5 or body[-1] != ("ARETURN",) or body[-2] not in {
            ("INVOKESTATIC", SOUND, name, f"(L{LOCATION};)L{SOUND};")
            for name in ("createVariableRangeEvent", "m_262824_")}:
        return False
    return body[:-2] in (
        [("NEW", LOCATION), ("DUP",), *path, ("INVOKESPECIAL", LOCATION, "<init>", args + "V")],
        [*path, ("INVOKESTATIC", LOCATION, "fromNamespaceAndPath", f"{args}L{LOCATION};")],
    )


def registrations(methods):
    aliases = {}
    for (owner, name, _), code in methods.items():
        if name != "<clinit>" or len(code) < 8 or code[1][0] != "STRING":
            continue
        if code[0] == ("GETSTATIC", FORGE + "ForgeRegistries", "SOUND_EVENTS", f"L{FORGE}IForgeRegistry;"):
            loader, holder = FORGE, FORGE + "RegistryObject"
        elif code[0] == ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries",
                         "SOUND_EVENT", "Lnet/minecraft/core/Registry;"):
            loader, holder = NEO, NEO + "DeferredHolder"
        else:
            continue
        namespace = code[1][1]
        registry = loader + "DeferredRegister"
        if (code[2] != ("INVOKESTATIC", registry, "create", f"({code[0][3]}{STRING})L{registry};")
                or code[3][:2] != ("PUTSTATIC", owner) or code[3][-1] != f"L{registry};"):
            continue
        register = code[3][1:]
        if sum(op == code[3] for op in code) != 1:
            continue
        writes = Counter(op for op in code if op[0] == "PUTSTATIC")
        for index in range(4, len(code) - 2):
            literal, call, store = code[index:index + 3]
            if (literal[0] != "STRING" or store[:2] != ("PUTSTATIC", owner) or store[-1] != f"L{holder};"
                    or writes[store] != 1 or (owner, "<holder>", store[2]) not in methods
                    or not factory(methods, register, namespace, holder, call)):
                continue
            aliases[store[1:]] = f"{namespace}:{literal[1]}"
    return aliases


def event_key(code, aliases):
    if code == [("ACONST_NULL",), ("ARETURN",)]:
        return ""
    if len(code) != 4 or code[0][0] != "GETSTATIC":
        return None
    field = code[0][1:]
    for holder in HOLDERS:
        if field[-1] == f"L{holder};" and code[1:] == [
                ("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"),
                ("CHECKCAST", SOUND), ("ARETURN",)]:
            return aliases.get(field)
    return None


def analyze(visitor, release, methods):
    aliases = registrations(methods)
    profiles = {}
    for (owner, method, signature), code in methods.items():
        field = GETTERS.get((method, signature))
        if field is None:
            continue
        if owner not in visitor.paths:
            raise ValueError(f"unexpected class name {owner}")
        row = profiles.setdefault(owner, dict(supported={}, review={}))
        if field in row["supported"] or field in row["review"]:
            row["supported"].pop(field, None)
            row["review"][field] = "ambiguous override"
            continue
        if field == "volume":
            if (len(code) == 2 and code[0][0] == "FLOAT" and code[1] == ("FRETURN",)
                    and 0 <= float(code[0][1]) <= 16):
                row["supported"][field] = float(code[0][1])
            else:
                row["review"][field] = "nonliteral voice volume"
            continue
        key = event_key(code, aliases)
        if key is None:
            row["review"][field] = "conditional or unresolved sound"
        elif key and key.split(":")[0] in visitor.invalid:
            row["review"][field] = visitor.invalid[key.split(":")[0]]
        elif key and not available(key, visitor.events, release.hashes):
            row["review"][field] = f"missing or indirect audio for {key}"
        else:
            row["supported"][field] = key
    # VoiceMethods reads base-only getters. Keep their metadata receipt,
    # but never select a voice binding from this exact versioned owner.
    for owner in sorted(profiles.keys() & class_members(release.hashes).numeric_shadows):
        row = profiles[owner]
        reason = f"versioned shadow of direct voice owner {owner}"
        if row["supported"]:
            row["base_supported"] = row["supported"]
            row["review"].update({field: reason for field in row["supported"]})
            row["supported"] = {}
        row["versioned_owner"] = owner
    return profiles


# World cues are selected from actual direct Level.playSound call operands.
# These are explicit reviewed vanilla registry identities, not field-name
# lowercasing. Legacy aliases come from MinecraftForge MCPConfig 1.20.1
# joined.tsrg (SoundEvents amh: wN, yg, yh, yk).
WORLD_CUES = "src/release_world_cues.rs"
_CUE_EVENTS = {
    "SNOWBALL_THROW": "minecraft:entity.snowball.throw",
    "f_12473_": "minecraft:entity.snowball.throw",
    "TURTLE_EGG_CRACK": "minecraft:entity.turtle.egg_crack",
    "f_12534_": "minecraft:entity.turtle.egg_crack",
    "TURTLE_EGG_HATCH": "minecraft:entity.turtle.egg_hatch",
    "f_12535_": "minecraft:entity.turtle.egg_hatch",
    "TURTLE_LAY_EGG": "minecraft:entity.turtle.lay_egg",
    "f_12486_": "minecraft:entity.turtle.lay_egg",
    "EGG_THROW": "minecraft:entity.egg.throw",
    "LADDER_PLACE": "minecraft:block.ladder.place",
    "COPPER_BREAK": "minecraft:block.copper.break",
}
_CUE_EVENT_OWNER = "net/minecraft/sounds/SoundEvents"
_CUE_SOURCE = "net/minecraft/sounds/SoundSource"
_CUE_CATEGORIES = {"BLOCKS", "PLAYERS"}
_CUE_LEVELS = {"net/minecraft/world/level/Level", "net/minecraft/server/level/ServerLevel"}
_CUE_RANDOM = "net/minecraft/util/RandomSource"
_CUE_PLAYER = "Lnet/minecraft/world/entity/player/Player;"
_CUE_POS = "Lnet/minecraft/core/BlockPos;"
_CUE_CALLS = {
    ("playSound", f"({_CUE_PLAYER}{position}L{SOUND};L{_CUE_SOURCE};FF)V")
    for position in (_CUE_POS, "DDD")
} | {
    (name, f"({_CUE_PLAYER}{position}L{SOUND};L{_CUE_SOURCE};FF)V")
    for name, position in (("m_5594_", _CUE_POS), ("m_6263_", "DDD"))
}
_CUE_RANDOM_CALLS = {("INVOKEINTERFACE", _CUE_RANDOM, name, "()F")
                     for name in ("nextFloat", "m_188501_")}
_CUE_RANDOM_GETTERS = {("INVOKEVIRTUAL", level, name, f"()L{_CUE_RANDOM};")
                       for level in _CUE_LEVELS for name in ("getRandom", "m_213780_")}
_CUE_RANDOM_FIELDS = {("GETFIELD", level, name, f"L{_CUE_RANDOM};")
                      for level in _CUE_LEVELS for name in ("random", "f_46441_")}
_CUE_ARITHMETIC = {"FADD": ("+", 1), "FMUL": ("*", 2), "FDIV": ("/", 2)}


def _cue_float(op):
    import math

    if len(op) != 2 or op[0] != "FLOAT":
        raise ValueError("expected literal released world cue float")
    value = float(op[1])
    if not math.isfinite(value) or not 0 <= value <= 16:
        raise ValueError("unrepresentable released world cue float")
    return value


def _cue_f32(value):
    # Java FLOAT operands and Rust cue arithmetic have IEEE binary32 width.
    # The decimal text is kept separately for exact source-order rendering.
    try:
        return struct.unpack(">f", struct.pack(">f", value))[0]
    except OverflowError:
        raise ValueError("world cue pitch outside reviewed range") from None


def _cue_pitch(code, *, sampled):
    """One exact original float sample, or no sample, with bounded arithmetic.

    Receiver/position, random acquisition, sound audience and paid gameplay
    guard remain native-owned. Do not execute a release call or compute a
    random result; emit its source-order arithmetic on the supplied sample.
    """
    if not 1 <= len(code) <= 24:
        raise ValueError("missing or oversized released world cue pitch")
    stack, samples, i = [], 0, 0
    while i < len(code):
        op = code[i]
        if op[0] == "FLOAT":
            value = _cue_float(op)
            bound = _cue_f32(value)
            stack.append((("literal", value), bound, bound))
            i += 1
        elif len(op) == 2 and op[0] == "LOAD" and op[1].isdigit():
            i += 1
            if i < len(code) and (code[i] in _CUE_RANDOM_GETTERS or code[i] in _CUE_RANDOM_FIELDS):
                i += 1
            if i >= len(code) or code[i] not in _CUE_RANDOM_CALLS or samples:
                raise ValueError("unsupported or repeated world cue random draw")
            stack.append((("sample",), 0.0, 1.0))
            samples += 1
            i += 1
        elif len(op) == 1 and op[0] in _CUE_ARITHMETIC and len(stack) >= 2:
            right, rlo, rhi = stack.pop()
            left, llo, lhi = stack.pop()
            if op[0] == "FADD":
                lo, hi = llo + rlo, lhi + rhi
            elif op[0] == "FMUL":
                lo, hi = llo * rlo, lhi * rhi
            elif rlo > 0:
                lo, hi = llo / rhi, lhi / rlo
            else:
                raise ValueError("world cue pitch may divide by zero")
            lo, hi = _cue_f32(lo), _cue_f32(hi)
            if not 0 <= lo <= hi <= 16:
                raise ValueError("world cue pitch outside reviewed range")
            stack.append(((op[0], left, right), lo, hi))
            i += 1
        else:
            raise ValueError("unresolved released world cue pitch")
        if len(stack) > 8:
            raise ValueError("oversized released world cue expression")
    if len(stack) != 1 or samples != int(sampled):
        raise ValueError("released world cue draw count changed")
    return stack[0][0]


def _world_cue(methods, rule):
    owner, names, descriptor = rule["owner"], rule["methods"], rule["descriptor"]
    bodies = [methods[owner, name, descriptor] for name in names if (owner, name, descriptor) in methods]
    if len(bodies) != 1 or not 2 <= len(bodies[0]) <= 16384 or bodies[0][0] not in {("STATIC",), ("INSTANCE",)}:
        raise ValueError("missing or ambiguous released world cue method")
    body = bodies[0][1:]
    calls = [i for i, op in enumerate(body) if len(op) == 4 and op[0] == "INVOKEVIRTUAL"
             and op[1] in _CUE_LEVELS and op[2:] in _CUE_CALLS]
    if len(calls) != 1:
        raise ValueError("missing or ambiguous released world cue call")
    call, = calls
    # The selected operand region feeds exactly one direct invocation. A
    # different predecessor into its middle could supply a different stack.
    starts = [i for i in range(max(0, call - 27), call - 3)
              if len(body[i]) == 4 and body[i][:2] == ("GETSTATIC", _CUE_EVENT_OWNER)
              and body[i][3] == f"L{SOUND};"]
    if len(starts) != 1:
        raise ValueError("missing or ambiguous released world cue event")
    start, = starts
    event = _CUE_EVENTS.get(body[start][2])
    category = body[start + 1]
    if (event is None or len(category) != 4
            or category[:2] != ("GETSTATIC", _CUE_SOURCE) or category[3] != f"L{_CUE_SOURCE};"
            or category[2] not in _CUE_CATEGORIES):
        raise ValueError("unreviewed released world cue event or category")
    edges = control_edges(body, value_returns=True)
    predecessors = control_predecessors(edges)
    if start not in control_reachable(edges, 0) or not linear_predecessors(predecessors, start, call + 1):
        raise ValueError("branched or unreachable released world cue operands")
    pitch = _cue_pitch(body[start + 3:call], sampled=rule["sample"])
    return dict(event=event, category=category[2], volume=_cue_float(body[start + 2]),
                sample=rule["sample"], pitch=pitch)


def released_world_cues(jar, policy, expected):
    import zipfile

    import port_probe
    import port_registry
    from port_classfile import method_descriptor
    from port_factory_receivers import ClassIndex, OWNER
    from port_jar import MAX_MEMBER, identifier

    if (not isinstance(policy, dict) or policy.keys() != {"namespace", "cues"}
            or not isinstance(policy["namespace"], str) or not identifier(policy["namespace"])
            or not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected)
            or not isinstance(policy["cues"], dict) or not 1 <= len(policy["cues"]) <= 128):
        raise ValueError("invalid pinned world cue policy")
    owners, methods = set(), set()
    for name, rule in policy["cues"].items():
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,95}", name)
                or not isinstance(rule, dict) or rule.keys() != {"owner", "methods", "descriptor", "sample"}
                or not isinstance(rule["owner"], str) or not OWNER.fullmatch(rule["owner"])
                or rule["owner"].startswith("net/minecraft/")
                or not isinstance(rule["methods"], list) or not 1 <= len(rule["methods"]) <= 2
                or any(not isinstance(n, str) or not re.fullmatch(r"[A-Za-z_$][\w$]{0,127}", n, re.ASCII)
                       for n in rule["methods"])
                or len(set(rule["methods"])) != len(rule["methods"])
                or method_descriptor(rule["descriptor"]) is None or type(rule["sample"]) is not bool):
            raise ValueError("invalid released world cue method binding")
        keys = {(rule["owner"], n, rule["descriptor"]) for n in rule["methods"]}
        if keys & methods:
            raise ValueError("duplicate released world cue method binding")
        methods.update(keys)
        owners.add(rule["owner"])
    release = Release(jar, normalize=False)
    if release.sha256 != expected or policy["namespace"] not in port_probe.java_ids(jar):
        raise ValueError("released world cue archive or namespace changed")
    registry = safe_path(port_registry.ASSETS / "sounds.json")
    if not registry.is_file():
        raise ValueError("target native sound registry is unavailable")
    values = decode(registry.read_bytes(), registry)[0]
    if not isinstance(values, (list, dict)):
        raise ValueError("invalid target native sound registry")
    chosen = {}
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"}, max_member=MAX_MEMBER)
        index.require(owners)
        for name, rule in sorted(policy["cues"].items()):
            cue = _world_cue(index.tables["--tables"], rule)
            key = cue["event"].removeprefix("minecraft:")
            if key not in values:
                raise ValueError("released world cue missing from the native sound registry: " + key)
            chosen[name] = cue
    return chosen


def _cue_pitch_rust(tree, parent=0, right=False):
    name, *values = tree
    if name == "literal":
        return repr(values[0])
    if name == "sample":
        return "sample"
    operator, precedence = _CUE_ARITHMETIC[name]
    lhs = _cue_pitch_rust(values[0], precedence)
    rhs = _cue_pitch_rust(values[1], precedence, True)
    text = f"{lhs} {operator} {rhs}"
    return f"({text})" if precedence < parent or right and precedence == parent else text


def world_cues_module(chosen):
    lines = ["// @generated by scripts/port_batch.py --initial-modules world_cues. Do not edit.",
             "", "#[derive(Clone, Copy)]", "pub(crate) struct WorldCue {",
             "    pub(crate) id: &'static str,", "    pub(crate) source: u8,",
             "    pub(crate) volume: f32,", "    pub(crate) pitch: fn(f32) -> f32,", "}", ""]
    for name, cue in sorted(chosen.items()):
        sample = "sample" if cue["sample"] else "_"
        lines.extend([f"pub(crate) const {name}: WorldCue = WorldCue {{",
                      f'    id: {json.dumps(cue["event"])},',
                      f'    source: moddedmc_api::effects::SOUND_{cue["category"]},',
                      f'    volume: {cue["volume"]!r},',
                      f'    pitch: |{sample}| {_cue_pitch_rust(cue["pitch"])},', "};", ""])
    return ("\n".join(lines)).encode()


def extract(jar):
    visitor = VoiceMethods()
    release = Release(jar, visitor)
    methods, = method_groups([visitor], "--mob-sounds")
    return release, analyze(visitor, release, methods), visitor.names


def suggestions(profiles, names, entities=None):
    result = {}
    for key, owner in species_classes(profiles, names, entities).items():
        row = profiles[owner]
        if row["supported"].keys() - {"volume"} and "volume" not in row["review"]:
            result[key] = {"class": owner, "events": sorted(row["supported"])}
    return result


def select(profiles, rules):
    if not isinstance(rules, dict) or not rules:
        raise ValueError("expected a map of species IDs to sound rules")
    chosen = {}
    for key, rule in sorted(rules.items()):
        if (not resource(key) or not isinstance(rule, dict) or rule.keys() - {"class", "events", "carrier", "catalog_only"}
                or type(rule.get("catalog_only", False)) is not bool
                or not isinstance(rule.get("class"), str) or not isinstance(rule.get("events"), list)
                or any(not isinstance(k, str) for k in rule["events"])
                or not set(rule["events"]) - {"volume"} or len(set(rule["events"])) != len(rule["events"])
                or "carrier" in rule and not resource(rule["carrier"])):
            raise ValueError(f"{key}: invalid mob sound rule")
        owner = rule["class"].replace(".", "/")
        if owner not in profiles:
            raise ValueError(f"{key}: no sound methods in {owner}")
        row = profiles[owner]
        if row.get("versioned_owner") == owner:
            raise ValueError(f"{key}: review versioned voice owner {owner}")
        fields = row["supported"]
        if "volume" in row["review"] or ("volume" in fields and "volume" not in rule["events"]):
            raise ValueError(f"{key}: review changed or unresolved sound volume")
        for field in rule["events"]:
            if field not in fields:
                reason = row["review"].get(field, "missing override")
                raise ValueError(f"{key}: {field}: {reason}")
        chosen[key] = {k: fields[k] for k in rule["events"]}
    return chosen


def catalogs(port, chosen):
    """Extend the local audio allowlist. Never prune cues a handwritten module may use."""
    events = {}
    for profile in chosen.values():
        for field, key in profile.items():
            if field != "volume" and key:
                namespace, name = item(key).split(":")
                events.setdefault(namespace, set()).add(name)
    additions = {}
    for namespace, names in sorted(events.items()):
        path = safe_path(port / f"resources/assets/{namespace}/moddedmc/local_sounds.json")
        existing = decode(path.read_bytes(), path)[0] if path.exists() else []
        if not isinstance(existing, list) or any(not isinstance(name, str) for name in existing):
            raise ValueError(f"{path}: invalid sound list")
        if missing := names - set(existing):
            additions[path] = (json.dumps(existing + sorted(missing), indent=2) + "\n").encode()
    return additions


def module(chosen, rules):
    generated = {k: v for k, v in chosen.items() if not rules[k].get("catalog_only")}
    if not generated:
        return None
    lines = [
        "// Generated by scripts/port_native.py from reviewed mob sound getters.",
        "use moddedmc_api::{",
        "    RegistrationError, Registry,",
        "    effects::{self, MobSoundProfile},",
        "};",
        "",
        "#[rustfmt::skip]",
        "pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {",
        "    let fx = effects::require().map_err(|_| RegistrationError::InvalidDefinition)?;",
        "    for (kind, ambient, hurt, death, voice_volume) in [",
    ]
    for key, profile in sorted(generated.items()):
        events = [f'Some("{profile[f]}")' if f in profile else "None" for f in ("ambient", "hurt", "death")]
        lines.append(f'        ("{key}", {", ".join(events)}, {profile.get("volume", 1.0)}),')
    lines.extend([
        "    ] {",
        "        fx.mob_sound_profile(registry, kind, &MobSoundProfile {",
        "            ambient, hurt, death, step: None, blocking_hurt: None, voice_volume,",
        "        })?;",
        "    }",
        "    Ok(())",
        "}",
    ])
    return ("\n".join(lines) + "\n").encode()


def scenario(package, chosen, *, client=False):
    if not re.fullmatch("[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package name")
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd difficulty normal",
             "cmd gamerule minecraft:spawn_mobs false", "cmd time set midnight",
             "botstart listener", r"await 30 \[bot\] joined as listener", "cmd gamemode creative listener",
             "cmd tp listener 4.5 152 2.5 0 0", r"await 30 \[bot\] teleported to .*4\.5.*152\.0.*2\.5",
             "await-cmd 30 ^Test passed$ && execute if loaded 4 152 5",
             "cmd fill 0 151 0 15 151 15 minecraft:stone", "cmd fill 0 152 0 15 160 15 minecraft:air"]
    if client:
        lines = ["seed 12345", "area 0 149 0 15 161 15", "properties gamemode=creative",
                 "gamerules deterministic", "start", "cmd difficulty normal", "cmd time set midnight",
                 "cmd fill 0 151 0 15 151 15 minecraft:stone", "cmd fill 0 152 0 15 160 15 minecraft:air",
                 "client join", 'client wait_resource_pack {"required":true,"timeout_ms":60000}',
                 'client camera {"pos":[4.5,152,2.5],"yaw":0,"pitch":10}', "client wait_chunks"]
    count = 0
    for key, row in sorted(chosen.items()):
        if not row.get("hurt") and not row.get("death"):
            continue
        label = f"voice{count}"
        lines.extend([f"# {key}", f'cmd summon {key} 4.5 152 5.5 '
                      f'{{NoAI:1b,PersistenceRequired:1b,Tags:["{label}"]}}'])
        verify = f'execute if entity @e[tag={label},type={key}]'
        if client:
            lines.extend(["tick 3", f"cmd {verify}", "expect ^Test passed"])
        else:
            lines.append(f"await-cmd 5 ^Test passed && {verify}")
        for field, amount in (("hurt", 1), ("death", 10000)):
            if row.get(field):
                if client:
                    # Bound the observation to this action, even when events reuse a key.
                    lines.append('client-step 2 wait_ticks {"ticks":2}')
                lines.append(f"cmd damage @e[tag={label},limit=1] {amount} minecraft:generic")
                if client:
                    lines.append(f'client-step 5 assert_sound {{"id":"{row[field]}","timeout_ms":8000}}')
                else:
                    lines.append(rf"await 3 \[bot\] (entity )?sound: {re.escape(row[field])}$")
        if not row.get("death"):
            lines.append(f"cmd kill @e[tag={label}]")
        count += 1
    if not count:
        raise ValueError("no audible hurt or death overrides to test")
    lines.extend(["client assert_no_render_errors", "stop"] if client else ["bot quit", "stop"])
    return ("\n".join(lines) + "\n").encode()


def run(args):
    release, profiles, names = extract(args.jar)
    rules = {} if args.mob_sounds is True else decode(args.mob_sounds.read_bytes(), args.mob_sounds)[0]
    chosen = {} if args.mob_sounds is True else select(profiles, rules)
    draft = suggestions(profiles, names)
    if args.json:
        print(json.dumps(dict(sha256=release.sha256, classes=profiles, selected=chosen, suggestions=draft),
                         indent=2, sort_keys=True))
    else:
        found = Counter(field for row in profiles.values() for field in row["supported"])
        pending = sum(len(row["review"]) for row in profiles.values())
        print(f"{len(profiles)} classes, {found.total()} supported sound overrides, {pending} for review. "
              f"Suggested {len(draft)} species. Selected {len(chosen)}.")
    destination = args.scenario or args.client_scenario
    if not (args.write or args.check or destination):
        return 0
    if not chosen or not (args.port / "Cargo.toml").is_file():
        raise ValueError("provide reviewed sound rules and a port with Cargo.toml")
    outputs, previous, additions = {}, {}, {}
    if args.write or args.check:
        additions = catalogs(args.port, chosen)
        path = args.port / "src/release_sounds.rs"
        if (body := module(chosen, rules)) is not None:
            outputs[path] = body
            if args.against:
                previous[path] = module(select(extract(args.against)[1], rules), rules)
        elif path.exists():
            raise ValueError(f"{path}: review the obsolete Rust module before switching to catalog only")
    if destination:
        if destination.exists() or destination.suffix != ".txt" or args.eat:
            raise ValueError("choose a new .txt sound scenario without --eat")
        outputs[destination] = scenario(args.port.name, chosen, client=bool(args.client_scenario))
    changes = changed_files(outputs, previous, not args.check) | additions
    if args.check:
        return int(bool(changes))
    write_files(changes)
    return 0
