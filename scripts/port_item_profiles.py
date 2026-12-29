"""Recognize reviewed thin item subclasses from a supplied dependency."""

import struct
from typing import NamedTuple

from port_classfile import (class_members, control_edges, control_predecessors, control_reachable, dense_array_rows,
                            linear_predecessors, method_parameters as java_parameters, owner_method_items,
                            parameter_slots)

ITEM = "net/minecraft/world/item/Item"
PROPS = ITEM + "$Properties"
CONSUMABLE = "vectorwing/farmersdelight/common/item/ConsumableItem"
# Farmer's Delight 1.3.4's inspected parent. Its constructors only initialize
# tooltip flags, affectConsumer is empty, and finishUsingItem returns the
# crafting container. A changed or shadowed parent needs a fresh review.
REVIEWED_PARENT = "8af6c2428e80b5d321794c39a18e07cf0603a635c51bee9a49e416f5d295cbdd"
PROFILE_NAMES = (b"getUseAnimation", b"getUseDuration", CONSUMABLE.encode())
MAX_PROFILE_BYTES = 2 << 20

STACK = f"L{ITEM}Stack;"
PLAYER = "net/minecraft/world/entity/player/Player"
LIVING = "Lnet/minecraft/world/entity/LivingEntity;"
LEVEL = "Lnet/minecraft/world/level/Level;"
HAND = "Lnet/minecraft/world/InteractionHand;"
FOOD = "net/minecraft/world/food/FoodProperties"
USE_ANIM = "net/minecraft/world/item/UseAnim"
RESULT = "net/minecraft/world/InteractionResultHolder"
ANIMATION = ("getUseAnimation", f"({STACK})L{USE_ANIM};")
DURATION = ("getUseDuration", f"({STACK}{LIVING})I")
USE = ("use", f"({LEVEL}L{PLAYER};{HAND})L{RESULT};")
CONSTRUCTORS = {f"(L{PROPS};{flags})V": flags for flags in ("", "Z", "ZZ")}


def load(slot):
    return "LOAD", str(slot)


def use_result(name):
    return "INVOKESTATIC", RESULT, name, f"(Ljava/lang/Object;)L{RESULT};"


FOOD_GET = ("INVOKEVIRTUAL", ITEM + "Stack", "getFoodProperties", f"({LIVING})L{FOOD};")
DRINK_GUARD = [
    ("INSTANCE",), load(2), load(3),
    ("INVOKEVIRTUAL", PLAYER, "getItemInHand", f"({HAND}){STACK}"),
    ("STORE", "4"), load(4), load(2), FOOD_GET, ("IFNULL", "24"),
    load(2), load(4), load(2), FOOD_GET, ("INVOKEVIRTUAL", FOOD, "canAlwaysEat", "()Z"),
    ("INVOKEVIRTUAL", PLAYER, "canEat", "(Z)Z"), ("IFEQ", "21"),
    load(2), load(3), ("INVOKEVIRTUAL", PLAYER, "startUsingItem", f"({HAND})V"),
    load(4), use_result("consume"), ("ARETURN",),
    load(4), use_result("fail"), ("ARETURN",),
    load(1), load(2), load(3),
    ("INVOKESTATIC", "net/minecraft/world/item/ItemUtils", "startUsingInstantly", USE[1]),
    ("ARETURN",),
]


class DrinkProfile(NamedTuple):
    constructors: frozenset[str]
    ticks: int


class Candidates:
    """Only send likely subclasses to the finite-method reader, never load them."""

    def __init__(self):
        self.classes = bytearray()
        self.exceeded = False

    def __call__(self, kind, path, raw):
        if (kind == "class" and not self.exceeded and not path.startswith("META-INF/")
                and all(marker in raw for marker in PROFILE_NAMES)):
            if len(self.classes) + 4 + len(raw) > MAX_PROFILE_BYTES:
                self.classes.clear()
                self.exceeded = True
                return
            self.classes.extend(struct.pack(">I", len(raw)))
            self.classes.extend(raw)


def reviewed(methods, hashes):
    if hashes.get(("class", CONSUMABLE + ".class")) != REVIEWED_PARENT:
        return {}
    shadowed = class_members(hashes).numeric_shadows
    if CONSUMABLE in shadowed:
        return {}
    by_owner = {}
    for (owner, name, desc), body in methods.items():
        by_owner.setdefault(owner, {})[name, desc] = body
    result = {}
    for owner, rows in by_owner.items():
        if owner in shadowed or ("class", owner + ".class") not in hashes:
            continue
        rows = dict(rows)
        if rows.pop(("<type>", CONSUMABLE), None) != [] or rows.pop(("<fields>", "-"), None) != []:
            continue
        if rows.pop(ANIMATION, None) != [
                ("INSTANCE",), ("GETSTATIC", USE_ANIM, "DRINK", f"L{USE_ANIM};"), ("ARETURN",)]:
            continue
        duration = rows.pop(DURATION, [])
        if (len(duration) != 3 or duration[0] != ("INSTANCE",) or duration[2] != ("IRETURN",)
                or len(duration[1]) != 2 or duration[1][0] != "INT"):
            continue
        if not duration[1][1].isdigit() or not 1 <= (ticks := int(duration[1][1])) <= 600:
            continue
        if rows.pop(USE, None) != DRINK_GUARD or not rows:
            continue
        constructors = set()
        for (name, desc), body in rows.items():
            if name != "<init>" or desc not in CONSTRUCTORS:
                break
            loads = [load(i) for i in range(2 + len(CONSTRUCTORS[desc]))]
            if body != [("INSTANCE",), *loads, ("INVOKESPECIAL", CONSUMABLE, "<init>", desc), ("RETURN",)]:
                break
            constructors.add(desc)
        else:
            result[owner] = DrinkProfile(frozenset(constructors), ticks)
    return result


DRINK_TIMING_MODULE = "src/release_drink_timing.rs"
DRINK_TIMING_RULES = "drink_timing-rules.json"
DRINK_ANIMATIONS = {ANIMATION, ("m_6164_", ANIMATION[1])}
DRINK_DURATIONS = {DURATION, ("getUseDuration", f"({STACK})I"), ("m_8105_", f"({STACK})I")}


def release_drink_timing(methods, item_class, getter_class):
    """Read the effective literal use clock, not an inferred admission or finish rule."""
    signatures = DRINK_ANIMATIONS | DRINK_DURATIONS
    names = {name for name, _ in signatures}
    if item_class != getter_class and (
        methods.get((item_class, "<type>", getter_class)) != []
        or any(key[1] in names for key, _ in owner_method_items(methods, item_class))
    ):
        raise ValueError("drink timeline has an unreviewed effective override or parent")
    if not any(True for _ in owner_method_items(methods, getter_class, "<type>")):
        raise ValueError("missing released drink clock owner")
    owned = {key[1:]: body for key, body in owner_method_items(methods, getter_class)
             if key[1] in names}
    animations = owned.keys() & DRINK_ANIMATIONS
    durations = owned.keys() & DRINK_DURATIONS
    if len(owned) != 2 or len(animations) != 1 or len(durations) != 1:
        raise ValueError("review ambiguous or incomplete drink timing signatures")
    if owned[next(iter(animations))] != [
        ("INSTANCE",), ("GETSTATIC", USE_ANIM, "DRINK", f"L{USE_ANIM};"), ("ARETURN",),
    ]:
        raise ValueError("expected released vanilla drink animation")
    duration = owned[next(iter(durations))]
    if (len(duration) != 3 or duration[0] != ("INSTANCE",) or duration[2] != ("IRETURN",)
            or len(duration[1]) != 2 or duration[1][0] != "INT"
            or not duration[1][1].isdigit() or not 1 <= int(duration[1][1]) <= 600):
        raise ValueError("expected a bounded literal drink duration")
    return int(duration[1][1])


def released_drink_module(jar, policy, expected=None):
    """Emit use metadata for real native registrants. Finish handlers remain Rust-owned."""
    import re
    import zipfile

    from port_factory_receivers import ClassIndex, OWNER
    from port_hooks import reviewed_gameplay_archive
    from port_jar import Release

    if (not isinstance(policy, dict) or policy.keys() - {"archive", "profiles"}
            or not isinstance(policy.get("profiles"), dict) or not 1 <= len(policy["profiles"]) <= 16):
        raise ValueError("expected named, reviewed drink timeline profiles")
    if "archive" in policy:
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    if not expected:
        raise ValueError("drink timeline requires an exact release pin")
    release = Release.members(jar)
    if release.sha256 != expected:
        raise ValueError("source release does not match the drink timeline pin")

    profiles, owners = policy["profiles"], set()
    for name, row in profiles.items():
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                or not isinstance(row, dict) or row.keys() != {"item_class", "getter_class"}
                or any(not isinstance(owner, str) or not OWNER.fullmatch(owner) for owner in row.values())):
            raise ValueError("invalid drink timeline class binding")
        owners.update(row.values())
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.add(owners)
        methods = index.tables["--tables"]
    lines = ["//! Generated from pinned literal drink getters; admission and finish are separate.", ""]
    for name, row in sorted(profiles.items()):
        ticks = release_drink_timing(methods, row["item_class"], row["getter_class"])
        lines.append(f'pub(crate) const {name}: (u16, &str) = ({ticks}, "drink");')
    return ("\n".join(lines) + "\n").encode()



ITEM_COOLDOWN_MODULE = "src/release_item_cooldowns.rs"
ITEM_COOLDOWN_RULES = "item_cooldowns-rules.json"
_COOLDOWNS = "net/minecraft/world/item/ItemCooldowns"
_USE_CONTEXT = "Lnet/minecraft/world/item/context/UseOnContext;"
_COOLDOWN_ADD = f"(L{ITEM};I)V"
_FORGE_ENCHANTMENT = "Lnet/minecraft/world/item/enchantment/Enchantment;"
_FORGE_HOLDER = "Lnet/minecraftforge/registries/RegistryObject;"
_FORGE_REG = "net/minecraftforge/registries/DeferredRegister"
_COOLDOWN_NAMES = {"addCooldown", "m_41524_"}
_COOLDOWN_GETTERS = {"getCooldowns", "m_36335_"}


def _cooldown_parameters(desc):
    if not isinstance(desc, str) or len(desc) > 512:
        raise ValueError("invalid item cooldown method signature")
    types = java_parameters(desc)
    if types is None or len(types) > 16:
        raise ValueError("unproved item cooldown parameters")
    return [(typ, load(slot)) for typ, slot in zip(types, parameter_slots(types, 1), strict=True)]


def _cooldown_arg(params, kind):
    found = [slot for typ, slot in params if typ == kind]
    if len(found) != 1:
        raise ValueError("missing unique original cooldown recipient or item argument")
    return found[0]


def _cooldown_edges(body):
    return control_edges(body, value_returns=True)


def _cooldown_reach(edges, start, *, omit=None, forward=False):
    return control_reachable(edges, start, omit, forward=forward)


def _cooldown_straight(body, start, stop):
    if start < 0 or stop > len(body):
        raise ValueError("truncated item cooldown operands")
    edges = _cooldown_edges(body)
    incoming = control_predecessors(edges)
    if start not in _cooldown_reach(edges, 0) or not linear_predecessors(incoming, start, stop):
        raise ValueError("unreachable or branched item cooldown operands")


def _cooldown_store(body, value):
    if len(value) != 2 or value[0] != "LOAD" or body.count(("STORE", value[1])) != 1:
        raise ValueError("item cooldown recipient or value is reassigned")
    return body.index(("STORE", value[1]))


def _cooldown_guard(body, branch, event, positive):
    """Require a specific actual branch to dominate its selected call or store.

    For an assignment within the original loop, compare a single forward
    traversal rather than confusing a later iteration with this branch.
    """
    edges = _cooldown_edges(body)
    op = body[branch]
    if len(op) != 2 or not op[1].isdigit():
        raise ValueError("invalid item cooldown branch")
    jump = int(op[1])
    if not branch < jump:
        raise ValueError("unproved backward cooldown branch")
    yes, no = (jump, branch + 1) if positive == "jump" else (branch + 1, jump)
    if (event not in _cooldown_reach(edges, yes, forward=True)
            or event in _cooldown_reach(edges, no, forward=True)
            or event in _cooldown_reach(edges, 0, omit=branch, forward=True)):
        raise ValueError("cooldown operation is not owned by the reviewed branch")


def _cooldown_player(body, params, recipient, call, local):
    if recipient == "player":
        if local != _cooldown_arg(params, f"L{PLAYER};") or ("STORE", local[1]) in body:
            raise ValueError("cooldown is not on the original Player argument")
        return
    if recipient == "context":
        context = _cooldown_arg(params, _USE_CONTEXT)
        p = _cooldown_store(body, local)
        if (p < 2 or p >= call or body[p - 2] != context or body[p - 1] not in {
                ("INVOKEVIRTUAL", _USE_CONTEXT[1:-1], name, f"()L{PLAYER};")
                for name in ("getPlayer", "m_43723_")}
                or ("STORE", context[1]) in body):
            raise ValueError("cooldown is not on the original item-use context Player")
        _cooldown_straight(body, p - 2, p + 1)
        if call in _cooldown_reach(_cooldown_edges(body), 0, omit=p):
            raise ValueError("original cooldown recipient acquisition does not dominate this call")
        return
    if recipient == "player_cast":
        living = _cooldown_arg(params, LIVING)
        p = _cooldown_store(body, local)
        if (p < 5 or p >= call or body[p - 2:p] != [living, ("CHECKCAST", PLAYER)]
                or body[p - 5:p - 3] != [living, ("INSTANCEOF", PLAYER)]
                or body[p - 3][0] != "IFEQ" or ("STORE", living[1]) in body):
            raise ValueError("cooldown recipient is not a Player cast from the releasing actor")
        _cooldown_guard(body, p - 3, call, "fallthrough")
        _cooldown_straight(body, p - 2, p + 1)
        if call in _cooldown_reach(_cooldown_edges(body), 0, omit=p):
            raise ValueError("original cooldown recipient acquisition does not dominate this call")
        return
    raise ValueError("unknown item cooldown recipient route")


def _cooldown_sites(methods, row):
    import re

    owner, names, desc = (row[key] for key in ("owner", "methods", "desc"))
    if (not isinstance(names, list) or not 1 <= len(names) <= 2
            or any(not isinstance(name, str) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", name) for name in names)):
        raise ValueError("invalid reviewed cooldown method")
    methods_here = [methods[(owner, name, desc)] for name in names if (owner, name, desc) in methods]
    if len(methods_here) != 1 or methods_here[0][:1] != [("INSTANCE",)] or len(methods_here[0]) > 4096:
        raise ValueError("missing or ambiguous released item cooldown callback")
    body = methods_here[0][1:]
    params = _cooldown_parameters(desc)
    calls = [i for i, op in enumerate(body) if len(op) == 4 and
             op[:2] == ("INVOKEVIRTUAL", _COOLDOWNS) and op[2] in _COOLDOWN_NAMES]
    if type(row["sites"]) is not int or not 1 <= row["sites"] <= 8 or len(calls) != row["sites"]:
        raise ValueError("review changed actual item cooldown call sites")
    result = []
    if ("STORE", "0") in body:
        raise ValueError("item cooldown self receiver is reassigned")
    for call in calls:
        if (call < 4 or body[call][3] != _COOLDOWN_ADD or body[call - 2] != load(0)
                or body[call - 3] not in {
                    ("INVOKEVIRTUAL", PLAYER, name, f"()L{_COOLDOWNS};") for name in _COOLDOWN_GETTERS}
                or len(body[call - 4]) != 2 or body[call - 4][0] != "LOAD"):
            raise ValueError("cooldown does not target the original own item on its Player")
        _cooldown_player(body, params, row["recipient"], call, body[call - 4])
        _cooldown_straight(body, call - 4, call + 1)
        result.append((call, body[call - 1], body[call - 4]))
    return body, params, result


def _cooldown_literal(op):
    if len(op) != 2 or op[0] != "INT" or not op[1].isdigit() or not 1 <= int(op[1]) <= 120000:
        raise ValueError("expected bounded released literal cooldown")
    return int(op[1])


def _cooldown_enchantment(methods, rule, stack):
    import re

    if (not isinstance(rule, dict) or set(rule) != {"registry", "namespace", "field", "path"}
            or any(not isinstance(v, str) for v in rule.values())
            or not re.fullmatch(r"[a-z][a-z0-9_]*", rule["namespace"])
            or not re.fullmatch(r"[A-Z][A-Z0-9_]*", rule["field"])
            or not re.fullmatch(r"[a-z][a-z0-9_]*", rule["path"])):
        raise ValueError("invalid cooldown enchantment registration")
    registry = rule["registry"]
    code = methods.get((registry, "<clinit>", "()V"), [])
    field = ("PUTSTATIC", registry, rule["field"], _FORGE_HOLDER)
    register = ("PUTSTATIC", registry, "DEF_REG", f"L{_FORGE_REG};")
    if code.count(field) != 1 or code.count(register) != 1:
        raise ValueError("unproved exact cooldown enchantment registration")
    n, r = code.index(field), code.index(register)
    if (not 4 <= n or not 3 <= r < n
            or code[r - 3:r] != [
                ("GETSTATIC", "net/minecraftforge/registries/ForgeRegistries", "ENCHANTMENTS",
                 "Lnet/minecraftforge/registries/IForgeRegistry;"), ("STRING", rule["namespace"]),
                ("INVOKESTATIC", _FORGE_REG, "create",
                 f"(Lnet/minecraftforge/registries/IForgeRegistry;Ljava/lang/String;)L{_FORGE_REG};")]
            or code[n - 4:n - 2] != [
                ("GETSTATIC", registry, "DEF_REG", f"L{_FORGE_REG};"), ("STRING", rule["path"])]
            or len(code[n - 2]) != 7 or code[n - 2][:5] != (
                "LAMBDA", "get", "()Ljava/util/function/Supplier;", "STATIC", registry)
            or code[n - 1] != ("INVOKEVIRTUAL", _FORGE_REG, "register",
                               f"(Ljava/lang/String;Ljava/util/function/Supplier;){_FORGE_HOLDER}")):
        raise ValueError("cooldown enchantment is not the reviewed registered field")
    return [
        stack, ("GETSTATIC", registry, rule["field"], _FORGE_HOLDER),
        ("INVOKEVIRTUAL", _FORGE_HOLDER[1:-1], "get", "()Ljava/lang/Object;"),
        ("CHECKCAST", _FORGE_ENCHANTMENT[1:-1]),
        ("INVOKEVIRTUAL", STACK[1:-1], "getEnchantmentLevel", f"({_FORGE_ENCHANTMENT})I"),
    ]


def _cooldown_affine(methods, row, body, params, sites):
    if len(sites) != 1:
        raise ValueError("affine cooldown requires one actual call")
    (call, value, _), = sites
    n = _cooldown_store(body, value)
    stack = _cooldown_arg(params, STACK)
    enchantment = _cooldown_enchantment(methods, row["enchantment"], stack)
    # Actual local expression: base + same stack's exact enchantment level * step.
    if (n < 9 or n >= call or body[n - 8:n - 3] != enchantment
            or body[n - 2:n] != [("IMUL",), ("IADD",)] or ("STORE", stack[1]) in body):
        raise ValueError("unproved affine cooldown expression")
    base, step = _cooldown_literal(body[n - 9]), _cooldown_literal(body[n - 3])
    if base + 65535 * step > (1 << 32) - 1:
        raise ValueError("affine cooldown exceeds native representation")
    _cooldown_straight(body, n - 9, n + 1)
    # The same saved local must be used for all actual typed summon durations.
    # The port may reuse this release duration for the originating operation.
    peers = row["shared_duration"]
    if not isinstance(peers, dict) or set(peers) != {"method", "descriptor", "calls"}:
        raise ValueError("invalid shared cooldown duration binding")
    invocations = [i for i, op in enumerate(body) if len(op) == 4 and
                   op[0] in {"INVOKEVIRTUAL", "INVOKESPECIAL", "INVOKESTATIC"}
                   and op[1:] == (row["owner"], peers["method"], peers["descriptor"])]
    if (type(peers["calls"]) is not int or not 1 <= peers["calls"] <= 8
            or len(invocations) != peers["calls"]
            or any(i <= n or body[i - 1] != value for i in invocations)):
        raise ValueError("shared originating duration differs from actual cooldown")
    return base, step


def _cooldown_hand_stack(body, params, player):
    hand = _cooldown_arg(params, HAND)
    fetch = [i for i, op in enumerate(body) if len(op) == 4 and
             op[0] == "INVOKEVIRTUAL" and op[1] in {PLAYER, LIVING[1:-1]}
             and op[2] in {"getItemInHand", "m_21120_"} and op[3] == f"({HAND}){STACK}"
             and i >= 2 and body[i - 2:i] == [player, hand]]
    if len(fetch) != 1:
        raise ValueError("unproved selected-hand item for cooldown expression")
    n, = fetch
    if body[n + 1][0] != "STORE":
        raise ValueError("selected-hand item is not retained")
    value = load(body[n + 1][1])
    if _cooldown_store(body, value) != n + 1:
        raise ValueError("selected-hand item is reassigned")
    return value


def _cooldown_predicate(body, expression, event):
    found = [i + len(expression) for i in range(len(body) - len(expression))
             if body[i:i + len(expression)] == expression]
    if len(found) != 1 or body[found[0]][0] != "IFLE":
        raise ValueError("unproved positive enchantment cooldown assignment")
    branch, = found
    _cooldown_straight(body, branch - len(expression), branch + 1)
    _cooldown_guard(body, branch, event, "fallthrough")
    return branch


def _cooldown_ordered(methods, row, body, params, sites):
    """Select the real sneak hex vs separate ordered peppermint assignments.

    The underlying action and its paid/canceled execution stay with the port.
    """
    literal = [(pc, value, player) for pc, value, player in sites if value[0] == "INT"]
    local = [(pc, value, player) for pc, value, player in sites if value[0] == "LOAD"]
    if len(literal) != 1 or len(local) != 1:
        raise ValueError("expected distinct literal and assigned-local spell cooldown paths")
    (hex_pc, hex_value, player), = literal
    (mint_pc, mint_value, player2), = local
    if player != player2:
        raise ValueError("spell cooldown actor changed between cast paths")
    hex_value = _cooldown_literal(hex_value)
    hex_tests = [i for i, op in enumerate(body) if len(op) == 4 and op[:2] == ("INVOKEVIRTUAL", PLAYER)
                 and op[2] in {"isShiftKeyDown", "m_6047_"} and op[3] == "()Z"
                 and i > 0 and body[i - 1] == player and body[i + 1][0] == "STORE"]
    if len(hex_tests) != 1:
        raise ValueError("unproved sneak cast selection")
    h, = hex_tests
    hex_local = load(body[h + 1][1])
    if _cooldown_store(body, hex_local) != h + 1:
        raise ValueError("sneak cast selection is reassigned")
    branches = [i for i, op in enumerate(body) if op[0] == "IFEQ" and i > h and body[i - 1] == hex_local]
    if len(branches) != 1:
        raise ValueError("unproved two native spell branches")
    branch, = branches
    _cooldown_guard(body, branch, hex_pc, "fallthrough")
    _cooldown_guard(body, branch, mint_pc, "jump")
    mint_start = int(body[branch][1])
    stores = [i for i in range(mint_start, mint_pc) if body[i] == ("STORE", mint_value[1])]
    if not (len(stores) == 3 and branch < hex_pc < mint_start <= stores[0] < stores[1] < stores[2] < mint_pc):
        raise ValueError("review changed cast cooldown assignment count or precedence")
    base, straight, seek = (_cooldown_literal(body[i - 1]) for i in stores)
    for s in stores:
        _cooldown_straight(body, s - 1, s + 1)
    stack = _cooldown_hand_stack(body, params, player)
    straight_check = _cooldown_enchantment(methods, row["straight"], stack)
    seek_check = _cooldown_enchantment(methods, row["seek"], stack)
    straight_branch = _cooldown_predicate(body, straight_check, stores[1])
    seek_branch = _cooldown_predicate(body, seek_check, stores[2])
    if not stores[0] < straight_branch < stores[1] < seek_branch < stores[2]:
        raise ValueError("actual peppermint priorities no longer occur in the same order")
    target = row["target"]
    if (not isinstance(target, dict) or set(target) != {"owner", "method", "desc", "distance"}
            or not isinstance(target["distance"], str)):
        raise ValueError("invalid target-dependent cooldown policy")
    world = _cooldown_arg(params, LEVEL)
    target_call = ("INVOKESTATIC", target["owner"], target["method"], target["desc"])
    query = [i for i, op in enumerate(body) if op == target_call
             and body[i - 3:i] == [world, player, ("DOUBLE", target["distance"])]
             and i + 1 < len(body) and body[i + 1][0] == "STORE"]
    if len(query) != 1:
        raise ValueError("seek duration does not use the actual looked-at target")
    q, = query
    held_target = load(body[q + 1][1])
    if _cooldown_store(body, held_target) != q + 1:
        raise ValueError("seek target local is reassigned")
    # Non-null target must gate the exact seek-enchantment comparison.
    nonnull = seek_branch - len(seek_check) - 1
    if (nonnull < 1 or body[nonnull - 1] != held_target or body[nonnull][0] != "IFNULL"
            or body[nonnull][1] != body[seek_branch][1]):
        raise ValueError("seek cooldown is not gated by the original non-null target")
    _cooldown_guard(body, nonnull, stores[2], "fallthrough")
    # The released peppermint loop actually executes at least once for a
    # nonnegative registered enchantment level. Neither predicate changes
    # within its iterations, so the later seek assignment overrides straight.
    count_read = _cooldown_enchantment(methods, row["count"], stack)
    counts = [i for i in range(mint_start + 1, stores[0] - len(count_read))
              if body[i:i + len(count_read)] == count_read
              and body[i + len(count_read)][0] == "IADD"
              and body[i + len(count_read) + 1][0] == "STORE"]
    if len(counts) != 1:
        raise ValueError("unproved peppermint iteration count")
    count_pc, = counts
    _cooldown_literal(body[count_pc - 1])
    count_store = count_pc + len(count_read) + 1
    count = load(body[count_store][1])
    if ("STORE", count[1]) in body[count_store + 1:mint_pc]:
        raise ValueError("peppermint count is reassigned")
    loops = [i for i in range(stores[0] + 1, straight_branch - len(straight_check))
             if body[i:i + 1] == [("INT", "0")] and i + 4 < len(body)
             and body[i + 1][0] == "STORE" and body[i + 2] == load(body[i + 1][1])
             and body[i + 3] == count and body[i + 4][0] == "IF_ICMPGE"]
    if len(loops) != 1:
        raise ValueError("unproved positive peppermint iteration")
    loop, = loops
    end = int(body[loop + 4][1])
    iterator = body[loop + 1][1]
    if (not stores[2] < end <= mint_pc
            or body[end - 2:end] != [("INC", iterator, "1"), ("GOTO", str(loop + 2))]
            or body[loop + 5:end].count(stack) != 2
            or ("STORE", held_target[1]) in body[loop + 5:end]):
        raise ValueError("peppermint cooldown predicates or iteration custody changed")
    # Both conditions must independently permit reaching the seek branch. This
    # prevents treating a later exclusive alternative as an overriding rule.
    edges = _cooldown_edges(body)
    if not all(nonnull in _cooldown_reach(edges, start, forward=True)
               for start in (stores[1], int(body[straight_branch][1]))):
        raise ValueError("seek cooldown is not independent of the straight cast")
    return hex_value, base, straight, seek


_WEAR_STACK = ITEM + "Stack"
_WEAR_SLOT = "net/minecraft/world/entity/EquipmentSlot"
_WEAR_CONSUMER = "Ljava/util/function/Consumer;"
_WEAR_GET_HAND = f"(){HAND}"
_WEAR_SLOT_FOR_HAND = f"({HAND})L{_WEAR_SLOT};"
_WEAR_DIRECT = {"hurtAndBreak", "m_41622_"}
_WEAR_SELECTED_GET = {
    ("INVOKEVIRTUAL", owner, name, f"({HAND}){STACK}")
    for owner in (PLAYER, LIVING[1:-1]) for name in ("getItemInHand", "m_21120_")
}


def _wear_method(methods, row):
    signatures = [(row["owner"], name, row["desc"]) for name in row["methods"]]
    found = [key for key in signatures if key in methods]
    marker = "STATIC" if row["registration"]["kind"] == "module_event" else "INSTANCE"
    if len(found) != 1 or methods[found[0]][:1] != [(marker,)]:
        raise ValueError("missing or ambiguous actual item wear callback")
    body = methods[found[0]][1:]
    if not body or len(body) > 4096:
        raise ValueError("unbounded item wear callback")
    params = _cooldown_parameters(row["desc"])
    if marker == "STATIC":
        params = [(typ, load(int(slot[1]) - 1)) for typ, slot in params]
    return found[0], body, params


def _wear_registrations(methods, row, chosen):
    """Bind the cost to the actual published factory or forwarded module action."""
    import port_registrate as registrate

    registration = row["registration"]
    kind = registration["kind"]
    owner = row["owner"]
    if kind == "module_event":
        event = registration["event"]
        event_owner = "org/violetmoon/zeta/event/play/entity/player/ZRightClickBlock"
        signature = f"(L{event_owner};)V"
        callback = methods.get((owner, event, signature), [])
        call = ("INVOKESTATIC", *chosen)
        if callback[:1] != [("INSTANCE",)] or callback.count(call) != 1:
            raise ValueError("unproved active released harvesting event forwarder")
        body = callback[1:]
        end = body.index(call)
        getters = [
            ("getPlayer", f"()L{PLAYER};"),
            ("getHand", _WEAR_GET_HAND),
            ("getPos", "()Lnet/minecraft/core/BlockPos;"),
            ("getHitVec", "()Lnet/minecraft/world/phys/BlockHitResult;"),
        ]
        if end < 8:
            raise ValueError("truncated event-owned action arguments")
        for index, (name, desc) in enumerate(getters):
            source = body[end - 8 + 2 * index:end - 6 + 2 * index]
            valid_owners = {event_owner}
            if name == "getPlayer":
                valid_owners.add("org/violetmoon/zeta/event/bus/helpers/PlayerGetter")
            if (len(source) != 2 or source[0] != load(1)
                    or source[1] not in {("INVOKEINTERFACE", cls, name, desc)
                                         for cls in valid_owners}):
                raise ValueError("harvesting event did not forward its original arguments")
        _cooldown_straight(body, end - 8, end + 1)
        return

    registry, namespace = registration["registry"], registration["namespace"]
    for path in registration["items"]:
        holder, chain, result = registered_tool_chain(methods, registry, path)
        if kind == "registrate":
            if (registrate.registered_namespace(methods, holder) != namespace
                    or result[-1] != f"L{registrate.ENTRY};"
                    or len(chain) < 3 or len(chain[0]) != 7
                    or chain[0][4] != owner):
                raise ValueError("item wear source is not the registered item constructor")
            # Reuse the complete existing constructor/ordered builder parser,
            # including the released red sandpaper's tooltip alias.
            registrate.tool_builder(methods, registry, chain)
        else:
            factory = deferred_item_factory(methods, holder, chain, namespace, path)
            body = methods.get(factory[4:], [])
            if (result[-1] != "Lnet/minecraftforge/registries/RegistryObject;"
                    or body[:3] != [("STATIC",), ("NEW", owner), ("DUP",)]
                    or body[-1:] != [("ARETURN",)] or len(body) < 5
                    or body[-2][:3] != ("INVOKESPECIAL", owner, "<init>")
                    or sum(op[0] == "ARETURN" for op in body) != 1
                    or any(op[0].startswith(("IF", "GOTO", "RETURN")) for op in body[:-1])):
                raise ValueError("item wear source is not the registered Forge allocation")


def _wear_choice(body, start, hand):
    """The opposite-stack source is the real selected hand's other arm."""
    main = ("GETSTATIC", HAND[1:-1], "MAIN_HAND", HAND)
    off = ("GETSTATIC", HAND[1:-1], "OFF_HAND", HAND)
    # MCPConfig 1.20.1 retains the two original enum member names.
    if start < 0 or start + 6 >= len(body):
        raise ValueError("truncated opposite hand source")
    selected, field, branch, yes, jump, no = body[start:start + 6]
    if (selected != hand or field != main or len(branch) != 2
            or branch[1] != str(start + 5) or jump != ("GOTO", str(start + 6))):
        raise ValueError("opposite hand is not selected from the original hand")
    if ((branch[0] == "IF_ACMPNE" and not (yes == off and no == main))
            or (branch[0] == "IF_ACMPEQ" and not (yes == main and no == off))
            or branch[0] not in {"IF_ACMPNE", "IF_ACMPEQ"}):
        raise ValueError("changed released opposite-hand choice")
    edges = _cooldown_edges(body)
    predecessors = control_predecessors(edges)
    incoming = [predecessors[i] for i in range(start + 1, start + 7)]
    expected = [{start}, {start + 1}, {start + 2}, {start + 3},
                {start + 2}, {start + 4, start + 5}]
    if incoming != expected or start not in _cooldown_reach(edges, 0):
        raise ValueError("opposite hand operand can be bypassed or replaced")


def _wear_operand_source(body, params, stack, actor, call, expected):
    if stack[0] != "LOAD" or len(stack) != 2 or actor[0] != "LOAD":
        raise ValueError("wear is not on a retained original stack/actor")
    actor_args = [arg for typ, arg in params if typ in {f"L{PLAYER};", LIVING}]
    if actor_args != [actor] or ("STORE", actor[1]) in body:
        raise ValueError("wear targets an unrelated acting entity")
    if "argument" in expected:
        if stack != _cooldown_arg(params, STACK) or ("STORE", stack[1]) in body:
            raise ValueError("wear targets a substituted stack argument")
        return "argument"
    if "selected" not in expected and "opposite" not in expected:
        raise ValueError("unknown actual wear receiver")
    hand = _cooldown_arg(params, HAND)
    if ("STORE", hand[1]) in body:
        raise ValueError("the original action hand was reassigned")
    selected = _cooldown_hand_stack(body, params, actor)
    store = _cooldown_store(body, stack)
    edges = _cooldown_edges(body)
    if store >= call or call in _cooldown_reach(edges, 0, omit=store):
        raise ValueError("actual stack acquisition does not dominate this wear")
    if stack == selected and "selected" in expected:
        _cooldown_straight(body, store - 3, store + 1)
        return "selected"
    if ("opposite" not in expected or store < 8 or body[store - 1] not in _WEAR_SELECTED_GET
            or body[store - 8] != actor):
        raise ValueError("wear targets an unrelated local stack")
    _wear_choice(body, store - 7, hand)
    return "opposite"


def _wear_literal(op):
    if len(op) != 2 or op[0] != "INT" or not op[1].isdigit() or not 1 <= int(op[1]) <= 32767:
        raise ValueError("expected a bounded literal item-action durability amount")
    return int(op[1])


def _wear_profile(methods, row):
    from collections import Counter

    chosen, body, params = _wear_method(methods, row)
    _wear_registrations(methods, row, chosen)
    form, expected = row["form"], row["receivers"]
    calls = [i for i, op in enumerate(body) if len(op) == 4
             and op[:2] == ("INVOKEVIRTUAL", _WEAR_STACK) and op[2] in _WEAR_DIRECT]
    if len(calls) != sum(expected.values()):
        raise ValueError("changed released item wear call-site count")
    receivers, amounts = Counter(), []
    for call in calls:
        signature = body[call][3]
        if form == "consumer":
            if call < 4 or signature != f"(I{LIVING}{_WEAR_CONSUMER})V":
                raise ValueError("changed Forge item wear signature")
            callback = body[call - 1]
            if (len(callback) != 7 or callback[:2] != ("LAMBDA", "accept")
                    or callback[3] != "STATIC" or callback[4] != row["owner"]):
                raise ValueError("invalid original wear feedback callback")
            if callback[2] == f"(){_WEAR_CONSUMER}":
                capture, capture_type = [], ""
            elif callback[2] == f"({HAND}){_WEAR_CONSUMER}":
                capture, capture_type = [_cooldown_arg(params, HAND)], HAND
            else:
                raise ValueError("unknown wear callback captured operands")
            if callback[6] not in {f"({capture_type}{LIVING})V", f"({capture_type}L{PLAYER};)V"}:
                raise ValueError("changed original break callback signature")
            start = call - 4 - len(capture)
            if start < 0 or body[start + 3:call - 1] != capture:
                raise ValueError("changed actual break callback capture")
        elif form == "actor_slot":
            start = call - 6
            if (start < 0 or signature != f"(I{LIVING}L{_WEAR_SLOT};)V"
                    or body[start + 3] != body[start + 2]
                    or body[start + 4] != ("INVOKEVIRTUAL", LIVING[1:-1], "getUsedItemHand", _WEAR_GET_HAND)
                    or body[start + 5] != ("INVOKESTATIC", LIVING[1:-1], "getSlotForHand", _WEAR_SLOT_FOR_HAND)):
                raise ValueError("wear slot is not derived from the original using actor")
        elif form == "main_slot":
            start = call - 5
            if (start < 0 or signature != f"(I{LIVING}L{_WEAR_SLOT};)V"
                    or body[start + 3] != ("GETSTATIC", HAND[1:-1], "MAIN_HAND", HAND)
                    or body[start + 4] not in {("INVOKESTATIC", cls, "getSlotForHand", _WEAR_SLOT_FOR_HAND)
                                               for cls in (PLAYER, LIVING[1:-1])}):
                raise ValueError("wear is not followed by the released main-hand slot operand")
        else:
            raise ValueError("unsupported released item wear expression")
        _cooldown_straight(body, start, call + 1)
        route = _wear_operand_source(body, params, body[start], body[start + 2], call, expected)
        receivers[route] += 1
        amounts.append(_wear_literal(body[start + 1]))
    if receivers != expected or len(set(amounts)) != 1:
        raise ValueError("released wear receiver or literal changed; review native action owners")
    return amounts[0]


def _wear_policies(raw, owners):
    import re
    from port_factory_receivers import OWNER

    if not isinstance(raw, dict) or len(raw) > 32:
        raise ValueError("invalid reviewed item action wear profiles")
    for name, row in raw.items():
        required = {"owner", "methods", "desc", "registration", "form", "receivers"}
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                or not isinstance(row, dict) or not required <= row.keys()
                or row.keys() - required - {"duration", "native_unsigned"}
                or not isinstance(row["owner"], str) or not OWNER.fullmatch(row["owner"])
                or not isinstance(row["methods"], list) or not 1 <= len(row["methods"]) <= 2
                or any(not isinstance(v, str) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", v)
                       for v in row["methods"]) or len(set(row["methods"])) != len(row["methods"])
                or any(flag in row and type(row[flag]) is not bool
                       for flag in ("duration", "native_unsigned"))):
            raise ValueError("invalid released item wear class/method")
        _cooldown_parameters(row["desc"])
        forms = {"consumer": {"selected", "opposite", "argument"},
                 "actor_slot": {"argument"}, "main_slot": {"selected"}}
        if (not isinstance(row["form"], str) or row["form"] not in forms
                or not isinstance(row["receivers"], dict) or not row["receivers"]
                or not set(row["receivers"]) <= forms[row["form"]]
                or any(type(v) is not int or not 1 <= v <= 4 for v in row["receivers"].values())
                or sum(row["receivers"].values()) > 8
                or ("argument" in row["receivers"] and len(row["receivers"]) != 1)):
            raise ValueError("invalid reviewed wear operands")
        registration = row["registration"]
        if not isinstance(registration, dict):
            raise ValueError("expected actual wear registration proof")
        kind = registration.get("kind")
        if kind == "module_event":
            if (set(registration) != {"kind", "event"} or row["form"] != "main_slot"
                    or not isinstance(registration["event"], str)
                    or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", registration["event"])):
                raise ValueError("invalid module-owned wear action")
        else:
            if (kind not in {"forge", "registrate"} or set(registration) != {
                    "kind", "registry", "namespace", "items"}
                    or not isinstance(registration["registry"], str) or not OWNER.fullmatch(registration["registry"])
                    or not isinstance(registration["namespace"], str)
                    or not re.fullmatch(r"[a-z][a-z0-9_]*", registration["namespace"])
                    or not isinstance(registration["items"], list) or not 1 <= len(registration["items"]) <= 8
                    or any(not isinstance(v, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", v)
                           for v in registration["items"])
                    or len(set(registration["items"])) != len(registration["items"])
                    or (kind == "forge" and row["form"] != "consumer")
                    or (kind == "registrate" and row["form"] != "actor_slot")):
                raise ValueError("invalid actual registered item wear source")
            owners.add(registration["registry"])
            if kind == "registrate":
                owners.add("com/simibubi/create/Create")
        owners.add(row["owner"])


def _wear_duration(methods, owner):
    code = methods.get((owner, *DURATION), [])
    if len(code) != 3 or code[:1] != [("INSTANCE",)] or code[-1:] != [("IRETURN",)]:
        raise ValueError("unproved literal timed item action duration")
    return _wear_literal(code[1])


def released_cooldown_module(jar, policy, expected=None):
    """Generate reviewed original item cooldowns and literal action wear operands."""
    import re
    import zipfile

    from port_factory_receivers import ClassIndex, OWNER
    from port_jar import Release

    if (not isinstance(policy, dict) or not {"sha256", "profiles"} <= policy.keys()
            or policy.keys() - {"sha256", "profiles", "wear_profiles"}
            or not isinstance(policy["sha256"], str) or not re.fullmatch("[0-9a-f]{64}", policy["sha256"])
            or expected is not None and expected != policy["sha256"]
            or not isinstance(policy["profiles"], dict) or len(policy["profiles"]) > 64):
        raise ValueError("invalid pinned item action profiles")
    wear = policy.get("wear_profiles", {})
    if not policy["profiles"] and not wear:
        raise ValueError("empty item action profiles")
    release = Release.members(jar)
    if release.sha256 != policy["sha256"]:
        raise ValueError("source release differs from exact cooldown pin")
    owners = set()
    for name, row in policy["profiles"].items():
        required = {"owner", "methods", "desc", "recipient", "sites", "form"}
        if (not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name) or not isinstance(row, dict)
                or not required.issubset(row) or not isinstance(row["owner"], str)
                or not OWNER.fullmatch(row["owner"])):
            raise ValueError("invalid cooldown owner")
        form = row["form"]
        if not isinstance(form, str):
            raise ValueError("invalid cooldown expression form")
        extra = {"literal": set(), "affine": {"enchantment", "shared_duration"},
                 "ordered": {"straight", "seek", "count", "target"}}.get(form)
        if extra is None or set(row) != required | extra:
            raise ValueError("invalid cooldown expression policy")
        owners.add(row["owner"])
        for key in ("enchantment", "straight", "seek", "count"):
            if key in row:
                if not isinstance(row[key], dict) or not isinstance(row[key].get("registry"), str):
                    raise ValueError("invalid cooldown enchantment owner")
                owners.add(row[key]["registry"])
    _wear_policies(wear, owners)
    if any(not OWNER.fullmatch(owner) for owner in owners):
        raise ValueError("invalid selected item action class")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"})
        index.require(owners)
        methods = index.tables["--typed-tables"]
    if any(not any(key[:2] == (owner, "<type>") for key in methods) for owner in owners):
        raise ValueError("missing exact original cooldown class")
    lines = ["//! Generated from actual released item cooldown operations; admission stays with the port.", ""]
    for name, row in sorted(policy["profiles"].items()):
        body, params, sites = _cooldown_sites(methods, row)
        if row["form"] == "literal":
            values = [_cooldown_literal(value) for _, value, _ in sites]
            if len(set(values)) != 1:
                raise ValueError(f"{name}: reviewed item cooldown sites no longer agree")
            lines += [f"pub(crate) const {name}: u32 = {values[0]};", ""]
        elif row["form"] == "affine":
            base, step = _cooldown_affine(methods, row, body, params, sites)
            lines += [f"pub(crate) fn {name.lower()}(level: u16) -> u32 {{",
                      f"    {base} + {step} * u32::from(level)", "}", ""]
        else:
            hex_value, base, straight, seek = _cooldown_ordered(methods, row, body, params, sites)
            lines += [f"pub(crate) const {name}_HEX: u32 = {hex_value};", "",
                      f"pub(crate) const fn {name.lower()}_mint_cooldown(straight: bool, seeking: bool) -> u32 {{",
                      "    if seeking {", f"        {seek}", "    } else if straight {", f"        {straight}",
                      "    } else {", f"        {base}", "    }", "}", ""]
    if wear:
        lines += ["// Released wear is a requested amount, not a new action or damage authority.", ""]
    for name, row in sorted(wear.items()):
        value = _wear_profile(methods, row)
        symbols = [f"{name}_WEAR"]
        if row.get("duration", False):
            symbols.append(f"{name}_USE_TICKS")
        if any(any(line.startswith(f"pub(crate) const {symbol}:") for line in lines) for symbol in symbols):
            raise ValueError("duplicate generated item action symbol")
        native_amount = "u32" if row.get("native_unsigned", False) else "i32"
        lines += [f"pub(crate) const {name}_WEAR: {native_amount} = {value};"]
        if row.get("duration", False):
            lines += [f"pub(crate) const {name}_USE_TICKS: u16 = {_wear_duration(methods, row['owner'])};"]
        lines.append("")
    return ("\n".join(lines).rstrip() + "\n").encode()


def component_properties(code, current):
    """Read a straight-line Item.Properties chain; a default is not an overwrite."""
    rarity = "net/minecraft/world/item/Rarity"
    fire = False
    while code:
        arg = code[0]
        if len(code) >= 2 and arg[0] == "INT" and code[1][:2] == ("INVOKEVIRTUAL", PROPS):
            name, desc = code[1][2:]
            value = int(arg[1])
            if desc != f"(I)L{PROPS};" or not 1 <= value <= 65535:
                raise ValueError("unrepresentable tool property")
            if name in {"durability", "m_41503_"}:
                current = value
            elif name in {"defaultDurability", "m_41499_"}:
                current = value if current is None else current
            elif name not in {"stacksTo", "m_41487_"} or value != 1:
                raise ValueError("unreviewed stack or numeric setter")
            code = code[2:]
        elif (len(code) >= 2 and arg[0] == "GETSTATIC" and arg[-1] == f"L{rarity};"
              and code[1][:2] == ("INVOKEVIRTUAL", PROPS) and code[1][2] in {"rarity", "m_41497_"}
              and code[1][-1] == f"(L{rarity};)L{PROPS};"):
            code = code[2:]
        elif (arg[:2] == ("INVOKEVIRTUAL", PROPS) and arg[2] in {"fireResistant", "m_41486_"}
              and arg[3] == f"()L{PROPS};"):
            fire = True
            code = code[1:]
        elif arg == ("INVOKEVIRTUAL", PROPS, "useBlockDescriptionPrefix", f"()L{PROPS};"):
            code = code[1:]
        else:
            raise ValueError("review computed or unknown tool property")
    return current, fire


def tool_properties(code, current):
    return component_properties(code, current)[0]


def constructor_wear(methods, klass, current):
    """Follow the actual Properties instance into Item, not an adjacent integer."""
    desc = f"(L{PROPS};)V"
    body = methods.get((klass, "<init>", desc), [])
    if body[:3] != [("INSTANCE",), load(0), load(1)]:
        raise ValueError("review tool constructor")
    parent = ("INVOKESPECIAL", ITEM, "<init>", desc)
    if body.count(parent) != 1:
        raise ValueError("review inherited tool constructor")
    i = body.index(parent)
    if (body[-1] != ("RETURN",) or any(op == load(1) or PROPS in op for op in body[i+1:])
            or any(op[0] in {"IFNULL", "GOTO", "RETURN", "ATHROW"} for op in body[3:i])):
        raise ValueError("review modified or escaping tool properties")
    return tool_properties(body[3:i], current)


def deferred_wear(methods, factory, forwarded_parent):
    """Support fresh Forge Properties or a NeoForge literal holder constructor."""
    code = methods.get(tuple(factory[-3:]), [])
    if len(code) < 7 or code[0] != ("STATIC",) or code[1][0] != "NEW" or code[2] != ("DUP",):
        raise ValueError("review registered tool item factory")
    klass = code[1][1]
    desc = f"(L{PROPS};)V"
    if (code[3:6] == [("NEW", PROPS), ("DUP",), ("INVOKESPECIAL", PROPS, "<init>", "()V")]
            and code[-2:] == [("INVOKESPECIAL", klass, "<init>", desc), ("ARETURN",)]):
        return constructor_wear(methods, klass, tool_properties(code[6:-2], None)), None
    ints = f"(L{PROPS};IZ)V"
    if (not forwarded_parent or len(code) != 8 or code[3] != load(0) or code[4][0] != "INT"
            or code[5] not in [("INT", "0"), ("INT", "1")]
            or code[6:] != [("INVOKESPECIAL", klass, "<init>", ints), ("ARETURN",)]):
        raise ValueError("review forwarded constructor arguments")
    body = methods.get((klass, "<init>", ints), [])
    if (len(body) != 10 or body[:6] != [("INSTANCE",), load(0), load(1), load(2),
            ("INVOKEVIRTUAL", PROPS, "durability", f"(I)L{PROPS};"),
            ("INVOKESPECIAL", forwarded_parent, "<init>", desc)]
            or body[6:8] != [load(0), load(3)] or body[8][:2] != ("PUTFIELD", klass)
            or body[8][-1] != "Z" or body[9] != ("RETURN",)):
        raise ValueError("review durability/foil constructor flow")
    field = body[8][1:]
    foil = methods.get((klass, "isFoil", "(Lnet/minecraft/world/item/ItemStack;)Z"), [])
    if foil != [("INSTANCE",), load(0), ("GETFIELD", *field), ("IRETURN",)]:
        raise ValueError("constructor flag is not the released foil result")
    return int(code[4][1]), code[5][1] == "1"


def conditional_registration(code, start, end):
    """Does a branch skip, re-enter, or jump into the selected registration?"""
    for origin, op in enumerate(code):
        if op[0].startswith("IF") or op[0] == "GOTO":
            targets = op[1:]
        elif op[0] in {"TABLESWITCH", "LOOKUPSWITCH"}:
            targets = op[1::2]  # default instruction index, then key/target pairs
        else:
            continue
        if any(min(origin, int(t)) <= start <= max(origin, int(t))
               or start < int(t) <= end for t in targets):
            return True
    return False


def enchantability_value(methods, owner):
    """Read a literal getter or the same nullable item donor on both arms."""
    choices = [body for name in ("getEnchantmentValue", "m_6473_")
               if (body := methods.get((owner, name, "()I"))) is not None]
    if len(choices) != 1:
        return
    code, = choices
    if len(code) == 3 and code[0] == ("INSTANCE",) and code[1][0] == "INT" and code[2] == ("IRETURN",):
        value = int(code[1][1])
        return value if 0 <= value <= 255 else None
    if len(code) != 12 or code[:2] != [("INSTANCE",), load(0)] or code[1:4] != code[5:8]:
        return
    first, second = code[2:4]
    if (len(first) != 4 or first[:2] != ("GETFIELD", owner)
            or not first[3].startswith("L") or not first[3].endswith(";")
            or len(second) != 4 or second[:2] != ("GETFIELD", first[3][1:-1])
            or second[3] != f"L{ITEM};" or code[4] != ("IFNULL", "9")
            or code[8:] != [("INVOKEVIRTUAL", ITEM, "getEnchantmentValue", "()I"),
                           ("GOTO", "10"), ("INT", "0"), ("IRETURN",)]):
        return
    return first[1:], second[1:]


def checked_enchantable_item(methods, owner):
    """Only states equivalent to a native single-stack enchantable default."""
    desc = f"({STACK})Z"
    options = [body for name in ("isEnchantable", "m_8120_")
               if (body := methods.get((owner, name, desc))) is not None]
    if len(options) != 1:
        return False
    code, = options
    if code == [("INSTANCE",), ("INT", "1"), ("IRETURN",)]:
        return True
    return (len(code) == 9 and code[:2] == [("INSTANCE",), load(1)]
            and code[2] in {("INVOKEVIRTUAL", ITEM + "Stack", name, "()I")
                            for name in ("getCount", "m_41613_")}
            and code[3:] == [("INT", "1"), ("IF_ICMPNE", "6"), ("INT", "1"),
                             ("GOTO", "7"), ("INT", "0"), ("IRETURN",)])


def enchantment_additions(methods, owner):
    """Exact positive named-holder tests followed by an unchanged parent query."""
    import re

    holder = "net/minecraft/core/Holder"
    key = "Lnet/minecraft/resources/ResourceKey;"
    desc = f"({STACK}L{holder};)Z"
    getter = "supportsEnchantment"
    code = methods.get((owner, getter, desc), [])
    if not 6 <= len(code) <= 42 or code[0] != ("INSTANCE",):
        return
    parent = [key[2] for key, _ in owner_method_items(methods, owner, "<type>")]
    if (len(parent) != 1 or code[-5:] != [load(0), load(1), load(2),
                                        ("INVOKESPECIAL", parent[0], getter, desc), ("IRETURN",)]):
        return
    end = len(code) - 5
    if (end - 1) % 6:
        return
    result = []
    for i in range(1, end, 6):
        row = code[i:i+6]
        field = row[1]
        if (row[0] != load(2) or len(field) != 4
                or field[:2] != ("GETSTATIC", "net/minecraft/world/item/enchantment/Enchantments")
                or field[3] != key or not re.fullmatch(r"[A-Z][A-Z0-9_]*", field[2])
                or row[2:] != [("INVOKEINTERFACE", holder, "is", f"({key})Z"),
                               ("IFEQ", str(i + 5)), ("INT", "1"), ("IRETURN",)]):
            return
        result.append("minecraft:" + field[2].lower())
    return tuple(result) if len(set(result)) == len(result) else None


def registered_tool_chain(methods, owner, path):
    code = methods.get((owner, "<clinit>", "()V"), [])
    sites = [i for i, op in enumerate(code) if op == ("STRING", path)]
    if len(sites) != 1 or sites[0] < 1:
        raise ValueError("missing or ambiguous tool: " + path)
    i = sites[0]
    end = next((j for j in range(i + 1, min(i + 128, len(code))) if code[j][0] == "PUTSTATIC"), None)
    if end is None or conditional_registration(code, i, end):
        raise ValueError("missing or conditional tool registration: " + path)
    holder = code[i - 1]
    if holder[0] != "GETSTATIC" or code[end][1] != owner or code.count(code[end]) != 1:
        raise ValueError("review tool holder: " + path)
    return holder, code[i + 1:end], code[end]


def registered_tool(methods, owner, namespace, path, forwarded_parent):
    import port_registrate as reg

    holder, chain, result = registered_tool_chain(methods, owner, path)
    if holder[-1] == f"L{reg.REGISTRATE};":
        if reg.registered_namespace(methods, holder) != namespace or result[-1] != f"L{reg.ENTRY};":
            raise ValueError("Registrate tool namespace/entry mismatch")
        return reg.tool_builder(methods, owner, chain)

    factory = deferred_item_factory(methods, holder, chain, namespace, path)
    return deferred_wear(methods, factory, forwarded_parent)


def registered_enchantability(methods, owner, namespace, path):
    holder, chain, _ = registered_tool_chain(methods, owner, path)
    factory = deferred_item_factory(methods, holder, chain, namespace, path)
    code = methods.get(factory[-3:], [])
    if (len(code) < 5 or code[0] != ("STATIC",) or code[1][0] != "NEW" or code[2] != ("DUP",)
            or code[-2][:3] != ("INVOKESPECIAL", code[1][1], "<init>")
            or code[-1] != ("ARETURN",) or any(op[0].startswith(("IF", "GOTO", "RETURN")) for op in code[:-1])
            or sum(op[0] == "ARETURN" for op in code) != 1):
        raise ValueError("review registered enchantable item factory: " + path)
    result = enchantability_value(methods, code[1][1])
    if type(result) is not int or not checked_enchantable_item(methods, code[1][1]):
        raise ValueError("review released enchantability admission: " + path)
    return result


def field_initializer(methods, field):
    """Find a unique, unconditional assignment in its declaring static initializer."""
    code = methods.get((field[0], "<clinit>", "()V"), [])
    stores = [i for i, op in enumerate(code) if op == ("PUTSTATIC", *field)]
    if len(stores) != 1:
        return
    end, = stores
    start = max((i for i in range(end) if code[i][0] == "PUTSTATIC"), default=0) + 1
    if not conditional_registration(code, start, end):
        return code[start:end]


def constructor_field_input(methods, ctor, field):
    body = methods.get(ctor, [])
    stores = [i for i, op in enumerate(body) if op == ("PUTFIELD", *field)]
    if (len(stores) != 1 or not body or body[-1] != ("RETURN",)
            or any(op[0].startswith(("IF", "GOTO")) for op in body)):
        return
    target, = stores
    if (target >= 2 and body[target - 2] == load(0) and body[target - 1][0] == "LOAD"
            and body[target - 1][1].isdigit()):
        local = int(body[target - 1][1])
        if local and not any(op[0] in ("STORE", "INC") and op[1] == str(local) for op in body):
            return local


def configured_enchantability_donor(methods, owner, event, path):
    """Follow a reviewed loader registration through its variant and vanilla Item delegate."""
    code = methods.get((owner, *event), [])
    positions = [i for i, op in enumerate(code) if op == ("STRING", path)]
    if len(positions) != 1 or positions[0] < 2:
        raise ValueError("missing registered donor-backed item: " + path)
    i, = positions
    seed = code[i - 1]
    factory_sites = [j for j in range(i + 1, min(i + 9, len(code))) if code[j][:2] == ("INVOKEVIRTUAL", owner)]
    if (len(factory_sites) != 1 or code[i - 2] != load(0) or seed[:2] != ("GETSTATIC", owner)):
        raise ValueError("review backed item variant registration: " + path)
    j, = factory_sites
    _, _, name, desc = code[j]
    args, _, result = desc[1:].partition(")")
    if (not args.startswith(seed[3] + "Ljava/lang/String;") or not result.startswith("L")
            or conditional_registration(code, i - 2, j)
            or any(op[0] not in {"LAMBDA", "GETSTATIC"} for op in code[i + 1:j])):
        raise ValueError("review backed item registration arguments: " + path)
    cls = result[1:-1]
    resolved = enchantability_value(methods, cls)
    if not isinstance(resolved, tuple):
        raise ValueError("review registered item donor getter: " + path)
    member, equivalent = resolved
    body = methods.get((owner, name, desc), [])
    ctors = [k for k, op in enumerate(body) if op[:3] == ("INVOKESPECIAL", cls, "<init>")]
    if len(ctors) != 1 or body.count(("NEW", cls)) != 1 or body[-1:] != [("ARETURN",)]:
        raise ValueError("unproven backed item allocation: " + path)
    k, = ctors
    allocation = body.index(("NEW", cls))
    ctor = tuple(body[k][1:])
    ctor_args = java_parameters(ctor[2])
    local = constructor_field_input(methods, ctor, member)
    if (not ctor_args or ctor_args[0] != "Ljava/lang/String;" or ctor_args[-1] != seed[3]
            or local != parameter_slots(ctor_args, 1)[-1] or body[k - 1] != load(1)
            or body[allocation:allocation + 3] != [("NEW", cls), ("DUP",), load(2)]
            or conditional_registration(body, allocation, k)):
        raise ValueError("registered variant is not the released item's actual receiver: " + path)
    variant_code = field_initializer(methods, tuple(seed[1:]))
    if (not variant_code or variant_code[:2] != [("NEW", equivalent[0]), ("DUP",)]
            or variant_code[-1][:3] != ("INVOKESPECIAL", equivalent[0], "<init>")):
        raise ValueError("review variant default constructor: " + path)
    variant_ctor = tuple(variant_code[-1][1:])
    ctor_args = java_parameters(variant_ctor[2])
    source = constructor_field_input(methods, variant_ctor, equivalent)
    if (not ctor_args or source not in parameter_slots(ctor_args, 1)
            or len(variant_code[2:-1]) != len(ctor_args)
            or any(op[0] not in {"GETSTATIC", "INT", "DOUBLE", "FLOAT", "LONG"} for op in variant_code[2:-1])):
        raise ValueError("review backed variant default inputs: " + path)
    n = parameter_slots(ctor_args, 1).index(source)
    operand = variant_code[n + 2]
    if (ctor_args[n] != f"L{ITEM};" or len(operand) != 4
            or operand[:2] != ("GETSTATIC", ITEM + "s") or operand[-1] != f"L{ITEM};"
            or not operand[2].isascii() or not operand[2].replace("_", "A").isalnum() or not operand[2].isupper()):
        raise ValueError("backed item's default donor is not a named vanilla item: " + path)
    additions = enchantment_additions(methods, cls)
    if additions is None:
        raise ValueError("review supported enchantment additions: " + path)
    return "minecraft:" + operand[2].lower(), additions


def literal_armor_array(code):
    """Read a dense, bounded JVM armor-slot array and leave later operands alone."""
    if len(code) < 2 or code[0] not in (("INT", "4"), ("INT", "5")):
        raise ValueError("review literal armor array length")
    boxed = code[1] in (("ARRAY", "java/lang/Integer"), ("ANEWARRAY", "java/lang/Integer"))
    if not boxed and code[1] != ("NEWARRAY",):
        raise ValueError("review literal armor array type")
    store = ([("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"), ("AASTORE",)]
             if boxed else [("IASTORE",)])
    count = int(code[0][1])
    selected = dense_array_rows(code, 2, count, 1, store)
    if selected is None:
        raise ValueError("review literal armor array operand")
    rows, end = selected
    values = []
    for (value,) in rows:
        if value[0] != "INT" or not 0 <= int(value[1]) <= 65535:
            raise ValueError("review literal armor array operand")
        values.append(int(value[1]))
    return tuple(values), code[end:]


class ArmorDefaults(NamedTuple):
    defense: tuple[int, ...]
    durability: tuple[int, ...] | None
    enchantability: int
    toughness: float
    knockback: float


def armor_number(operand, opcode, ceiling):
    if len(operand) != 2 or operand[0] != opcode:
        raise ValueError("review computed armor property")
    value = float(operand[1]) if opcode == "FLOAT" else int(operand[1])
    if not 0 <= value <= ceiling:
        raise ValueError("unrepresentable armor property")
    return value


def legacy_armor_defaults(methods, owner, field, klass):
    """Follow a literal material through 1.20 armor getter slots, not array adjacency."""
    alloc = field_initializer(methods, (owner, field, f"L{klass};"))
    if (not alloc or len(alloc) < 9 or alloc[:2] != [("NEW", klass), ("DUP",)]
            or alloc[2][0] != "STRING" or alloc[-1][:3] != ("INVOKESPECIAL", klass, "<init>")):
        raise ValueError("review original armor material constructor: " + field)
    ctor = tuple(alloc[-1][1:])
    params = java_parameters(ctor[2])
    prefix = ["Ljava/lang/String;", "I", "[I", "I", "Lnet/minecraft/sounds/SoundEvent;", "F"]
    if params not in (prefix, [*prefix, "F"]):
        raise ValueError("review legacy armor material signature: " + field)
    defense, args = literal_armor_array(alloc[4:-1])
    if len(defense) != 4 or len(args) != len(params) - 3 or args[1][0] != "GETSTATIC":
        raise ValueError("invalid released armor material operands: " + field)
    enchantment = armor_number(args[0], "INT", 255)
    toughness = armor_number(args[2], "FLOAT", 64)
    knockback = armor_number(args[3], "FLOAT", 16) if len(args) == 4 else 0.0
    multiplier = armor_number(alloc[3], "INT", 65535)
    armor_type = "net/minecraft/world/item/ArmorItem$Type"
    slot = f"(L{armor_type};)I"
    ordinal = ("INVOKEVIRTUAL", armor_type, "ordinal", "()I")
    durability = methods.get((klass, "m_266425_", slot), [])
    protection = methods.get((klass, "m_7366_", slot), [])
    if (len(durability) != 9 or durability[0] != ("INSTANCE",)
            or durability[1][:2] != ("GETSTATIC", klass) or durability[1][-1] != "[I"
            or durability[2:6] != [load(1), ordinal, ("IALOAD",), load(0)]
            or durability[6][:2] != ("GETFIELD", klass) or durability[6][-1] != "I"
            or durability[7:] != [("IMUL",), ("IRETURN",)]
            or len(protection) != 7 or protection[:2] != [("INSTANCE",), load(0)]
            or protection[2][:2] != ("GETFIELD", klass) or protection[2][-1] != "[I"
            or protection[3:] != [load(1), ordinal, ("IALOAD",), ("IRETURN",)]):
        raise ValueError("review actual legacy armor slot lookups: " + field)
    durability_unit, rest = literal_armor_array(field_initializer(methods, durability[1][1:]) or [])
    if rest or len(durability_unit) != 4 or any(not 1 <= unit * multiplier <= 65535 for unit in durability_unit):
        raise ValueError("review released slot durability: " + field)
    scalar = []
    for method, kind in [("m_6646_", "I"), ("m_6651_", "F"), ("m_6649_", "F")]:
        body = methods.get((klass, method, "()" + kind), [])
        if (len(body) != 4 or body[:2] != [("INSTANCE",), load(0)]
                or body[2][:2] != ("GETFIELD", klass) or body[2][-1] != kind
                or body[3] != (kind + "RETURN",)):
            raise ValueError("review released armor getter: " + method)
        scalar.append(body[2][1:])
    for member, expected in zip((durability[6][1:], protection[2][1:], *scalar[:2]), (2, 3, 4, 6), strict=True):
        if constructor_field_input(methods, ctor, member) != expected:
            raise ValueError("released armor constructor changes an operand: " + field)
    if len(args) == 4:
        # Permit a zero pre-write only before the one final literal parameter assignment.
        zeros = [[load(0), ("FLOAT", "0.0"), ("PUTFIELD", *scalar[2])],
                 [load(0), ("FLOAT", "-0.0"), ("PUTFIELD", *scalar[2])]]
        finish = [load(0), load(7), ("PUTFIELD", *scalar[2]), ("RETURN",)]
        body = methods.get(ctor, [])
        earlier = [i for i, op in enumerate(body[:-4]) if op == finish[2]]
        if (body[-4:] != finish or any(body[i-2:i+1] not in zeros for i in earlier)
                or any(op[0] in {"INC", "STORE"} and op[1] == "7" for op in body)):
            raise ValueError("review released knockback operand: " + field)
    else:
        body = methods.get(ctor, [])
        stores = [i for i, op in enumerate(body) if op == ("PUTFIELD", *scalar[2])]
        if not stores or any(body[i-2:i] != [load(0), ("FLOAT", "0.0")] for i in stores):
            raise ValueError("unreadable legacy armor knockback default: " + field)
    return ArmorDefaults(defense, tuple(unit * multiplier for unit in durability_unit),
                         enchantment, toughness, knockback)


_SLOT_FIELDS = ("boots", "leggings", "chestplate", "helmet")
_BOX_INT = ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")
_BINTS = "[Ljava/lang/Integer;"
_CFG_STATS = (("toughness", "F"), ("knockbackResistance", "F"))
_CFG_ALL_SLOTS = tuple((suffix, [f"{slot}{suffix}" for slot in _SLOT_FIELDS])
                       for suffix in ("Durability", "Defense"))


def configured_armor_rows(methods, config, member):
    """Read an initially populated armor config after proving each slot's backing field."""
    loc = f"L{config};"
    constructor = methods.get((config, "<init>", "()V"), [])
    if (len(constructor) != 10 or constructor[:4] != [
            ("INSTANCE",), load(0), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"), load(0)]
            or constructor[4][0] != "NEW"
            or constructor[-2:] != [("PUTFIELD", config, member, "Ljava/util/Map;"), ("RETURN",)]):
        raise ValueError("review original armor config defaults")
    table = constructor[4][1]
    if constructor[5:8] != [("DUP",), load(0), ("INVOKESPECIAL", table, "<init>", f"({loc})V")]:
        raise ValueError("review owned armor defaults map")
    code = methods.get((table, "<init>", f"({loc})V"), [])
    entry = ("INVOKEVIRTUAL", table, "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")
    parent = ("INVOKESPECIAL", "java/util/LinkedHashMap", "<init>", "()V")
    if len(code) < 18 or code[8] != parent or code[-1] != ("RETURN",):
        raise ValueError("review armor defaults map initialization")
    results, variants = {}, set()
    start = 9
    while start < len(code) - 1:
        source = code[start:start+4]
        if len(source) != 4 or source[0] != load(0) or source[1][0] != "STRING":
            raise ValueError("review nonliteral default armor rows")
        key = source[1][1]
        if not key or key in results:
            raise ValueError("missing or ambiguous default armor row")
        toughness, knockback = (armor_number(op, "FLOAT", limit)
                                for op, limit in zip(source[2:], (64, 16), strict=True))
        wear, rest = literal_armor_array(code[start+4:])
        defense, tail = literal_armor_array(rest)
        if len(wear) != 4 or len(defense) != 4 or len(tail) < 5 or tail[3:5] != [entry, ("POP",)]:
            raise ValueError("review owner-config armor slot row")
        enchant = armor_number(tail[0], "INT", 255)
        enabled = armor_number(tail[1], "INT", 1)
        call = tail[2]
        if (call[0] != "INVOKESTATIC" or not call[3].startswith(f"(FF{_BINTS}{_BINTS}IZ)L")
                or call[3] != f"(FF{_BINTS}{_BINTS}IZ)L{call[1]};"):
            raise ValueError("review default armor config field receiver")
        variants.add(tuple(call[1:]))
        results[key] = ArmorDefaults(defense, wear, enchant, toughness, knockback), bool(enabled)
        start = len(code) - len(tail) + 5
    if len(variants) != 1 or not results:
        raise ValueError("review mixed default armor config value factories")
    factory, = variants
    klass = factory[0]
    getter = methods.get((config, "get", f"(Ljava/lang/String;)L{klass};"), [])
    if getter != [("INSTANCE",), load(0), ("GETFIELD", config, member, "Ljava/util/Map;"), load(1),
                  ("INVOKEINTERFACE", "java/util/Map", "get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                  ("CHECKCAST", klass), ("ARETURN",)]:
        raise ValueError("review the actual armor config getter")
    store = methods.get(factory, [])
    expected = [("STATIC",), ("NEW", klass), ("DUP",), ("INVOKESPECIAL", klass, "<init>", "()V"),
                ("STORE", "6")]
    for i, (name, typ) in enumerate(_CFG_STATS):
        expected.extend([load(6), load(i), ("PUTFIELD", klass, name, typ)])
    for param, (_, fields) in enumerate(_CFG_ALL_SLOTS, 2):
        for slot, name in enumerate(fields):
            expected.extend([load(6), load(param), ("INT", str(slot)), ("AALOAD",),
                             ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
                             ("PUTFIELD", klass, name, "I")])
    expected.extend([load(6), load(4), ("PUTFIELD", klass, "enchantmentValue", "I"), load(6), load(5),
                     ("PUTFIELD", klass, "enabled", "Z"), load(6), ("ARETURN",)])
    if store != expected:
        raise ValueError("armor config field setter no longer forwards slot values")
    return klass, results


def modern_armor_constructor(methods, edge):
    """Prove the selected native material receives the box array under correct slot keys."""
    material = edge[1]
    root = "net/minecraft/world/item/equipment/"
    armor, slot = root + "ArmorMaterial", root + "ArmorType"
    key, tag, holder = ("Lnet/minecraft/resources/ResourceKey;", "Lnet/minecraft/tags/TagKey;",
                        "Lnet/minecraft/core/Holder;")
    identity = "Lnet/minecraft/resources/Identifier;"
    params = [identity, identity, "F", "F", _BINTS, _BINTS, "I", holder, "Z", "Z"]
    tagged = f"({''.join(params)}{tag})V"
    if edge[3] != tagged:
        alias = methods.get(tuple(edge[1:]), [])
        spelling = java_parameters(edge[3])
        if (spelling not in (params, [*params, "Ljava/lang/String;"])
                or len(alias) < 18 or alias[:12] != [("INSTANCE",), *(load(i) for i in range(11))]
                or alias[12] != ("GETSTATIC", "net/minecraft/core/registries/Registries", "ITEM", key)
                or alias[-3:] != [("INVOKESTATIC", "net/minecraft/tags/TagKey", "create", f"({key}{identity}){tag}"),
                                  ("INVOKESPECIAL", material, "<init>", tagged), ("RETURN",)]):
            raise ValueError("review armor constructor forwarding the active slot data")
        asset = alias[13:-3]
        name = "net/minecraft/resources/Identifier"
        if spelling == params:
            if (len(asset) != 3 or any(op[0] != "STRING" for op in asset[:2])
                    or asset[2] != ("INVOKESTATIC", name, "fromNamespaceAndPath",
                                    f"(Ljava/lang/String;Ljava/lang/String;){identity}")):
                raise ValueError("review fixed armor repair tag operand")
        elif asset != [load(11), ("INVOKESTATIC", name, "parse", f"(Ljava/lang/String;){identity}")]:
            raise ValueError("review delegated armor repair tag operand")
    body = methods.get((material, "<init>", tagged), [])
    defense = [("INSTANCE",), load(0), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
               load(0), ("NEW", armor), ("DUP",), ("INT", "1")]
    slot_fields = ("BOOTS", "LEGGINGS", "CHESTPLATE", "HELMET")
    for role, index in zip((*slot_fields, "BODY"), (0, 1, 2, 3, 2), strict=True):
        defense.extend([("GETSTATIC", slot, role, f"L{slot};"), load(6), ("INT", str(index)), ("AALOAD",)])
    defense.extend([("INVOKESTATIC", "java/util/Map", "of",
                     "(" + "Ljava/lang/Object;" * 10 + ")Ljava/util/Map;"),
                    *(load(i) for i in (7, 8, 3, 4, 11)),
                    ("GETSTATIC", root + "EquipmentAssets", "ROOT_ID", key), load(1),
                    ("INVOKESTATIC", "net/minecraft/resources/ResourceKey", "create", f"({key}{identity}){key}"),
                    ("INVOKESPECIAL", armor, "<init>", f"(ILjava/util/Map;I{holder}FF{tag}{key})V"),
                    ("PUTFIELD", material, "material", f"L{armor};")])
    if body[:len(defense)] != defense:
        raise ValueError("review registered armor's actual defense and protection state")
    tail = body[-14:]
    if (len(tail) != 14 or tail[:6] != [
            load(0), ("NEW", "java/util/EnumMap"), ("DUP",), ("CLASS", f"L{slot};"),
            ("INVOKESPECIAL", "java/util/EnumMap", "<init>", "(Ljava/lang/Class;)V"), load(5)]
            or tail[6][:5] != ("LAMBDA", "accept", f"({_BINTS})Ljava/util/function/Consumer;", "STATIC", material)
            or tail[7:] != [
                ("INVOKESTATIC", "net/minecraft/util/Util", "make",
                 "(Ljava/lang/Object;Ljava/util/function/Consumer;)Ljava/lang/Object;"),
                ("CHECKCAST", "java/util/EnumMap"), ("PUTFIELD", material, "durability", "Ljava/util/EnumMap;"),
                load(0), load(9), ("PUTFIELD", material, "enabled", "Z"), ("RETURN",)]):
        raise ValueError("review registered armor's actual durability source")
    durability = [("STATIC",)]
    for role, index in zip((*slot_fields[:3], "BODY", "HELMET"), (0, 1, 2, 2, 3), strict=True):
        durability.extend([load(1), ("GETSTATIC", slot, role, f"L{slot};"),
                           load(0), ("INT", str(index)), ("AALOAD",),
                           ("INVOKEVIRTUAL", "java/util/EnumMap", "put",
                            "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",)])
    durability.append(("RETURN",))
    if methods.get(tuple(tail[6][-3:]), []) != durability:
        raise ValueError("registered armor reverses or computes durability slots")


def bound_configured_armor(methods, owner, namespace, field, material, config_member):
    """Bind defaults to the registry field that consumes the configuration, not a guessed name."""
    alloc = field_initializer(methods, (owner, field, f"L{material};"))
    name = "net/minecraft/resources/Identifier"
    if (not alloc or len(alloc) < 9 or alloc[0] != ("STRING", namespace) or alloc[1][0] != "STRING"
            or alloc[2] != ("INVOKESTATIC", name, "fromNamespaceAndPath",
                            f"(Ljava/lang/String;Ljava/lang/String;)L{name};")
            or alloc[-1][:2] != ("INVOKESTATIC", owner)):
        raise ValueError("review configured armor registry field: " + field)
    checks = [i for i, op in enumerate(alloc)
              if op[0] == "INVOKEVIRTUAL" and op[2] == "get" and op[3].startswith("(Ljava/lang/String;)L")]
    if len(checks) != 1 or checks[0] < 2:
        raise ValueError("review selected armor config key: " + field)
    i, = checks
    source, key, getter = alloc[i-2:i+1]
    if source[:2] != ("GETSTATIC", owner) or source[3] != f"L{getter[1]};" or key[0] != "STRING":
        raise ValueError("review live armor config source: " + field)
    init = field_initializer(methods, source[1:])
    if (not init or len(init) != 2 or init[0][0] != "GETSTATIC" or init[1][0] != "GETFIELD"
            or init[1][2:] != (config_member, source[3]) or init[0][3] != f"L{init[1][1]};"):
        raise ValueError("review actual registered armor config bridge: " + field)
    klass, candidates = configured_armor_rows(methods, getter[1], config_member)
    if getter[3] != f"(Ljava/lang/String;)L{klass};" or key[1] not in candidates:
        raise ValueError("missing selected armor defaults: " + field)
    factory = methods.get(tuple(alloc[-1][1:]), [])
    prefix = [("STATIC",), ("NEW", material), ("DUP",), load(0), load(1)]
    for label, typ in _CFG_STATS:
        prefix.extend([load(2), ("GETFIELD", klass, label, typ)])
    for _, fields in _CFG_ALL_SLOTS:
        prefix.extend([("INT", "4"), ("ARRAY", "java/lang/Integer")])
        for slot, label in enumerate(fields):
            prefix.extend([("DUP",), ("INT", str(slot)), load(2), ("GETFIELD", klass, label, "I"),
                           _BOX_INT, ("AASTORE",)])
    prefix.extend([load(2), ("GETFIELD", klass, "enchantmentValue", "I"), load(3), load(2),
                   ("GETFIELD", klass, "enabled", "Z"), load(4)])
    if (factory[:len(prefix)] != prefix or factory[-2][:3] != ("INVOKESPECIAL", material, "<init>")
            or factory[len(prefix):-2] not in ([], [load(5)]) or factory[-1] != ("ARETURN",)):
        raise ValueError("armor factory changes the released default fields: " + field)
    modern_armor_constructor(methods, factory[-2])
    defaults, enabled = candidates[key[1]]
    if not enabled:
        raise ValueError("released armor is not enabled: " + field)
    sounds = {"IRON", "CHAIN", "LEATHER", "GOLD", "DIAMOND", "NETHERITE", "TURTLE", "GENERIC"}
    sound = alloc[i+1]
    if (sound[:2] != ("GETSTATIC", "net/minecraft/sounds/SoundEvents")
            or sound[3] != "Lnet/minecraft/core/Holder;"
            or not sound[2].startswith("ARMOR_EQUIP_")
            or (kind := sound[2].removeprefix("ARMOR_EQUIP_")) not in sounds):
        raise ValueError("review registered armor equip sound: " + field)
    return defaults, "minecraft:item.armor.equip_" + kind.lower()


def registrate_armor_defaults(methods, owner, namespace, field):
    """Bind the official slot map and passed properties of a deferred armor material."""
    material = "net/minecraft/world/item/ArmorMaterial"
    holder = "Lnet/minecraft/core/Holder;"
    string, supplier, vec = "Ljava/lang/String;", "Ljava/util/function/Supplier;", "Ljava/util/List;"
    deferred = "net/neoforged/neoforge/registries/DeferredRegister"
    alloc = field_initializer(methods, (owner, field, holder))
    params = (string, "[I", "I", holder, "F", "F", supplier)
    if (not alloc or len(alloc) < 10 or alloc[0][0] != "STRING" or alloc[1][0] != "INT"
            or alloc[2] != ("NEWARRAY",) or alloc[-1][:2] != ("INVOKESTATIC", owner)
            or alloc[-1][3] != "(" + "".join(params) + ")" + holder):
        raise ValueError("review registered armor material allocation: " + field)
    defense, args = literal_armor_array(alloc[1:-1])
    if not args or args[0][0] != "INT" or not 0 <= (value := int(args[0][1])) <= 255:
        raise ValueError("review armor enchantability operand: " + field)
    tail = args[1:]
    if (len(tail) not in (4, 5) or tail[0][0] != "GETSTATIC"
            or (len(tail) == 4 and tail[0][-1] != holder)
            or (len(tail) == 5 and (tail[1][0] != "INVOKEVIRTUAL" or tail[1][-1] != "()" + holder))
            or any(op[0] != "FLOAT" for op in tail[-3:-1]) or tail[-1][:3] != ("LAMBDA", "get", "()" + supplier)):
        raise ValueError("review armor material argument types: " + field)
    outer = methods.get(tuple(alloc[-1][1:]), [])
    forward_desc = "(" + "".join(params) + vec + ")" + holder
    forward = ("INVOKESTATIC", owner, alloc[-1][2], forward_desc)
    tail_loads = [load(i) for i in range(8)]
    if (outer[-10:] != [*tail_loads, forward, ("ARETURN",)]
            or sum(op[0] == "ARETURN" for op in outer) != 1
            or any(op[0] in ("STORE", "INC", "LOAD") and op[1] in {"1", "2", "4", "5"}
                   for op in outer[:-10])):
        raise ValueError("review forwarded armor enchantability: " + field)
    inner = methods.get(forward[1:], [])
    if (len(inner) < 12 or inner[-1] != ("ARETURN",) or sum(op[0] == "ARETURN" for op in inner) != 1
            or inner[-2] != ("INVOKEVIRTUAL", deferred, "register", f"({string}{supplier})Lnet/neoforged/neoforge/registries/DeferredHolder;")
            or inner[-3][:2] != ("LAMBDA", "get") or inner[-3][3:5] != ("STATIC", owner)):
        raise ValueError("review material registry/supplier: " + field)
    capture = java_parameters(inner[-3][2])
    constructor = java_parameters(inner[-3][-1])
    if (capture is None or len(capture) != 7 or constructor != capture or capture[1] != "I"
            or inner[-3][2] != "(" + "".join(capture) + ")" + supplier
            or not inner[-3][-1].endswith(f")L{material};")
            or inner[-9] != load(2) or inner[-11] != load(0) or inner[-12][:2] != ("GETSTATIC", owner)
            or any(op[0] in ("STORE", "INC") and op[1] in ("0", "2") for op in inner)):
        raise ValueError("material registration does not capture the unchanged enchantability: " + field)
    registry = field_initializer(methods, tuple(inner[-12][1:]))
    registry_key = "Lnet/minecraft/resources/ResourceKey;"
    if registry != [
            ("GETSTATIC", "net/minecraft/core/registries/Registries", "ARMOR_MATERIAL", registry_key),
            ("STRING", namespace),
            ("INVOKESTATIC", deferred, "create", f"({registry_key}{string})L{deferred};")]:
        raise ValueError("armor registration namespace mismatch: " + field)
    lam = methods.get(inner[-3][-3:], [])
    vanilla = ("Ljava/util/Map;", "I", holder, supplier, vec, "F", "F")
    if (lam != [("STATIC",), ("NEW", material), ("DUP",), *(load(i) for i in range(7)),
                ("INVOKESPECIAL", material, "<init>", "(" + "".join(vanilla) + ")V"), ("ARETURN",)]):
        raise ValueError("material constructor does not preserve its wrapped inputs: " + field)
    armor_type = "net/minecraft/world/item/ArmorItem$Type"
    box = ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")
    map_cells = [
        ("STATIC",), ("NEW", "java/util/EnumMap"), ("DUP",), ("CLASS", f"L{armor_type};"),
        ("INVOKESPECIAL", "java/util/EnumMap", "<init>", "(Ljava/lang/Class;)V"), ("STORE", "8"),
        ("INVOKESTATIC", armor_type, "values", f"()[L{armor_type};"), ("STORE", "9"),
        load(9), ("ARRAYLENGTH",), ("STORE", "10"), ("INT", "0"), ("STORE", "11"),
        load(11), load(10), ("IF_ICMPGE", "30"), load(9), load(11), ("AALOAD",), ("STORE", "12"),
        load(8), load(12), load(1), load(12), ("INVOKEVIRTUAL", armor_type, "ordinal", "()I"),
        ("IALOAD",), box, ("INVOKEVIRTUAL", "java/util/EnumMap", "put",
                           "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;"),
        ("POP",), ("INC", "11", "1"), ("GOTO", "12"),
    ]
    if inner[:-12] != map_cells or inner[-10:-3] != [load(i) for i in (8, 2, 3, 6, 7, 4, 5)]:
        raise ValueError("material values reordered before registry supplier: " + field)
    return ArmorDefaults(defense[:4], None, value, armor_number(tail[-3], "FLOAT", 64),
                         armor_number(tail[-2], "FLOAT", 16))


def armor_enchantability(methods, owner, namespace, field):
    return registrate_armor_defaults(methods, owner, namespace, field).enchantability


def deferred_item_factory(methods, holder, chain, namespace, path):
    import port_items

    supplier, fn, string = "Ljava/util/function/Supplier;", "Ljava/util/function/Function;", "Ljava/lang/String;"
    registrations = {
        ("INVOKEVIRTUAL", port_items.FORGE, "register",
         f"({string}{supplier})Lnet/minecraftforge/registries/RegistryObject;"): ("get", "()" + supplier),
        ("INVOKEVIRTUAL", port_items.NEO + "$Items", "registerItem",
         f"({string}{fn})Lnet/neoforged/neoforge/registries/DeferredItem;"): ("apply", "()" + fn),
    }
    registry = methods.get((holder[1], "<clinit>", "()V"), [])
    if (len(chain) != 2 or chain[1] not in registrations or len(chain[0]) != 7
            or chain[0][0] != "LAMBDA" or chain[0][1:3] != registrations[chain[1]]
            or chain[0][3] != "STATIC" or holder[-1] != f"L{chain[1][1]};"
            or registry.count(("PUTSTATIC", *holder[1:])) != 1
            or port_items.registries(methods, "ITEM").get(holder[1:]) != namespace):
        raise ValueError("review deferred item registration: " + path)
    return chain[0]


def registered_fire_opt_in(methods, owner, namespace, path):
    """Read the opt-in on the actual registered item's Properties, not a netherite name or class-wide flag."""
    import port_items
    code = methods.get((owner, "<clinit>", "()V"), [])
    registries = port_items.registries(methods, "ITEM")
    sites = [i for i in range(1, len(code)-3) if code[i] == ("STRING", path)
             and code[i-1][:1] == ("GETSTATIC",) and registries.get(code[i-1][1:]) == namespace]
    if len(sites) != 1:
        raise ValueError("missing or ambiguous registered fire item: " + path)
    i = sites[0]
    field = code[i+3]
    if (field[:2] != ("PUTSTATIC", owner) or code.count(field) != 1 or conditional_registration(code, i, i+3)):
        raise ValueError("review conditional or unsealed fire item: " + path)
    factory = deferred_item_factory(methods, code[i-1], code[i+1:i+3], namespace, path)
    v = methods.get(factory[4:], [])
    if (len(v) < 7 or v[0] != ("STATIC",) or v[1][0] != "NEW" or v[2] != ("DUP",)
            or v[-1] != ("ARETURN",) or v[-2][:3] != ("INVOKESPECIAL", v[1][1], "<init>")):
        raise ValueError("review registered fire item factory: " + path)
    fresh = [("NEW", PROPS), ("DUP",), ("INVOKESPECIAL", PROPS, "<init>", "()V")]
    props = f"L{PROPS};"
    if v[3:6] == fresh and v[-2][3] == f"({props})V":
        return component_properties(v[6:-2], None)[1]
    # A NeoForge BlockItem factory borrows the registered block and modifies its own incoming Properties.
    if (v[3][:1] == ("GETSTATIC",) and v[3][-1] == "Ljava/util/function/Supplier;"
            and v[4] == ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;")
            and v[5][0] == "CHECKCAST" and v[6] == load(0)
            and v[-2][3] in {f"(Lnet/minecraft/world/level/block/Block;{props})V", f"(L{v[5][1]};{props})V"}):
        return component_properties(v[7:-2], None)[1]
    return applied_fire_operator(methods, v, props)


def applied_fire_operator(methods, v, props):
    # A bound no-argument Properties operator is a value, not proof of application.
    # Require the constructor to invoke it on its unique incoming Properties and pass
    # the returned object immediately to its item superclass. Captured suppliers may
    # refer to other values but cannot see either the Properties or the operator.
    op = "Ljava/util/function/UnaryOperator;"
    desc = v[-2][3]
    if (not desc.endswith(op+props+")V") or v[-3] != load(0) or v[-4] != (
            "LAMBDA","apply","()"+op,"VIRTUAL",PROPS,"fireResistant","()"+props)):
        raise ValueError("review registered fire operator")
    captures = v[3:-4]
    # javac null-checks bound suppliers; no capture may replace the allocated
    # item below them or access the original constructor settings.
    available, i = 0, 0
    while i < len(captures):
        t = captures[i]
        if t[0] == "GETSTATIC":
            available += 1
        elif t[0] == "GETFIELD" and available:
            pass
        elif available and captures[i:i+3] == [
                ("DUP",),("INVOKESTATIC","java/util/Objects","requireNonNull","(Ljava/lang/Object;)Ljava/lang/Object;"),("POP",)]:
            i += 2
        elif (available and t[:2] == ("LAMBDA","getAsInt") and t[3] == "VIRTUAL"
              and t[-1] == "()I" and t[2] == f"(L{t[4]};)Ljava/util/function/IntSupplier;"):
            pass
        else:
            raise ValueError("review captured property-operator arguments")
        i += 1
    import re
    captures = desc[1:-2]
    params = re.findall(r"L[^;]+;", captures)
    if ("".join(params) != captures or params.count(props) != 1 or params.count(op) != 1
            or len(params) != available + 2):
        raise ValueError("review fire operator operands")
    body = methods.get(v[-2][1:], [])
    apply = ("INVOKEINTERFACE","java/util/function/UnaryOperator","apply","(Ljava/lang/Object;)Ljava/lang/Object;")
    if (len(body) < 8 or body[:4] != [("INSTANCE",),load(0),load(len(params)-1),load(len(params))]
            or body.count(apply) != 1):
        raise ValueError("unapplied registered fire operator")
    edge = body.index(apply)
    if (edge + 3 >= len(body) or body[edge+1:edge+2] != [("CHECKCAST",PROPS)] or body[edge+2][:1] != ("INVOKESPECIAL",)
            or body[edge+2][2:] != ("<init>",f"({props})V")
            or body[-1] != ("RETURN",)
            or any(x in [load(len(params)-1),load(len(params))] for x in body[4:])):
        raise ValueError("registered fire operator result not forwarded")
    # Constructors may compose other vanilla item defaults before applying the operator.
    # Interpret only the operand origins. Unknown helpers may build *other* component
    # values, but must never receive the settings, operator, receiver or another copy.
    stack = ["this","op","properties"]
    for t in body[4:edge]:
        if t[0] in {"GETSTATIC","INT","STRING","FLOAT","DOUBLE"}:
            stack.append("other")
            continue
        if t[0] not in {"INVOKESTATIC","INVOKEVIRTUAL","INVOKEINTERFACE"}:
            raise ValueError("review branch, alias or effect before item operator")
        args, sep, result = t[3][1:].partition(")")
        types = re.findall(r"\[*L[^;()]+;|\[*[ZBCSIJFD]",args)
        if not sep or "".join(types) != args:
            raise ValueError("review pre-operator descriptor")
        n = len(types)+(t[0] != "INVOKESTATIC")
        if n > len(stack)-2:
            raise ValueError("pre-operator call consumes tracked receiver")
        operands = stack[-n:] if n else []
        if n:
            del stack[-n:]
        if "properties" in operands:
            if (t[0] != "INVOKEVIRTUAL" or t[1] != PROPS or result != props
                    or operands != ["properties"]+["other"]*len(types)
                    or t[2] not in {"stacksTo","component","rarity","useBlockDescriptionPrefix"}):
                raise ValueError("registered fire settings escape")
            stack.append("properties")
        elif result != "V":
            stack.append("other")
    if stack != ["this","op","properties"]:
        raise ValueError("operator applied to different item settings")
    return True


def released_enchantability_lines(methods, rules, policy):
    import re

    def names(values):
        if (not isinstance(values, list) or len(values) > 128
                or any(not isinstance(v, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", v) for v in values)
                or len(values) != len(set(values))):
            raise ValueError("expected unique released enchantability names")
        return sorted(values)

    if (not isinstance(policy, dict) or not policy or policy.keys() - {"items", "materials", "delegates"}):
        raise ValueError("invalid enchantability sources")
    lines = []
    for item in names(policy.get("items", [])):
        value = registered_enchantability(methods, rules["owner"], rules["namespace"], item)
        lines.append(f"pub(crate) const {item.upper()}_ENCHANTABILITY: i32 = {value};")
    materials = policy.get("materials", {})
    if not isinstance(materials, dict):
        raise ValueError("invalid enchantable material sources")
    for name in names(list(materials)):
        source = materials[name]
        if (not isinstance(source, dict) or source.keys() != {"owner", "field"}
                or not isinstance(source["owner"], str) or not re.fullmatch(r"[\w$/]+", source["owner"], re.ASCII)
                or not isinstance(source["field"], str) or not re.fullmatch(r"[A-Za-z_]\w*", source["field"], re.ASCII)):
            raise ValueError("invalid enchantable material binding: " + name)
        value = armor_enchantability(methods, source["owner"], rules["namespace"], source["field"])
        lines.append(f"pub(crate) const {name.upper()}_ENCHANTABILITY: i32 = {value};")
    if "delegates" in policy:
        group = policy["delegates"]
        if (not isinstance(group, dict) or group.keys() != {"event", "items"}
                or not isinstance(group["event"], list) or len(group["event"]) != 2
                or not all(isinstance(v, str) for v in group["event"])
                or not re.fullmatch(r"[A-Za-z_$][\w$]*", group["event"][0], re.ASCII)
                or java_parameters(group["event"][1]) is None or not group["event"][1].endswith(")V")):
            raise ValueError("invalid delegated enchantability registration")
        for item in names(group["items"]):
            donor, additions = configured_enchantability_donor(methods, rules["owner"], group["event"], item)
            lines.append(f'pub(crate) const {item.upper()}_ENCHANTABILITY_DONOR: &str = "{donor}";')
            joined = ", ".join(f'"{ident}"' for ident in additions)
            lines.append(f"pub(crate) const {item.upper()}_ENCHANTMENT_ADDITIONS: &[&str] = &[{joined}];")
    symbols = [line.split()[2].rstrip(":") for line in lines]
    if not lines or len(symbols) != len(set(symbols)):
        raise ValueError("empty or ambiguous enchantability bindings")
    return lines


def armor_color_operand(code):
    """Recognize a trailing color operand that cannot own the armor material."""
    map_color = "net/minecraft/world/level/material/MapColor"
    dye = "net/minecraft/world/item/DyeColor"
    extract = ("GETFIELD", map_color, "col", "I")
    if len(code) == 1:
        return code[0][0] == "INT"
    if len(code) == 2:
        return code[0][:2] == ("GETSTATIC", map_color) and code[0][3] == f"L{map_color};" and code[1] == extract
    return (len(code) == 3 and code[0][:2] == ("GETSTATIC", dye) and code[0][3] == f"L{dye};"
            and code[1:] == [("INVOKEVIRTUAL", dye, "getMapColor", f"()L{map_color};"), extract])


def registered_configured_piece(methods, namespace, group, item):
    """Follow the real armor item's material holder and literal equipment slot."""
    owner, provider, materials, material, member = (
        group[k] for k in ("owner", "provider", "materials", "material", "config_member"))
    slot = "net/minecraft/world/item/equipment/ArmorType"
    supplier = "Ldev/architectury/registry/registries/RegistrySupplier;"
    holder = "Ldev/architectury/registry/registries/DeferredRegister;"
    props = f"L{PROPS};"
    fixed = ["Ljava/lang/String;", f"L{material};", f"L{slot};", props]
    source = methods.get((owner, "<clinit>", "()V"), [])
    matches = []
    for index in range(1, len(source) - 7):
        if source[index] != ("STRING", item) or source[index-1] != ("GETSTATIC", owner, "INSTANCE", f"L{owner};"):
            continue
        fields = source[index+1:index+5]
        if (fields[0][:2] != ("GETSTATIC", materials) or fields[0][3] != f"L{material};"
                or fields[1][:2] != ("GETSTATIC", slot) or fields[1][3] != f"L{slot};"
                or fields[2:] != [("STRING", item), ("INVOKESTATIC", owner, "properties",
                                                     f"(Ljava/lang/String;){props}")]):
            continue
        for call_at in range(index + 5, min(index + 9, len(source)-1)):
            call = source[call_at]
            after = java_parameters(call[3]) if call[:2] == ("INVOKEVIRTUAL", owner) else None
            if (after not in (fixed, [*fixed, "I"]) or not call[3].endswith(")"+supplier)
                    or source[call_at+1][:2] != ("PUTSTATIC", owner)
                    or source[call_at+1][-1] != supplier
                    or conditional_registration(source, index-1, call_at+1)):
                continue
            extra = source[index+5:call_at]
            if (after == fixed and extra or after != fixed and not armor_color_operand(extra)):
                continue
            matches.append((fields[0][2], fields[1][2], call, len(after)))
    if len(matches) != 1:
        raise ValueError("review missing or ambiguous registered armor: " + item)
    field, selected, call, argc = matches[0]
    slots = {"BOOTS": ("Feet", 0), "LEGGINGS": ("Legs", 1),
             "CHESTPLATE": ("Chest", 2), "HELMET": ("Head", 3)}
    if selected not in slots or methods.get((owner, call[2], call[3])) is not None:
        raise ValueError("review selected armor slot/overridden factory: " + item)
    actual = methods.get((provider, call[2], call[3]), [])
    register = "(" + holder + call[3][1:]
    targets = [i for i, op in enumerate(actual) if op[0] == "INVOKESTATIC" and op[-1] == register]
    if len(targets) != 1 or not call[2].startswith("add"):
        raise ValueError("review live armor provider factory: " + item)
    at, = targets
    width = argc + 2
    if (at < width or at + 1 >= len(actual) or actual[at-width:at] != [load(0), ("GETFIELD", provider, "items", holder),
                               *(load(i) for i in range(1, argc+1))]
            or actual[at][2] != "register" + call[2][3:]
            or actual[at+1] != ("STORE", str(argc+1))):
        raise ValueError("armor provider changes the actual registered slot or profile: " + item)
    result, sound = bound_configured_armor(methods, materials, namespace, field, material, member)
    role, index = slots[selected]
    if result.durability is None or result.durability[index] == 0:
        raise ValueError("armor material does not provide the registered item slot: " + item)
    return (role, result.defense[index], result.durability[index],
            result.enchantability, result.toughness, result.knockback, sound)


def released_armor_piece_lines(methods, rules, policy):
    import re

    required = {"owner", "provider", "materials", "material", "config_member", "items"}
    if (not isinstance(policy, dict) or policy.keys() != required
            or not all(isinstance(policy[k], str) and re.fullmatch(r"[\w$/]+", policy[k], re.ASCII)
                       for k in required - {"items"})
            or not isinstance(policy["items"], list) or not 1 <= len(policy["items"]) <= 128
            or not all(isinstance(name, str) and re.fullmatch(r"[a-z][a-z0-9_]*", name)
                       for name in policy["items"])
            or len(set(policy["items"])) != len(policy["items"])):
        raise ValueError("expected reviewed registered armor pieces")
    lines = ["#[rustfmt::skip]", "pub(crate) mod armor_pieces {",
             "    use moddedmc_api::items::{ArmorPieceDefaults as Piece, ArmorSlot::*};", ""]
    for item in sorted(policy["items"]):
        slot, defense, durability, enchant, toughness, knockback, sound = registered_configured_piece(
            methods, rules["namespace"], policy, item)
        lines.append(f"    pub(crate) const {item.upper()}: (Piece, &str) = (Piece {{ slot: {slot}, "
                     f"defense: {defense}, durability: Some({durability}), enchantability: {enchant}, "
                     f'toughness: {toughness}, knockback: {knockback} }}, "{sound}");')
    return [*lines, "}"]


def released_armor_lines(methods, namespace, policy):
    """Compile only named materials with a recognized source, not a guessed catalog."""
    import re

    groups = {"legacy": {"type"}, "registered": set(), "configured": {"type", "config_member"}}
    if not isinstance(policy, dict) or not 1 <= len(policy) <= 128:
        raise ValueError("expected selected released armor registrations")
    kinds = {"owner", "field", "kind"}
    lines = []
    for name, row in sorted(policy.items()):
        if (not re.fullmatch(r"[a-z][a-z0-9_]*", name) or not isinstance(row, dict)
                or row.get("kind") not in groups or row.keys() != kinds | groups[row["kind"]]
                or not all(isinstance(value, str) for value in row.values())
                or not re.fullmatch(r"[\w$/]+", row["owner"], re.ASCII)
                or not re.fullmatch(r"[A-Za-z_]\w*", row["field"], re.ASCII)
                or "type" in row and not re.fullmatch(r"[\w$/]+", row["type"], re.ASCII)
                or "config_member" in row and not re.fullmatch(r"[A-Za-z_]\w*", row["config_member"], re.ASCII)):
            raise ValueError("invalid released armor binding: " + name)
        owner, field = row["owner"], row["field"]
        if row["kind"] == "legacy":
            stats = legacy_armor_defaults(methods, owner, field, row["type"])
        elif row["kind"] == "registered":
            stats = registrate_armor_defaults(methods, owner, namespace, field)
        else:
            stats, _ = bound_configured_armor(methods, owner, namespace, field, row["type"], row["config_member"])
        if lines:
            lines.append("")
        profile = "ArmorDefaults"
        wear = "None" if stats.durability is None else f"Some({list(stats.durability)})"
        lines.extend([
            f"pub(crate) const {name.upper()}_PROFILE: {profile} = {profile} {{",
            f"    defense: {list(stats.defense)},",
            f"    durability: {wear},",
            f"    enchantability: {stats.enchantability},",
            f"    toughness: {stats.toughness},",
            f"    knockback: {stats.knockback},",
            "};",
        ])
    return lines


TOOL_PROPERTIES_MODULE = "src/release_tool_properties.rs"
TOOL_PROPERTIES_RULES = "tool-rules.json"


def native_armor_policy(rules):
    """An explicit native encoding policy, separate from original Java operands."""
    import re

    if not isinstance(rules, dict):
        raise ValueError("expected a native armor policy object")
    if "native_armor_components" not in rules:
        return None
    binding = rules["native_armor_components"]
    if (not isinstance(binding, dict) or binding.keys() != {"modifier_identity", "prior_compiled"}
            or binding["modifier_identity"] not in ("logical_item", "logical_attribute", "vanilla_slot")
            or not isinstance(binding["prior_compiled"], dict)
            or binding["prior_compiled"].keys() != {"commit", "rule_sha256", "rust_sha256"}
            or any(not isinstance(binding["prior_compiled"][key], str)
                   or not re.fullmatch(pattern, binding["prior_compiled"][key])
                   for key, pattern in (("commit", r"[0-9a-f]{40}"),
                                        ("rule_sha256", r"[0-9a-f]{64}"),
                                        ("rust_sha256", r"[0-9a-f]{64}")))):
        raise ValueError("expected an explicit native armor encoding and exact prior compiled proof")
    mode = binding["modifier_identity"]
    # The reviewed Java material families and their current native identity
    # strategies are intentionally not inferred from item names.
    expected = {"logical_item": "registered", "logical_attribute": "legacy"}
    if mode in expected:
        armor = rules.get("armor")
        if (not isinstance(armor, dict) or not armor or "armor_pieces" in rules
                or any(not isinstance(row, dict) or row.get("kind") != expected[mode]
                       for row in armor.values())):
            raise ValueError("native armor encoding requires matching released material family")
    elif not isinstance(rules.get("armor_pieces"), dict) or "armor" in rules:
        raise ValueError("native vanilla slot armor requires configured released pieces")
    return binding


def native_armor_component_lines(binding):
    """Emit the same typed NBT construction for the three explicit identity contracts."""
    mode = binding["modifier_identity"]
    logical = "_logical_id" if mode == "vanilla_slot" else "logical_id"
    identity = {
        "logical_item": "logical_id.to_owned()",
        "logical_attribute": 'format!("{logical_id}/{attribute}")',
        "vanilla_slot": "slot_modifier_id.to_owned()",
    }[mode]
    slot_identity = [
        "    let slot_modifier_id = match slot {",
        '        "head" => "minecraft:armor.helmet",',
        '        "chest" => "minecraft:armor.chestplate",',
        '        "legs" => "minecraft:armor.leggings",',
        '        "feet" => "minecraft:armor.boots",',
        '        _ => unreachable!("unknown catalog armor slot"),',
        "    };",
    ] if mode == "vanilla_slot" else []
    zero = 'amount == 0.0' if mode == "vanilla_slot" else 'amount == 0.0 && attribute != "armor"'
    lines = [
        "/// Native armor component construction; the caller retains dynamic stats, repair and extras.",
        "#[rustfmt::skip]",
        "pub(crate) fn native_armor_components(",
        "    equipped: [&str; 4],",
        "    amounts: [f64; 3],",
        "    counts: [i32; 2],",
        "    additional_attributes: Vec<fastnbt::Value>,",
        "    mut decorate: impl FnMut(&str, f64, &mut std::collections::HashMap<String, fastnbt::Value>),",
        ") -> std::collections::HashMap<String, fastnbt::Value> {",
        "    use fastnbt::{Value, nbt};",
        "    use std::collections::HashMap;",
        f"    let [{logical}, slot, sound, asset] = equipped;",
        "    let [durability, enchantability] = counts;",
        *slot_identity,
        "    let mut attributes = Vec::new();",
        '    for (attribute, amount) in ["armor", "armor_toughness", "knockback_resistance"].into_iter().zip(amounts) {',
        f"        if {zero} {{",
        "            continue;",
        "        }",
        f"        let modifier_id = {identity};",
        "        let mut modifier = HashMap::from([",
        '            ("id".into(), Value::String(modifier_id)),',
        '            ("type".into(), Value::String(format!("minecraft:{attribute}"))),',
        '            ("amount".into(), Value::Double(amount)),',
        '            ("operation".into(), Value::String("add_value".into())),',
        '            ("slot".into(), Value::String(slot.into())),',
        "        ]);",
        "        decorate(attribute, amount, &mut modifier);",
        "        attributes.push(Value::Compound(modifier));",
        "    }",
        "    attributes.extend(additional_attributes);",
        "    let mut components = HashMap::from([",
        '        ("minecraft:max_stack_size".into(), Value::Int(1)),',
        '        ("minecraft:max_damage".into(), Value::Int(durability)),',
        '        ("minecraft:enchantable".into(), nbt!({"value": enchantability})),',
        '        ("minecraft:equippable".into(), nbt!({"slot": slot, "equip_sound": sound, "asset_id": asset})),',
        "    ]);",
    ]
    if mode == "vanilla_slot":
        lines.extend([
            "    if !attributes.is_empty() {",
            '        components.insert("minecraft:attribute_modifiers".into(), Value::List(attributes));',
            "    }",
        ])
    else:
        lines.extend([
            '    components.insert("minecraft:damage".into(), Value::Int(0));',
            '    components.insert("minecraft:attribute_modifiers".into(), Value::List(attributes));',
        ])
    return [*lines, "    components", "}"]


def render_retained_native_armor(old_output, before, after):
    """Append only the new native encoder to the exact previously compiled tool module."""
    import hashlib
    import json

    binding = native_armor_policy(after)
    if (binding is None or not isinstance(before, dict) or "native_armor_components" in before
            or json.dumps(before, sort_keys=True) != json.dumps(
                {key: value for key, value in after.items() if key != "native_armor_components"}, sort_keys=True)
            or not isinstance(old_output, bytes) or not 0 < len(old_output) <= MAX_PROFILE_BYTES
            or hashlib.sha256(old_output).hexdigest() != binding["prior_compiled"]["rust_sha256"]
            or not old_output.startswith(b"// Generated from original registered item properties by scripts/port_factories.py --tools.\n")
            or not old_output.endswith(b"\n") or b"native_armor_components" in old_output):
        raise ValueError("native armor binding must preserve the exact previously compiled tool module")
    return old_output + ("\n" + "\n".join(native_armor_component_lines(binding)) + "\n").encode()


def released_tool_module(jar, rules):
    """Compile original item properties; neither identity nor defaults are inferred from names."""
    import re
    import zipfile

    from port_jar import Release
    from port_registrate import release_methods

    if (not isinstance(rules, dict) or rules.keys() - {"sha256", "namespace", "owner", "tools", "forwarded_parent",
                                                    "fire_opt_ins", "enchantability", "armor", "armor_pieces", "native_armor_components"}
            or not all(isinstance(rules.get(key), str) for key in ("sha256", "namespace", "owner"))
            or not re.fullmatch(r"[a-z][a-z0-9_]*", rules["namespace"]) or rules["namespace"] == "minecraft"
            or not re.fullmatch(r"[\w$/]+", rules["owner"], re.ASCII)
            or ("forwarded_parent" in rules and (not isinstance(rules["forwarded_parent"], str)
                or not re.fullmatch(r"[\w$/]+", rules["forwarded_parent"], re.ASCII)))
            or not isinstance(rules.get("tools"), list) or len(rules["tools"]) > 128
            or not any(rules.get(key) for key in ("tools", "fire_opt_ins", "enchantability", "armor", "armor_pieces"))
            or any(not isinstance(path, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", path) for path in rules["tools"])
            or len(set(rules["tools"])) != len(rules["tools"])):
        raise ValueError("expected pinned, named tool registration policy")
    binding = native_armor_policy(rules)
    release = Release(jar, normalize=False)
    if release.sha256 != rules["sha256"]:
        raise ValueError("tool registrations require the exact gameplay release")
    output = ["// Generated from original registered item properties by scripts/port_factories.py --tools.", ""]
    if "armor" in rules:
        output.extend(["use moddedmc_api::items::ArmorDefaults;", ""])
    symbols = set()
    with zipfile.ZipFile(jar) as archive:
        methods = release_methods(release, archive)
        for path in sorted(rules["tools"]):
            maximum, foil = registered_tool(methods, rules["owner"], rules["namespace"], path, rules.get("forwarded_parent"))
            if type(maximum) is not int or not 1 <= maximum <= 65535:
                raise ValueError("no representable released maximum: " + path)
            name = path.upper()
            names = {name} if foil is None else {name, name + "_FOIL"}
            if symbols & names:
                raise ValueError("tool names collide in generated Rust: " + path)
            symbols.update(names)
            output.append(f"pub(crate) const {name}: u16 = {maximum};")
            if foil is not None:
                output.append(f"pub(crate) const {name}_FOIL: bool = {str(foil).lower()};")
        if "fire_opt_ins" in rules:
            group = rules["fire_opt_ins"]
            if (not isinstance(group, dict) or group.keys() != {"owner","items"}
                    or not isinstance(group["owner"],str) or not re.fullmatch(r"[\w$/]+",group["owner"],re.ASCII)
                    or not isinstance(group["items"],list) or not 1 <= len(group["items"]) <= 128
                    or any(not isinstance(n,str) or not re.fullmatch(r"[a-z][a-z0-9_]*",n) for n in group["items"])
                    or len(group["items"]) != len(set(group["items"]))):
                raise ValueError("expected reviewed fire-resistant item registrations")
            if output[-1]:
                output.append("")
            output.append("/// Items whose original registered factory opts its own settings into fire resistance.")
            declaration = "pub(crate) const FIRE_RESISTANT: &[&str] = &["
            literals = []
            for n in sorted(group["items"]):
                if not registered_fire_opt_in(methods, group["owner"], rules["namespace"], n):
                    raise ValueError("factory does not set released fire resistance: " + n)
                literals.append(f'"{rules["namespace"]}:{n}"')
            inline = declaration + ", ".join(literals) + "];"
            if len(literals) == 1 and len(inline) <= 100:
                output.append(inline)
            else:
                output.extend([declaration, *(f"    {v}," for v in literals), "];"])
        if "enchantability" in rules:
            names = released_enchantability_lines(release_methods(release, archive, "--typed-tables"),
                                                  rules, rules["enchantability"])
            if symbols & {line.split()[2].rstrip(":") for line in names}:
                raise ValueError("tool and enchantability symbols collide")
            if output[-1]:
                output.append("")
            output.extend(names)
        if "armor" in rules:
            armor = released_armor_lines(release_methods(release, archive, "--typed-tables"),
                                         rules["namespace"], rules["armor"])
            previous = {line.split()[2].rstrip(":") for line in output if line.startswith("pub(crate) const ")}
            if previous & {line.split()[2].rstrip(":") for line in armor if line.startswith("pub(crate) const ")}:
                raise ValueError("tool and armor symbols collide")
            if output[-1]:
                output.append("")
            output.extend(armor)
        if "armor_pieces" in rules:
            if output[-1]:
                output.append("")
            output.extend(released_armor_piece_lines(release_methods(release, archive, "--typed-tables"),
                                                     rules, rules["armor_pieces"]))
    baseline = ("\n".join(output) + "\n").encode()
    if binding is not None:
        previous = {key: value for key, value in rules.items() if key != "native_armor_components"}
        return render_retained_native_armor(baseline, previous, rules)
    return baseline



ITEM_STACK_LIMITS_MODULE = "src/release_item_stack_limits.rs"
ITEM_STACK_LIMITS_RULES = "item_stack_limits-rules.json"
_STACK_SETTERS = {"stacksTo", "m_41487_"}


def literal_stack_operand(code):
    """A literal update on the same received/fresh Item.Properties builder."""
    import port_items

    setters = [op for op in code if len(op) == 4 and op[:2] == ("INVOKEVIRTUAL", PROPS)
               and op[2] in _STACK_SETTERS]
    if len(setters) != 1:
        raise ValueError("expected one explicit released stack operand")
    components, meat, remainder = port_items.property_updates(code, {}, {})
    value = components.get("minecraft:max_stack_size")
    if (meat or remainder is not None or components.keys() - {"minecraft:max_stack_size", "minecraft:rarity"}
            or type(value) is not int or not 1 <= value <= 99):
        raise ValueError("unreviewed released stack operand chain")
    return value


def _stack_registration(methods, rule):
    """Reuse the exact named registration and establish single final holder writes."""
    owner, path = rule["owner"], rule["path"]
    from port_classfile import straight_line

    holder, chain, target = registered_tool_chain(methods, owner, path)
    if target[2] != rule["field"]:
        raise ValueError("released stack registration field differs from the reviewed item")
    code = methods.get((owner, "<clinit>", "()V"), [])
    start, end = code.index(("STRING", path)) - 1, code.index(target)
    # The typed reader's jump indices count real instructions, not its
    # leading STATIC marker. Recheck the selected registration on that view.
    if (code[:1] != [("STATIC",)] or code[-1:] != [("RETURN",)]
            or not straight_line(code[1:end])
            or any(op[0].endswith("RETURN") for op in code[1:-1])
            or conditional_registration(code[1:], start - 1, end - 1)
            or (holder[1] == owner and code.index(("PUTSTATIC", *holder[1:])) >= start)):
        raise ValueError("conditional or not-yet-initialized item stack registration")
    for field, operation in ((holder, "GETSTATIC"), (target, "PUTSTATIC")):
        write = ("PUTSTATIC", *field[1:])
        if (("STATIC", *field[2:]) not in methods.get((field[1], "<fields>", "-"), [])
                or field[0] != operation
                or sum(body.count(write) for _, body in owner_method_items(methods, field[1])) != 1):
            raise ValueError("unsealed released stack registration field")
    return holder, chain, target


def _forge_stack_operand(methods, rule, namespace):
    from port_classfile import constructor

    holder, chain, target = _stack_registration(methods, rule)
    if target[-1] != "Lnet/minecraftforge/registries/RegistryObject;":
        raise ValueError("expected a direct Forge item registry object")
    factory = deferred_item_factory(methods, holder, chain, namespace, rule["path"])
    if factory[-1] != f"()L{ITEM};":
        raise ValueError("review the released plain Item supplier")
    code = methods.get(factory[-3:], [])
    if (len(code) < 10 or code[:6] != [("STATIC",), ("NEW", ITEM), ("DUP",), *constructor(PROPS)]
            or code[-2:] != [("INVOKESPECIAL", ITEM, "<init>", f"(L{PROPS};)V"), ("ARETURN",)]):
        raise ValueError("expected directly registered fresh vanilla Item properties")
    return literal_stack_operand(code[6:-2])


def _neo_received_stack_operand(methods, rule, namespace):
    """One exact received Properties update handed to a reviewed external superclass.

    Its literal stack operand is evidence; the external parent's implementation
    and effective runtime item admission are not inferred.
    """
    import port_items
    from port_classfile import constructor, straight_line

    owner, item_class, parent = rule["owner"], rule["item_class"], rule["parent"]
    registry_owner, registry_field = rule["registry_owner"], rule["registry_field"]
    neo = port_items.NEO
    items = neo + "$Items"
    deferred_item = "net/neoforged/neoforge/registries/DeferredItem"
    props = f"L{PROPS};"
    ident = "Lnet/minecraft/resources/Identifier;"
    key = "Lnet/minecraft/resources/ResourceKey;"
    function = "Ljava/util/function/Function;"
    string = "Ljava/lang/String;"
    holder, chain, target = _stack_registration(methods, rule)
    if (holder != ("GETSTATIC", registry_owner, registry_field, f"L{items};")
            or target != ("PUTSTATIC", owner, rule["field"], f"L{deferred_item};")
            or len(chain) != 2
            or len(chain[0]) != 7
            or chain[0][:5] != ("LAMBDA", "apply", "()" + function, "STATIC", owner)
            or chain[0][-1] != f"({ident})L{rule['factory_return']};"
            or chain[1] != ("INVOKEVIRTUAL", items, "register", f"({string}{function})L{deferred_item};")):
        raise ValueError("unreviewed NeoForge identifier item registration")
    # Require the exact literal item registry initialization, not a similarly
    # named other registry, an injected holder or a conditional alias.
    root_code = methods.get((registry_owner, "<clinit>", "()V"), [])
    write = ("PUTSTATIC", *holder[1:])
    if root_code.count(write) != 1:
        raise ValueError("missing unique NeoForge item registry initializer")
    at = root_code.index(write)
    if (at < 3 or root_code[:1] != [("STATIC",)] or root_code[-1:] != [("RETURN",)]
            or not straight_line(root_code[1:at+1])
            or any(op[0].endswith("RETURN") for op in root_code[1:-1])
            or root_code[at-2:at] != [("STRING", namespace),
                ("INVOKESTATIC", neo, "createItems", f"({string})L{items};")]
            or port_items.registries(methods, "ITEM").get(holder[1:]) != namespace):
        raise ValueError("unreviewed direct NeoForge item registry root")
    body = methods.get(chain[0][4:], [])
    if body != [("STATIC",), ("NEW", item_class), ("DUP",), *constructor(PROPS),
                ("GETSTATIC", "net/minecraft/core/registries/Registries", "ITEM", key), load(0),
                ("INVOKESTATIC", "net/minecraft/resources/ResourceKey", "create", f"({key}{ident}){key}"),
                ("INVOKEVIRTUAL", PROPS, "setId", f"({key}){props}"),
                ("INVOKESPECIAL", item_class, "<init>", f"({props})V"), ("ARETURN",)]:
        raise ValueError("unreviewed direct fresh identifier item factory")
    ctor_rows = list(owner_method_items(methods, item_class, "<init>"))
    type_rows = list(owner_method_items(methods, item_class, "<type>"))
    if len(ctor_rows) != 1 or ctor_rows[0][0][2] != f"({props})V" or len(type_rows) != 1 or type_rows[0][0][2] != parent:
        raise ValueError("unreviewed received item properties constructor")
    code = ctor_rows[0][1]
    if (len(code) != 7 or code[:3] != [("INSTANCE",), load(0), load(1)]
            or code[5:] != [("INVOKESPECIAL", parent, "<init>", f"({props})V"), ("RETURN",)]):
        raise ValueError("expected one direct literal property operand to the selected parent")
    return literal_stack_operand(code[3:5])


def _registrate_stack_tail(methods, rule, tail):
    import port_registrate as reg

    # The only selected tail is the released Create client model callback and
    # literal language label. Neither is used as stack or rendering evidence.
    supplier = "Ljava/util/function/Supplier;"
    fn = f"L{reg.API}/util/nullness/NonNullFunction;"
    consumer = f"L{reg.API}/util/nullness/NonNullConsumer;"
    model_desc = "(Lnet/minecraft/client/resources/model/BakedModel;)V"
    if (len(tail) != 6 or len(tail[0]) != 7 or tail[0][:5] != (
            "LAMBDA", "get", "()" + supplier, "STATIC", rule["owner"])
            or tail[0][-1] != "()" + fn
            or tail[1:4] != [
                ("INVOKESTATIC", reg.REGISTRATE, "itemModel", f"({supplier}){consumer}"),
                ("INVOKEVIRTUAL", reg.BUILDER, "onRegister", f"({consumer})L{reg.API}/builders/Builder;"),
                ("CHECKCAST", reg.BUILDER)]
            or not (tail[4] == ("TEXT",) or (len(tail[4]) == 2 and tail[4][0] == "STRING"
                                            and 1 <= len(tail[4][1]) <= 200))
            or tail[5] != ("INVOKEVIRTUAL", reg.BUILDER, "lang", f"(Ljava/lang/String;)L{reg.BUILDER};")):
        raise ValueError("unreviewed Registrate model callback or language tail")
    factory = methods.get(tail[0][4:], [])
    if factory != [("STATIC",),
                   ("LAMBDA", "apply", "()" + fn, "CONSTRUCTOR", rule["model_class"], "<init>", model_desc),
                   ("ARETURN",)]:
        raise ValueError("unreviewed Registrate client model supplier")


def _registrate_stack_operand(methods, rule, namespace):
    import port_registrate as reg

    holder, chain, target = _stack_registration(methods, rule)
    # The existing namespace recognizer follows the named Create alias.
    # Require the exact final returned root field, either directly or guarded
    # by Create's reviewed caller-package check before it is returned.
    root = (reg.CREATE, "REGISTRATE", f"L{reg.REGISTRATE};")
    root_get = ("GETSTATIC", *root)
    root_body = methods.get((reg.CREATE, "registrate", f"()L{reg.REGISTRATE};"), [])
    caller_guard = [
        ("GETSTATIC", reg.CREATE, "STACK_WALKER", "Ljava/lang/StackWalker;"),
        ("INVOKEVIRTUAL", "java/lang/StackWalker", "getCallerClass", "()Ljava/lang/Class;"),
        ("INVOKEVIRTUAL", "java/lang/Class", "getPackageName", "()Ljava/lang/String;"),
        ("STRING", "com.simibubi.create"),
        ("INVOKEVIRTUAL", "java/lang/String", "startsWith", "(Ljava/lang/String;)Z"),
        ("IFNE", "11"), ("NEW", "java/lang/UnsupportedOperationException"), ("DUP",), ("TEXT",),
        ("INVOKESPECIAL", "java/lang/UnsupportedOperationException", "<init>", "(Ljava/lang/String;)V"),
        ("ATHROW",),
    ]
    if (root_body not in [[("STATIC",), root_get, ("ARETURN",)],
                          [("STATIC",), *caller_guard, root_get, ("ARETURN",)]]
            or ("STATIC", *root[1:]) not in methods.get((reg.CREATE, "<fields>", "-"), [])
            or sum(body.count(("PUTSTATIC", *root)) for _, body in owner_method_items(methods, reg.CREATE)) != 1):
        raise ValueError("unproved released Registrate root field")
    item_class = rule["item_class"]
    desc = f"(L{PROPS};)V"
    if (reg.registered_namespace(methods, holder) != namespace or target[-1] != f"L{reg.ENTRY};"
            or len(chain) < 5 or chain[:2] != [
                ("LAMBDA", "apply", f"()L{reg.API}/util/nullness/NonNullFunction;",
                 "CONSTRUCTOR", item_class, "<init>", desc), reg.ITEM]
            or chain[-1] != reg.REGISTER or chain.count(reg.PROPERTIES) != 1):
        raise ValueError("unproved named Registrate stack operand")
    index = chain.index(reg.PROPERTIES)
    if index != 3:
        raise ValueError("expected the direct item property transformer before other callbacks")
    fn = chain[2]
    if (len(fn) != 7 or fn[:5] != ("LAMBDA", "apply", f"()L{reg.API}/util/nullness/NonNullUnaryOperator;",
                                   "STATIC", rule["owner"])
            or fn[-1] != f"(L{PROPS};)L{PROPS};"):
        raise ValueError("expected the same returned Registrate property instance")
    body = methods.get(fn[-3:], [])
    if body[:2] != [("STATIC",), load(0)] or body[-1:] != [("ARETURN",)]:
        raise ValueError("unproved returned item stack properties")
    _registrate_stack_tail(methods, rule, chain[4:-1])
    ctor = methods.get((item_class, "<init>", desc), [])
    from port_classfile import straight_line
    if ((item_class, "<type>", ITEM) not in methods or ctor[:4] != [
            ("INSTANCE",), load(0), load(1), ("INVOKESPECIAL", ITEM, "<init>", desc)]
            or ctor[-1:] != [("RETURN",)] or not straight_line(ctor[4:]) or any(
                op == load(1) or PROPS in op for op in ctor[4:])):
        raise ValueError("registered stack properties are not passed unchanged into Item")
    return literal_stack_operand(body[2:-1])



_RS_IDENT = "net/minecraft/resources/Identifier"
_RS_KEY = "net/minecraft/resources/ResourceKey"
_RS_REGISTRY = "net/minecraft/core/Registry"
_RS_BUILTIN = "net/minecraft/core/registries/BuiltInRegistries"
_RS_SUP = "Ljava/util/function/Supplier;"


def _fabric_stack_ids(methods, rule, namespace):
    from port_factory_components import scalar_body, scalar_field

    owner, ident = rule["ids"], rule["identifier"]
    code = scalar_body(methods, ident, "createIdentifier", f"(Ljava/lang/String;)L{_RS_IDENT};", "STATIC")
    if code != [("STRING", namespace), load(0),
                ("INVOKESTATIC", _RS_IDENT, "fromNamespaceAndPath",
                 f"(Ljava/lang/String;Ljava/lang/String;)L{_RS_IDENT};"), ("ARETURN",)]:
        raise ValueError("unproved released item ID namespace")
    init = scalar_body(methods, owner, "<clinit>", "()V", "STATIC")
    result = {}
    for binding in rule["bindings"]:
        field, path = binding["id_field"], binding["path"]
        at = scalar_field(methods, owner, field, f"L{_RS_IDENT};", init)
        if (at < 2 or init[at-2:at] != [
                ("STRING", path), ("INVOKESTATIC", ident, "createIdentifier",
                                  f"(Ljava/lang/String;)L{_RS_IDENT};")]):
            raise ValueError("unproved released literal registered item identifier")
        result[binding["creative"]] = ("GETSTATIC", owner, field, f"L{_RS_IDENT};")
    return result


def _fabric_stack_registration(methods, rule, namespace, metadata, ids):
    from port_factory_components import direct_registry_callback, scalar_body

    owner, entry, callback, direct, holder = (
        rule[key] for key in ("owner", "entry", "callback", "direct", "holder"))
    callback_desc, call_desc = direct_registry_callback(methods, owner, entry, callback, direct, namespace, metadata)
    content = scalar_body(methods, entry, "registerContent", "()V", "INSTANCE")
    init = scalar_body(methods, entry, "onInitialize", "()V", "INSTANCE")
    starts = [i for i, op in enumerate(init) if op in {
        (call, entry, "registerContent", "()V") for call in ("INVOKESPECIAL", "INVOKEVIRTUAL")}]
    if (len(starts) != 1 or starts[0] == 0 or init[starts[0]-1] != load(0)
            or _reassigned_reference(init[:starts[0]], {"0"})):
        raise ValueError("unproved actual Fabric main item registration")
    _fabric_stack_callback_site(content, rule, call_desc)
    code = scalar_body(methods, entry, "registerCustomItems", call_desc, "INSTANCE")
    instance = ("PUTSTATIC", holder, "INSTANCE", f"L{holder};")
    holder_init = scalar_body(methods, holder, "<clinit>", "()V", "STATIC")
    if (("STATIC", "INSTANCE", f"L{holder};") not in methods.get((holder, "<fields>", "-"), [])
            or holder_init != [("NEW", holder), ("DUP",),
                               ("INVOKESPECIAL", holder, "<init>", "()V"), instance, ("RETURN",)]
            or sum(body.count(instance) for _, body in owner_method_items(methods, holder)) != 1):
        raise ValueError("unproved item registry binding holder")
    for binding in rule["bindings"]:
        setter, field = binding["setter"], binding["holder_field"]
        bind = scalar_body(methods, holder, setter, f"({_RS_SUP})V", "INSTANCE")
        write = ("PUTFIELD", holder, field, _RS_SUP)
        if (bind != [load(0), load(1), write, ("RETURN",)]
                or sum(body.count(write) for _, body in owner_method_items(methods, holder)) != 1):
            raise ValueError("unproved direct released registered item setter")
        site = ("INVOKEVIRTUAL", holder, setter, f"({_RS_SUP})V")
        if code.count(site) != 1 or code.count(ids[binding["creative"]]) != 1:
            raise ValueError("missing or repeated selected released item registration")
        _fabric_stack_registered_factory(methods, rule, binding, ids[binding["creative"]],
                                         code, code.index(site), callback_desc)


def _fabric_stack_operand(methods, rule, namespace, metadata):
    ids = _fabric_stack_ids(methods, rule, namespace)
    _fabric_stack_registration(methods, rule, namespace, metadata, ids)
    return _fabric_stack_constructor(methods, rule, ids)



def _reassigned_reference(code, slots):
    return any(len(op) >= 2 and op[0] in {"STORE", "INC"} and op[1] in slots for op in code)


def _fabric_stack_callback_site(content, rule, call_desc):
    entry, owner, direct = (rule[key] for key in ("entry", "owner", "direct"))
    calls = {("INVOKEVIRTUAL", entry, "registerCustomItems", call_desc),
             ("INVOKESPECIAL", entry, "registerCustomItems", call_desc)}
    matches = [i for i, op in enumerate(content) if op in calls]
    if (len(matches) != 1 or matches[0] < 10
            or _reassigned_reference(content[:matches[0]], {"0"})):
        raise ValueError("missing actual main Fabric item callback")
    end = matches[0]
    window = content[end-10:end+1]
    store = window[4]
    if (len(store) != 2 or store[0] != "STORE" or not store[1].isdigit() or int(store[1]) < 1
            or window[:4] != [
                ("NEW", direct), ("DUP",), ("GETSTATIC", _RS_BUILTIN, "ITEM", "Lnet/minecraft/core/DefaultedRegistry;"),
                ("INVOKESPECIAL", direct, "<init>", f"(L{_RS_REGISTRY};)V")]
            or window[5:7] != [load(0), ("LOAD", store[1])]
            or window[7] not in {("INVOKEVIRTUAL", declared, "registerItems", call_desc)
                                  for declared in {owner, entry}}
            or window[8:10] != [load(0), ("LOAD", store[1])]):
        raise ValueError("unproved direct Fabric ITEM registry callback and same local receiver")


def _fabric_stack_registered_factory(methods, rule, binding, id_ref, code, end, callback_desc):
    entry, holder, callback, item = (rule[key] for key in ("entry", "holder", "callback", "item_class"))
    anonymous = binding["anonymous"]
    # The selected callback captures the actual receiver. The anonymous
    # constructor discards only the enclosing reference null check.
    if end < 6 or _reassigned_reference(code[:end], {"0", "1"}):
        raise ValueError("incomplete or reassigned Fabric selected item registration")
    window = code[end-6:end]
    handle = window[4]
    if (window[:4] != [("GETSTATIC", holder, "INSTANCE", f"L{holder};"), load(1), id_ref, load(0)]
            or len(handle) != 7 or handle[:3] != ("LAMBDA", "get", f"(L{entry};){_RS_SUP}")
            or handle[3:5] != ("VIRTUAL", entry)
            or handle[-1] != f"()L{item};"
            or window[5] != ("INVOKEINTERFACE", callback, "register", callback_desc)):
        raise ValueError("unproved selected Fabric captured item supplier")
    body = methods.get(handle[4:], [])
    desc = f"(L{entry};Z)V"
    if body != [("INSTANCE",), ("NEW", anonymous), ("DUP",), load(0), ("INT", str(int(binding["creative"]))),
                ("INVOKESPECIAL", anonymous, "<init>", desc), ("ARETURN",)]:
        raise ValueError("unproved actual ordinary/creative item factory constructor")
    ctor = methods.get((anonymous, "<init>", desc), [])
    if ((anonymous, "<type>", item) not in methods or ctor != [
            ("INSTANCE",), load(1), ("DUP",),
            ("INVOKESTATIC", "java/util/Objects", "requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;"),
            ("POP",), ("POP",), load(0), load(2), ("INVOKESPECIAL", item, "<init>", "(Z)V"),
            ("RETURN",)]):
        raise ValueError("anonymous item does not directly forward the selected ordinary/creative constructor operand")


def _fabric_stack_constructor(methods, rule, ids):
    from port_classfile import constructor

    item, parent, base = (rule[key] for key in ("item_class", "parent", "base"))
    api = "com/refinedmods/refinedstorage/common/api/RefinedStorageApi"
    energy = "com/refinedmods/refinedstorage/common/api/support/energy/EnergyItemHelper"
    network = "com/refinedmods/refinedstorage/common/api/support/network/item/NetworkItemHelper"
    props_desc = f"L{PROPS};"
    base_desc = f"({props_desc}L{energy};)V"
    parent_desc = f"({props_desc}L{energy};L{network};)V"
    api_ref = ("GETSTATIC", api, "INSTANCE", f"L{api};")
    code = methods.get((item, "<init>", "(Z)V"), [])
    if (len(code) != 24 or code[:5] != [("INSTANCE",), load(0), *constructor(PROPS)]
            or code[7:] != [
                ("GETSTATIC", "net/minecraft/core/registries/Registries", "ITEM", f"L{_RS_KEY};"),
                load(1), ("IFEQ", "11"), ids[True], ("GOTO", "12"), ids[False],
                ("INVOKESTATIC", _RS_KEY, "create", f"(L{_RS_KEY};L{_RS_IDENT};)L{_RS_KEY};"),
                ("INVOKEVIRTUAL", PROPS, "setId", f"(L{_RS_KEY};){props_desc}"),
                api_ref, ("INVOKEINTERFACE", api, "getEnergyItemHelper", f"()L{energy};"),
                api_ref, ("INVOKEINTERFACE", api, "getNetworkItemHelper", f"()L{network};"),
                ("INVOKESPECIAL", parent, "<init>", parent_desc),
                load(0), load(1), ("PUTFIELD", item, "creative", "Z"), ("RETURN",)]):
        raise ValueError("unproved fresh shared item Properties or selected ordinary/creative ID branches")
    if ((item, "<type>", parent) not in methods or (parent, "<type>", base) not in methods
            or (base, "<type>", ITEM) not in methods
            or methods.get((parent, "<init>", parent_desc)) != [
                ("INSTANCE",), load(0), load(1), load(2), ("INVOKESPECIAL", base, "<init>", base_desc),
                load(0), load(3), ("PUTFIELD", parent, "helper", f"L{network};"), ("RETURN",)]
            or methods.get((base, "<init>", base_desc)) != [
                ("INSTANCE",), load(0), load(1), ("INVOKESPECIAL", ITEM, "<init>", f"({props_desc})V"),
                load(0), load(2), ("PUTFIELD", base, "helper", f"L{energy};"), ("RETURN",)]):
        raise ValueError("item properties are not directly forwarded by the reviewed superclass chain")
    return literal_stack_operand(code[5:7])



def checked_stack_profiles(policy, expected=None):
    """The same reviewed source policy for extraction and retained native binding."""
    import re

    from port_factory_receivers import OWNER
    import port_registrate as reg

    base = {"sha256", "namespace", "profiles"}
    if (not isinstance(policy, dict) or not base <= policy.keys() <= base | {"native_bindings"}
            or not isinstance(policy["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", policy["sha256"])
            or expected is not None and expected != policy["sha256"]
            or not isinstance(policy["namespace"], str) or not re.fullmatch(r"[a-z][a-z0-9_]*", policy["namespace"])
            or policy["namespace"] == "minecraft" or not isinstance(policy["profiles"], dict)
            or not 1 <= len(policy["profiles"]) <= 32):
        raise ValueError("expected pinned primary literal item stack profiles")
    namespace = policy["namespace"]
    common = {"dialect", "owner"}
    item_roles = {"owner", "item_class"}
    fabric_roles = {"owner", "entry", "callback", "direct", "holder", "identifier", "ids",
                    "item_class", "parent", "base"}
    owners, identities, referenced = set(), set(), set()
    profile_paths = {}

    def path_name(value):
        return isinstance(value, str) and re.fullmatch(r"[a-z][a-z0-9_]{0,63}", value)

    def field_name(value):
        return isinstance(value, str) and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]{0,127}", value)

    def class_name(value):
        return isinstance(value, str) and OWNER.fullmatch(value)

    for name, row in policy["profiles"].items():
        if not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name) or not isinstance(row, dict):
            raise ValueError("invalid released item stack symbol")
        if not isinstance(row.get("dialect"), str):
            raise ValueError("invalid released stack dialect")
        if row["dialect"] in {"forge_plain", "registrate"}:
            form = row["dialect"]
            if (row.keys() != common | {"path", "field"} | ({"item_class", "model_class"} if form == "registrate" else set())
                    or not path_name(row["path"]) or row["path"].upper() != name
                    or not field_name(row["field"]) or name != row["field"]
                    or not all(class_name(row[key]) for key in (item_roles | {"model_class"}) & row.keys())):
                raise ValueError("invalid reviewed direct stack registration")
            owners.update(row[key] for key in item_roles & row.keys())
            if form == "registrate":
                owners.add(reg.CREATE)
                referenced.add(row["model_class"])
            paths = [row["path"]]
        elif row["dialect"] == "neo_received_operand":
            if (row.keys() != common | {"path", "field", "item_class", "registry_owner", "registry_field", "parent",
                                       "factory_return"}
                    or not path_name(row["path"]) or row["path"].upper() != name or row["field"] != name
                    or row["factory_return"] not in (row["item_class"], ITEM)
                    or not field_name(row["field"]) or not field_name(row["registry_field"])
                    or not all(class_name(row[k]) for k in {"owner", "item_class", "registry_owner", "parent"})
                    or len({row["owner"], row["item_class"], row["registry_owner"], row["parent"]}) != 4):
                raise ValueError("invalid reviewed NeoForge received stack operand")
            owners.update(row[k] for k in {"owner", "item_class", "registry_owner"})
            paths = [row["path"]]
        elif row.get("dialect") == "fabric_boolean_pair":
            if (row.keys() != {"dialect", "bindings"} | fabric_roles
                    or not all(class_name(row[key]) for key in fabric_roles)
                    or not isinstance(row["bindings"], list) or len(row["bindings"]) != 2):
                raise ValueError("invalid reviewed Fabric item stack pair")
            owners.update(row[k] for k in fabric_roles)
            flags, paths = {}, []
            for binding in row["bindings"]:
                if (not isinstance(binding, dict)
                        or binding.keys() != {"path", "id_field", "holder_field", "setter", "creative", "anonymous"}
                        or not path_name(binding["path"]) or binding["id_field"] != binding["path"].upper()
                        or not all(field_name(binding[key]) for key in {"id_field", "holder_field", "setter"})
                        or type(binding["creative"]) is not bool or binding["creative"] in flags
                        or not class_name(binding["anonymous"]) or binding["anonymous"] in owners):
                    raise ValueError("invalid reviewed Fabric registered item binding")
                flags[binding["creative"]] = binding["path"]
                paths.append(binding["path"])
                owners.add(binding["anonymous"])
            if (flags.get(False, "").upper() != name
                    or flags.get(True) != "creative_" + flags.get(False, "")):
                raise ValueError("expected the paired ordinary and creative item registration names")
        else:
            raise ValueError("unsupported released item stack registration dialect")
        if identities.intersection(paths) or len(set(paths)) != len(paths):
            raise ValueError("duplicate released item stack registration")
        identities.update(paths)
        profile_paths[name] = tuple(paths)

    binding_names = policy.get("native_bindings")
    native_bindings = {}
    if "native_bindings" in policy:
        if (not isinstance(binding_names, list) or not 1 <= len(binding_names) <= 32
                or any(not isinstance(name, str) or name not in profile_paths for name in binding_names)
                or len(set(binding_names)) != len(binding_names)):
            raise ValueError("expected unique bindings of reviewed item stack profiles")
        native_bindings = {f"{namespace}:{path}": name
                           for name in binding_names for path in profile_paths[name]}
    return namespace, owners, referenced, native_bindings


def render_stack_limit_module(values, native_bindings):
    lines = ["//! Generated from released literal Item.Properties stack operands.",
             "//! This is a requested input, not independent native admission or gameplay proof.", ""]
    lines.extend(f"pub(crate) const {name}_STACK_LIMIT: i32 = {value};"
                 for name, value in sorted(values.items()))
    if native_bindings:
        lines.extend(("", "pub(crate) fn native_stack_limit(id: &str) -> Option<i32> {",
                      "    Some(match id {"))
        lines.extend(f'        "{ident}" => {name}_STACK_LIMIT,'
                     for ident, name in sorted(native_bindings.items()))
        lines.extend(("        _ => return None,", "    })", "}"))
    return ("\n".join(lines) + "\n").encode()


def render_locked_native_stack_limit_binding(raw, before, after):
    """Append reviewed ID-to-operand bindings, not new values or physical admission."""
    import re

    if (not isinstance(before, dict) or not isinstance(after, dict) or "native_bindings" in before
            or {key: value for key, value in after.items() if key != "native_bindings"} != before):
        raise ValueError("retained native stack limits may only add the binding selection")
    checked_stack_profiles(before)
    _, _, _, native_bindings = checked_stack_profiles(after)
    if not native_bindings:
        raise ValueError("retained native stack limits require a new binding selection")
    text = raw.decode("utf-8")
    values = {}
    for name in before["profiles"]:
        matches = re.findall(rf"^pub\(crate\) const {name}_STACK_LIMIT: i32 = ([1-9][0-9]?);$",
                             text, re.MULTILINE)
        if len(matches) != 1 or not 1 <= int(matches[0]) <= 99:
            raise ValueError("retained stack operand declaration differs")
        values[name] = int(matches[0])
    if raw != render_stack_limit_module(values, {}):
        raise ValueError("retained stack operand output is not the complete original generation")
    return render_stack_limit_module(values, native_bindings)


def released_stack_limits_module(jar, policy, expected=None):
    """Generate only named released literal stack operands; physical registration stays Rust-owned."""
    import hashlib
    import zipfile

    from port_factory_receivers import ClassIndex
    from port_jar import MAX_MEMBER, Release, decode
    import port_items
    import port_registrate as reg

    namespace, owners, referenced, native_bindings = checked_stack_profiles(policy, expected)
    release = Release.members(jar)
    if release.sha256 != policy["sha256"]:
        raise ValueError("source release differs from exact item stack pin")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"},
                           max_classes=64, max_member=MAX_MEMBER)
        external = {ITEM, PROPS, "net/minecraft/world/item/Rarity", port_items.FORGE,
                    "net/minecraftforge/registries/RegistryObject", "net/minecraftforge/registries/ForgeRegistries",
                    "net/minecraftforge/registries/IForgeRegistry",
                    reg.BUILDER, reg.ENTRY, reg.API + "/builders/Builder", reg.API + "/AbstractRegistrate",
                    *(reg.API + "/util/nullness/" + name for name in
                      ("NonNullFunction", "NonNullConsumer", "NonNullUnaryOperator", "NonNullSupplier")),
                    _RS_IDENT, _RS_KEY, _RS_REGISTRY, _RS_BUILTIN, "net/minecraft/core/DefaultedRegistry",
                    "net/minecraft/core/registries/Registries", "net/fabricmc/api/ModInitializer",
                    "net/minecraft/client/resources/model/BakedModel", "net/minecraft/world/item/ArmorItem",
                    "net/minecraft/world/level/block/DispenserBlock", "net/minecraft/core/dispenser/DispenseItemBehavior",
                    "net/minecraft/world/level/ItemLike", "java/util/Objects",
                    "java/lang/Record", "java/lang/Object", "java/util/function/Supplier"}
        neo_profiles = [row for row in policy["profiles"].values() if row["dialect"] == "neo_received_operand"]
        if neo_profiles:
            external.update({port_items.NEO, port_items.NEO + "$Items",
                             "net/neoforged/neoforge/registries/DeferredItem", "java/util/function/Function",
                             *(row["parent"] for row in neo_profiles)})
        if owners & external or any(("class", cls + ".class") in release.hashes or cls in index.versioned
                                    for cls in external):
            raise ValueError("release shadows the reviewed item stack API")
        if any(("class", cls + ".class") not in release.hashes or cls in index.versioned for cls in referenced):
            raise ValueError("missing exact primary client callback class")
        index.require(owners)
        methods = index.tables["--typed-tables"]
        metadata = {}
        if any(row["dialect"] == "fabric_boolean_pair" for row in policy["profiles"].values()):
            if ("other", "fabric.mod.json") not in release.hashes:
                raise ValueError("missing actual Fabric item manifest")
            member = archive.getinfo("fabric.mod.json")
            if member.file_size > 64 << 10:
                raise ValueError("oversized Fabric item manifest")
            raw = archive.read(member)
            if hashlib.sha256(raw).hexdigest() != release.hashes[("other", "fabric.mod.json")]:
                raise ValueError("changed Fabric item manifest")
            metadata, _ = decode(raw, member.filename)
            if not isinstance(metadata, dict) or not isinstance(metadata.get("entrypoints"), dict):
                raise ValueError("invalid actual Fabric item manifest")
        values = {}
        for name, row in sorted(policy["profiles"].items()):
            form = row["dialect"]
            if form == "forge_plain":
                value = _forge_stack_operand(methods, row, namespace)
            elif form == "registrate":
                value = _registrate_stack_operand(methods, row, namespace)
            elif form == "neo_received_operand":
                value = _neo_received_stack_operand(methods, row, namespace)
            else:
                value = _fabric_stack_operand(methods, row, namespace, metadata)
            if type(value) is not int or not 1 <= value <= 99:
                raise ValueError("unrepresentable released item stack operand")
            values[name] = value
    return render_stack_limit_module(values, native_bindings)
