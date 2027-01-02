"""Index actual hook declarations and rank shared review work. No mod classes are loaded."""

import csv
import hashlib
import json
import os
import re
import struct
from collections import Counter, defaultdict, deque
from fnmatch import fnmatchcase
from functools import partial
from pathlib import Path

import port_actions
from port_classfile import control_edges, control_reachable, owned_control_scope, read_classes, reuse_registration_process
from port_config_static import SPECS
from port_jar import MAX_TOTAL, RESERVED, Release, decode, safe_path

ZETA = "Lorg/violetmoon/zeta/"
ZETA_EVENTS = {ZETA + "event/bus/PlayEvent;": "play", ZETA + "event/bus/LoadEvent;": "load"}
ZETA_MODULE = ZETA + "module/ZetaLoadModule;"
SPEC_SCALARS = tuple(f"L{spec}${kind}Value;" for spec in SPECS for kind in ("Boolean", "Int"))
MARKERS = (*(f"L{spec}$Builder;".encode() for spec in SPECS),
           b"org/spongepowered/asm/mixin/", b"com/llamalad7/mixinextras/", b"/SubscribeEvent;",
           *(marker.encode() for marker in (*ZETA_EVENTS, ZETA_MODULE, ZETA + "config/Config;")),
           b"/IEventBus", b"net/fabricmc/fabric/api/event/Event",
           b"registries/DeferredRegister", b"net/minecraft/core/Registry", b"net/minecraft/class_2378",
           b"/Registrate", b"/CreateRegistrate")
LOADERS = {"fabric.mod.json": "fabric", "META-INF/mods.toml": "forge", "META-INF/neoforge.mods.toml": "neoforge"}
MIXIN = "Lorg/spongepowered/asm/mixin/"
EXTRAS = "Lcom/llamalad7/mixinextras/"
INJECTORS = {"Inject", "Redirect", "ModifyArg", "ModifyArgs", "ModifyConstant", "ModifyVariable",
             "Overwrite", "Accessor", "Invoker", "WrapOperation", "WrapMethod", "WrapWithCondition",
             "ModifyExpressionValue", "ModifyReturnValue", "ModifyReceiver"}
MAX_FRAMES = 64 << 20
MAX_LINKS = 250_000
MAX_COMBINATIONS = 256
MAX_SYMBOL = 1024
CLIENT_PATHS = ("net/minecraft/client/", "net/neoforged/neoforge/client/", "net/minecraftforge/client/",
                "org/violetmoon/zeta/client/", "org/violetmoon/zeta/event/play/client/",
                "net/fabricmc/fabric/api/client/", "net/fabricmc/fabric/api/event/client/")
CLIENT_EVENTS = {"net/neoforged/fml/event/lifecycle/FMLClientSetupEvent",
                 "net/minecraftforge/fml/event/lifecycle/FMLClientSetupEvent"}
EVENT = re.compile(r"\(L([^;]+);\)V$")
LOCATOR = re.compile(r"(?:L([^;]+);)?([^\s(]+)(?:\(.*)?")
MANIFEST = Path(__file__).with_name("port_hook_candidates.json")
# A body call is a possible effect of a hook, not another registration site
# or proof that any path actually runs it.
BODY_EFFECTS = {
    "net/minecraft/world/entity/player/Player.causeFoodExhaustion(F)V":
        "moddedmc:interaction.add_exhaustion",
    "net/minecraft/server/level/ServerPlayer.causeFoodExhaustion(F)V":
        "moddedmc:interaction.add_exhaustion",
    # An exact clear-fire call is a candidate for the existing set-on-fire SDK
    # with zero ticks. Do not assume all "fire" or named mod methods mean that.
    "net/minecraft/world/entity/Entity.clearFire()V": "moddedmc:mobs.set_on_fire",
    "net/minecraft/world/entity/LivingEntity.clearFire()V": "moddedmc:mobs.set_on_fire",
    "net/minecraft/world/entity/player/Player.clearFire()V": "moddedmc:mobs.set_on_fire",
    "net/minecraft/server/level/ServerPlayer.clearFire()V": "moddedmc:mobs.set_on_fire",
    # 1.20.1 intermediary ServerPlayer.clearFire invocation observed in a release.
    "net/minecraft/class_3222.method_5646()V": "moddedmc:mobs.set_on_fire",
    # Exact native stack drop and durability calls: context remains a candidate.
    "net/minecraft/class_1297.method_5775(Lnet/minecraft/class_1799;)Lnet/minecraft/class_1542;":
        "moddedmc:item_stacks.spawn",
    "net/minecraft/class_1799.method_7956(ILnet/minecraft/class_1309;Ljava/util/function/Consumer;)V":
        "moddedmc:item_stacks.damage",
}
EFFECT_MARKERS = tuple(sorted({call.partition(".")[2].split("(", 1)[0].encode()
                               for call in BODY_EFFECTS}))
MAX_EFFECT_NODES = 16_384
MAX_EFFECT_EDGES = 65_536


def corpus_entries(path, directory):
    """Read the frozen recompiler corpus without downloading anything or trusting filenames."""
    entries, missing = [], []
    with path.open(encoding="utf-8-sig", newline="") as file:
        for row in csv.DictReader(file, delimiter="\t"):
            name, slug, digest = (row.get(field) for field in ("file", "slug", "sha512"))
            if (not name or not name.endswith(".jar") or not name.isprintable()
                    or any(c in name for c in '/\\:<>"|?*') or RESERVED.fullmatch(name.lower())
                    or not slug or not re.fullmatch(r"[A-Za-z0-9_.-]+", slug)
                    or not re.fullmatch(r"[a-fA-F0-9]{128}", digest or "")):
                raise ValueError("invalid frozen corpus entry")
            jar = safe_path(directory / name)
            if not jar.exists():
                missing.append(slug)
                continue
            if jar.stat().st_size > MAX_TOTAL:
                raise ValueError(f"unsafe cached release {name}")
            with jar.open("rb") as source:
                if hashlib.file_digest(source, "sha512").hexdigest() != digest.lower():
                    raise ValueError(f"corpus checksum mismatch for {slug}")
            entries.append({"port": slug, "jar": str(jar)})
    if not entries:
        raise ValueError("no cached JARs for this corpus")
    return entries, missing


def many(value):
    if value is None:
        return []
    return value if isinstance(value, list) else [value]


def symbol(text):
    return isinstance(text, str) and 0 < len(text) <= MAX_SYMBOL and text.isprintable()


def client_target(target):
    return target in CLIENT_EVENTS or target.startswith(CLIENT_PATHS)


def class_id(text):
    return (text[1:-1] if text.startswith("L") and text.endswith(";") else text).replace(".", "/")


def simple(annotation):
    return annotation["@"].rsplit("/", 1)[-1].rstrip(";")


def event_type(signature):
    match = EVENT.search(signature)
    return match[1] if match else ""


def mixin_targets(declaration, method, annotation):
    """Keep overloads and raw selectors in evidence. Group by target member only for review."""
    kind = simple(annotation)
    selectors = many(annotation.get("method"))
    if kind == "Overwrite":
        selectors = [method]
    elif kind in {"Accessor", "Invoker"}:
        selectors = many(annotation.get("value"))
    declared = [target for key in ("value", "targets") for target in many(declaration.get(key))]
    if (len(selectors) * max(1, len(declared)) > MAX_COMBINATIONS or len(declared) > MAX_COMBINATIONS
            or not all(map(symbol, declared + selectors))):
        return [], []
    targets = sorted({class_id(target) for target in declared})
    keys = set()
    for selector in selectors:
        match = LOCATOR.fullmatch(selector)
        if not match or any(c in match[2] for c in "*{}:;/"):
            return [], targets
        for target in ([class_id(match[1])] if match[1] else targets):
            keys.add(f"{target}.{match[2]}")
    return sorted(keys), targets


def client_only(owner, annotations, configs):
    sides = configs.get(owner, set())
    if sides == {"client"}:
        return True
    for annotation in annotations:
        if annotation["@"] == ZETA_MODULE and annotation.get("clientReplacement") is True:
            return True
        if simple(annotation) in {"OnlyIn", "Environment", "EventBusSubscriber", "Mod$EventBusSubscriber"}:
            if many(annotation.get("value")) == ["CLIENT"]:
                return True
    return False


def config(row, name, raw):
    if name.startswith(("assets/", "data/")) or "refmap" in name.lower():
        return
    try:
        obj, _ = decode(raw, name)
        if not isinstance(obj, dict) or not isinstance(obj.get("package"), str):
            return
        if not symbol(obj["package"]):
            raise ValueError("invalid mixin package")
        for side in ("mixins", "client", "server"):
            values = obj.get(side, [])
            if (not isinstance(values, list) or len(values) > 8192
                    or not all(symbol(value) for value in values)):
                raise ValueError("unsupported mixin entries")
            for value in values:
                row["sides"][class_id(obj["package"] + "." + value)].add(side)
        if obj.get("plugin"):
            row["review"].append(f"{name}: conditional mixin plugin")
    except ValueError:
        row["review"].append(f"{name}: unreadable mixin configuration")


# These are last arguments, not inferred control flow. A different overload,
# an intervening instruction or a second use of the call is not a unique operand.
RAY_ARGS = {
    "item": ("net/minecraft/world/item/ItemStack.is(Lnet/minecraft/world/item/Item;)Z",
             "net/minecraft/world/item/Items", "net/minecraft/world/item/Item"),
    "block": ("net/minecraft/world/level/block/state/BlockState.is(Lnet/minecraft/world/level/block/Block;)Z",
              "net/minecraft/world/level/block/Blocks", "net/minecraft/world/level/block/Block"),
    "fluid": ("net/minecraft/world/item/Item.getPlayerPOVHitResult(Lnet/minecraft/world/level/Level;"
              "Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/level/ClipContext$Fluid;)"
              "Lnet/minecraft/world/phys/BlockHitResult;", "net/minecraft/world/level/ClipContext$Fluid",
              "net/minecraft/world/level/ClipContext$Fluid"),
}


def item_ray(method):
    operands = method.get("operands", {})
    if RAY_ARGS["fluid"][0] not in operands:
        return None
    result = {}
    for key, (call, owner, kind) in RAY_ARGS.items():
        target, _, descriptor = operands.get(call, "").partition(":")
        source, _, name = target.partition(".")
        if source != owner or descriptor != f"L{kind};" or not re.fullmatch("[A-Z][A-Z0-9_]{0,127}", name):
            return {"ambiguous": True}
        result[key] = name
    return result


def ray_operation(row, site):
    entry = row.get("triage", {}).get(site, {})
    if entry.get("item_ray") and entry.get("operations") == ["moddedmc:native_item_use.on_use"]:
        return entry["operations"][0]


def bind_item_rays(row):
    """Narrow the broad event alias only for an exact vanilla item use site."""
    counts = Counter(port_actions.key(hook) for hook in row["hooks"])
    for hook in row["hooks"]:
        if not (ray := hook.get("item_ray")):
            continue
        site = port_actions.key(hook)
        entry = row["triage"][site]
        if hook["kind"] != "subscriber" or entry["operations"] != ["moddedmc:interaction.on_use_item"]:
            continue
        if counts[site] != 1 or hook.get("truncated_calls") or ray.get("ambiguous"):
            entry.update(item_ray={"ambiguous": True}, sdk_review="ambiguous")
            continue
        entry["item_ray"] = ray
        if entry["activity"] not in ("client_only", "ambiguous"):
            entry["operations"] = ["moddedmc:native_item_use.on_use"]


def static_callback_ref(hint):
    """A reader-proven exact static method handle; a hint alone is not proof."""
    if not symbol(hint) or not hint.startswith("L"):
        return None
    owner, sep, signature = hint[1:].partition(";")
    if (not sep or not owner or signature.startswith("<") or "(" not in signature
            or ")" not in signature):
        return None
    return owner + "." + signature


def record_effect_access(row, owner, annotations, result):
    """Retain only exact references within this archive and registered SDK hints.

    Scanned leaf classes may have no hook annotations; this is not a new hook.
    """
    access = result.pop("effect_access", {})
    virtual = result.pop("effect_virtual", {})
    final = result.pop("effect_final", {})
    if owner in row.get("effect_shadowed", ()):
        if access or virtual:
            row["review"].append(f"{owner}: versioned shadow of a helper-effect class")
        return
    if result.pop("effect_truncated", False) and not row.get("_effect_truncated"):
        row["review"].append("truncated release helper-effect graph")
        row["_effect_truncated"] = True
    if not access and not virtual:
        return
    if row.get("_effect_truncated"):
        return
    by_method = {method["method"]: method.get("annotations", []) for method in result["methods"]}
    graph = row.setdefault("_effect_access", {})
    final_methods = row.setdefault("_effect_final", {})
    for method in sorted(access.keys() | virtual.keys()):
        refs, candidates = access.get(method, []), virtual.get(method, [])
        if (not symbol(method) or len(refs) + len(candidates) > 64
                or not all(map(symbol, (*refs, *candidates)))):
            # Incomplete nodes never provide a helper path.
            continue
        exact = sorted({ref for ref in refs if ref in BODY_EFFECTS
                        or ref.partition(".")[0] in row["owners"]})
        local_virtual = sorted({ref for ref in candidates if ref.partition(".")[0] in row["owners"]})
        count = len(exact) + len(local_virtual)
        if not count:
            continue
        if len(graph) >= MAX_EFFECT_NODES or row.get("_effect_edges", 0) + count > MAX_EFFECT_EDGES:
            if not row.get("_effect_truncated"):
                row["review"].append("truncated release helper-effect graph")
                row["_effect_truncated"] = True
            break
        site = owner + "." + method
        graph[site] = dict(
            refs=exact, virtual_refs=local_virtual, owner=owner,
            client_only=client_only(owner, annotations + by_method.get(method, []), row["sides"]),
        )
        if final.get(method) in {"final_class", "final_method"}:
            final_methods[site] = final[method]
        row["_effect_edges"] = row.get("_effect_edges", 0) + count


def record(row, path, result):
    if result.get("review"):
        row["review"].append(f"{path}: unsupported class or annotation")
        return
    owner = result["owner"]
    if not symbol(owner) or owner + ".class" != path:
        row["review"].append(f"{path}: invalid class name")
        return
    for method, refs in result.pop("access", {}).items():
        if symbol(method):
            row.setdefault("_access", {})[owner + "." + method] = refs
    for method, refs in result.pop("links", {}).items():
        if row["edges"] >= MAX_LINKS:
            if row["edges"] == MAX_LINKS:
                row["review"].append("truncated release dependency graph")
                row["edges"] += 1
            break
        key = owner + "." + method
        if len(refs) > 128:
            row["review"].append(f"{key}: truncated dependency list")
        # The comparison is limited to one archive. External calls stay in the hook evidence.
        local = [r for r in refs if r.lstrip("<>").partition(".")[0] in row["owners"]]
        if local:
            row["links"][key] = local
            row["edges"] = min(MAX_LINKS, row["edges"] + len(local))
    annotations = result["annotations"]
    module = next((a for a in annotations if a["@"] == ZETA_MODULE), None)
    if module:
        row["modules"][owner] = module
    if result.get("config"):
        row["config"][owner] = result["config"]
    record_effect_access(row, owner, annotations, result)
    mixin = next((a for a in annotations if a["@"] == MIXIN + "Mixin;"), None)
    # Do not expand a class-level annotation across arbitrarily many methods.
    if mixin and len(json.dumps(mixin)) * len(result["methods"]) > 2 << 20:
        row["review"].append(f"{owner}: oversized mixin declaration")
        return
    seen = False
    for method in result["methods"]:
        signature = method["method"]
        if not symbol(signature):
            row["review"].append(f"{owner}: invalid method name or signature")
            continue
        active = method.get("annotations", [])
        client = client_only(owner, annotations + active, row["sides"])
        site = {"owner": owner, "method": signature, "client_only": client}
        common = site.copy()
        if ray := item_ray(method):
            common["item_ray"] = ray
        calls = method.get("calls", [])
        if calls:
            common["calls"] = calls[:128]
            if len(calls) > 128:
                common["truncated_calls"] = True
        if len(active) > 64 or len(active) * len(json.dumps(common)) > 2 << 20:
            row["review"].append(f"{owner}.{signature}: excessive annotations or calls")
            continue
        if targets := method.get("overrides"):
            row["hooks"].append(dict(common, kind="override", targets=targets, evidence="direct_supertype"))
        for annotation in active:
            kind = simple(annotation)
            phase = ZETA_EVENTS.get(annotation["@"])
            if phase or (kind == "SubscribeEvent" and annotation["@"].startswith(("Lnet/neoforged/", "Lnet/minecraftforge/"))):
                target = event_type(signature)
                if not target:
                    row["review"].append(f"{owner}.{signature}: unknown event parameter")
                hook = dict(common, kind="subscriber", targets=[target] if target else [],
                            annotation=annotation, client_only=client or client_target(target))
                if phase:
                    hook["phase"] = phase
                row["hooks"].append(hook)
            elif mixin and kind in INJECTORS and annotation["@"].startswith((MIXIN, EXTRAS)):
                seen = True
                targets, owners = mixin_targets(mixin, signature, annotation)
                if not targets:
                    row["review"].append(f"{owner}.{signature}: unresolved {kind} selector")
                row["hooks"].append(dict(common, kind="mixin", operation=kind, targets=targets,
                                         target_classes=owners, annotation=annotation, mixin=mixin,
                                         client_only=client or bool(owners) and all(map(client_target, owners))))
            elif annotation["@"].startswith((MIXIN + "injection/", EXTRAS + "injector/")):
                row["review"].append(f"{owner}.{signature}: unsupported {kind}")
        proven_static = {tuple(item) for item in method.get("listener_effects", [])}
        for call, event, handle in method.get("listeners", []):
            fabric = call.startswith("net/fabricmc/fabric/api/event/Event.")
            target = event if fabric else class_id(event)
            if not symbol(target) or target in {"java/lang/Object", "net/neoforged/bus/api/Event",
                                               "net/minecraftforge/eventbus/api/Event"}:
                target = ""
                row["review"].append(f"{owner}.{signature}: unresolved listener")
            evidence = "static_event_field" if fabric else "lambda_parameter"
            row["hooks"].append(dict(site, kind="listener", targets=[target] if target else [],
                                     call=call, callback_hint=handle, evidence=evidence if target else None,
                                     client_only=client or client_target(target)))
            if target and (call, event, handle) in proven_static:
                callback = static_callback_ref(handle)
                if callback and callback.partition(".")[0] in row["owners"]:
                    key = owner + "." + signature
                    group = row.setdefault("_listener_effect_access", {}).setdefault(key, [])
                    if len(group) < 32 and row.get("_listener_effect_count", 0) < MAX_EFFECT_NODES:
                        group.append(dict(target=target, callback=callback, hint=handle,
                                          client_only=client or client_target(target)))
                        row["_listener_effect_count"] = row.get("_listener_effect_count", 0) + 1
                    else:
                        if not row.get("_effect_truncated"):
                            row["review"].append("truncated release helper-effect graph")
                        row["_effect_truncated"] = True
        for call, count in method.get("registrations", {}).items():
            if symbol(call):
                row["registrations"].append(dict(site, call=call, count=count))
            else:
                row["review"].append(f"{owner}.{signature}: invalid registration call")
    if mixin and not seen:
        row["review"].append(f"{owner}: no recognized mixin method")


class _RowVisitor:
    __slots__ = ("batch", "row")

    def __init__(self, batch, row):
        self.batch = batch
        self.row = row

    def wants_release_member(self, kind, name):
        return kind in {"class", "mixin"}

    def __call__(self, kind, name, raw):
        self.batch.visit(self.row, kind, name, raw)


class Batch:
    def __init__(self, trace=False, overrides=()):
        self.trace = trace
        self.overrides = overrides
        self.markers = MARKERS + EFFECT_MARKERS + tuple(sorted({target.partition(".")[0].encode() for target in overrides}))
        self._mc_markers = tuple(m for m in self.markers if b"net/minecraft/" in m)
        self._other_markers = tuple(m for m in self.markers if b"net/minecraft/" not in m)
        self.frames = bytearray()
        self.pending = []

    def visit(self, row, kind, name, raw):
        if kind == "mixin":
            config(row, name, raw)
        if kind != "class":
            return
        if not self.trace:
            if not (any(src in raw for src in self._other_markers)
                    or (b"net/minecraft/" in raw and any(src in raw for src in self._mc_markers))):
                return
        if name.startswith("META-INF/"):
            row["review"].append(f"{name}: versioned or embedded class")
            return
        # A traced class can expand into many descriptors in the reader's bounded output.
        if len(self.frames) + 4 + len(raw) > (MAX_FRAMES // 8 if self.trace else MAX_FRAMES):
            self.finish()
        self.frames.extend(struct.pack(">I", len(raw)))
        self.frames.extend(raw)
        self.pending.append((row, name))

    def merge(self, other):
        if not other.pending:
            return
        limit = MAX_FRAMES // 8 if self.trace else MAX_FRAMES
        if self.pending and len(self.frames) + len(other.frames) > limit:
            self.finish()
        self.frames.extend(other.frames)
        self.pending.extend(other.pending)
        other.frames.clear()
        other.pending.clear()

    def finish(self):
        if not self.pending:
            return
        lines = read_classes("ReadPortHooks", self.frames, *SPEC_SCALARS, *self.overrides,
                             "helper-effects", *(f"effect:{ref}" for ref in sorted(BODY_EFFECTS)),
                             *(["trace"] if self.trace else []))
        for (row, name), line in zip(self.pending, lines, strict=True):
            row["raw"].append((name, json.loads(line)))
        self.pending.clear()
        self.frames.clear()


def aliases():
    catalog, _ = decode(MANIFEST.read_bytes(), MANIFEST)
    mapping = {}
    for group in catalog:
        for target in group["targets"]:
            if target in mapping:
                raise ValueError(f"duplicate Java target {target}")
            mapping[target] = group
    return mapping


def scan(entries, trace=(), *, draft_settings=False, include_members=False):
    with reuse_registration_process():
        return _scan_inner(entries, trace=trace, draft_settings=draft_settings, include_members=include_members)


def _scan_inner(entries, trace=(), *, draft_settings=False, include_members=False):
    contracts = sorted(target for target, group in aliases().items() if group.get("kind") == "override")
    batches = Batch(False, contracts), Batch(True, contracts)
    rows = []
    seen = set()
    for index, entry in enumerate(entries):
        batch = batches[index in trace]
        port = os.path.normpath(entry["port"].replace("\\", "/")).replace("\\", "/")
        row = dict(entry, port=port, sides=defaultdict(set), hooks=[], registrations=[], review=[], raw=[],
                   modules={}, config={}, links={}, edges=0)
        visit = _RowVisitor(batch, row)
        if draft_settings and not (Path(port) / "settings-rules.json").exists():
            import port_settings
            release, row["settings"] = port_settings.survey(entry["jar"], visit)
        else:
            release = Release.visit_members(entry["jar"], visit)
        if (port, release.sha256) in seen:
            raise ValueError(f"duplicate release for {entry['port']}")
        seen.add((port, release.sha256))
        row["sha256"] = release.sha256
        if include_members:
            row["members"] = release.hashes
        row["owners"] = {name.removesuffix(".class") for kind, name in release.hashes if kind == "class"}
        row["classes"] = len(row["owners"])
        # A version-specific class can invalidate a base final declaration.
        # Do not derive exact helper paths through that owner from this archive.
        row["effect_shadowed"] = {name.split("/", 3)[-1] for name in row["owners"]
                                  if name.startswith("META-INF/versions/") and name.count("/") >= 3}
        row["nested"] = sorted(name for kind, name in release.hashes if kind == "nested")
        row["loaders"] = sorted({LOADERS[name] for _, name in release.hashes if name in LOADERS})
        rows.append(row)
    for batch in batches:
        batch.finish()
    return _finalize_rows(rows)


def _init_row(entry):
    port = os.path.normpath(entry["port"].replace("\\", "/")).replace("\\", "/")
    return dict(entry, port=port, sides=defaultdict(set), hooks=[], registrations=[], review=[], raw=[],
                modules={}, config={}, links={}, edges=0)


def _populate_row_metadata(row, release, *, include_members=False):
    row["sha256"] = release.sha256
    if include_members:
        row["members"] = release.hashes
    row["owners"] = {name.removesuffix(".class") for kind, name in release.hashes if kind == "class"}
    row["classes"] = len(row["owners"])
    row["effect_shadowed"] = {name.split("/", 3)[-1] for name in row["owners"]
                              if name.startswith("META-INF/versions/") and name.count("/") >= 3}
    row["nested"] = sorted(name for kind, name in release.hashes if kind == "nested")
    row["loaders"] = sorted({LOADERS[name] for _, name in release.hashes if name in LOADERS})


def _finalize_rows(rows):
    for row in rows:
        for path, result in sorted(row.pop("raw")):
            record(row, path, result)
        del row["sides"], row["owners"], row["edges"], row["effect_shadowed"]
    return rows


def group_rows(groups, field):
    ranked = []
    for name, ports in groups.items():
        counts = {port: len(methods) for port, methods in sorted(ports.items())}
        ranked.append({field: name, "ports": counts, "methods": sum(counts.values())})
    return sorted(ranked, key=lambda group: (-len(group["ports"]), -group["methods"], group[field]))


def rank(rows):
    mapping = aliases()
    targets = defaultdict(lambda: defaultdict(set))
    candidates = defaultdict(lambda: defaultdict(set))
    shapes = defaultdict(lambda: defaultdict(set))
    matched = defaultdict(set)
    reviewed = defaultdict(lambda: defaultdict(set))
    counts = Counter(mixin=0, listener=0, subscriber=0, client_only=0, unresolved=0)
    load = defaultdict(lambda: defaultdict(set))
    for row in rows:
        port = row["port"]
        for hook in row["hooks"]:
            counts[hook["kind"]] += 1
            if "phase" in hook:
                counts[hook["phase"]] += 1
            if hook["client_only"]:
                counts["client_only"] += 1
                continue
            if not hook["targets"]:
                counts["unresolved"] += 1
                continue
            site = (hook["owner"], hook["method"])
            native = row.get("triage", {}).get(port_actions.key(hook), {}).get("native_operation")
            kind = hook["kind"] if hook["kind"] in ("mixin", "override") else "event"
            for target in hook["targets"]:
                if client_target(target):
                    continue
                if hook.get("phase") == "load":
                    load[target][port].add(site)
                    continue
                targets[kind, target][port].add(site)
                if native:
                    reviewed[native][port].add(site)
                elif group := mapping.get(target):
                    candidate = group["candidate"]
                    if operation := ray_operation(row, port_actions.key(hook)):
                        candidate = operation
                    matched[candidate].add(target)
                    candidates[candidate][port].add(site)
        for call in row["registrations"]:
            if not call["client_only"]:
                shapes[call["call"]][port].add((call["owner"], call["method"]))
    members = group_rows(targets, "target")
    for member in members:
        member["kind"], member["target"] = member["target"]
        member["candidate"] = mapping.get(member["target"], {}).get("candidate")
    capabilities = group_rows(candidates, "candidate")
    for capability in capabilities:
        capability["targets"] = sorted(matched[capability["candidate"]])
        capability["review"] = mapping[capability["targets"][0]]["review"]
    counts.update(releases=len(rows), ports=len({r["port"] for r in rows}),
                  review=sum(len(r["review"]) for r in rows), nested=sum(len(r["nested"]) for r in rows))
    return {"totals": dict(counts), "targets": members, "candidates": capabilities,
            "reviewed_operations": group_rows(reviewed, "native_operation"),
            "load_targets": group_rows(load, "target"),
            "unmapped": [m for m in members if not m["candidate"]],
            "registration_shapes": group_rows(shapes, "call")}


def declarations(release):
    # Compare declarations, not method bodies. --methods handles implementation changes.
    return Counter(json.dumps({k: v for k, v in hook.items() if k not in {"calls", "truncated_calls", "item_ray"}},
                              sort_keys=True) for hook in release["hooks"])


def activity(row, hook):
    """Describe the declaration default, never infer that an event actually fired."""
    if hook.get("client_only"):
        return "client_only"
    if hook.get("phase") == "load":
        # Zeta gates play-bus subscriptions separately from loading.
        return "load"
    module = row.get("modules", {}).get(hook["owner"])
    return module_default(module) if hook.get("phase") == "play" else "unknown"


def module_default(module):
    if not module:
        return "unknown"
    enabled = module.get("enabledByDefault", True)
    if type(enabled) is not bool or type(module.get("clientReplacement", False)) is not bool:
        return "ambiguous"
    if module.get("clientReplacement"):
        return "client_only"
    if not enabled:
        return "disabled"
    return "conditional" if module.get("antiOverlap") else "default_on"


def scenario_names(row):
    """Index local test names, never paths supplied by the release. Hints are not bindings."""
    tests = port_actions.TESTS
    if row.get("port") is None:
        return {}
    port = Path(row["port"]).absolute()
    if port.parent != tests.parent / "mods" or not port.is_dir() or port.is_symlink():
        return {}
    directory = safe_path(tests / "scenarios", directory=True)
    names = defaultdict(list)
    prefix = port.name + "-"
    for path in sorted(directory.glob("*.txt")):
        name = path.stem.removeprefix("w1-")
        if not name.startswith(prefix) or not port_actions.SCENARIO.fullmatch(path.stem):
            continue
        if not path.is_symlink() and path.is_file():
            # Require two complete, ordered words after the port prefix. Never
            # match a generic handler such as ServerEvents.onLivingDamage.
            words = name[len(prefix):].split("-")
            if len(words) > 1:
                names[tuple(words[:2])].append((words, path.stem))
    return names


def scenario_hints(hook, names):
    """Suggest same-port names for an owning class, not evidence of target or check execution."""
    owner = hook["owner"].rsplit("/", 1)[-1]
    if not re.fullmatch(r"[A-Z][A-Za-z0-9]{2,127}", owner):
        return []
    stem = re.sub(r"(?:(?:Hurt|Interact|Use|Tick|Attack|Damage|Spawn|Death)?Event|Module|Mixin|Entity|Block)$", "", owner)
    stem = re.sub(r"^(?:Entity|Block|Item)(?=[A-Z])", "", stem)
    words = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "-", stem).lower().split("-")
    if len(words) < 2:
        return []
    return [name for tokens, name in names.get(tuple(words[:2]), ()) if tokens[:len(words)] == words][:5]


def triage(row, mapping):
    """One row per exact JVM site. Keep registration, SDK and local test evidence independent."""
    names = None
    sites = defaultdict(list)
    for hook in row["hooks"]:
        sites[port_actions.key(hook)].append(hook)
    result = {}
    for key, hooks in sorted(sites.items()):
        modes = {activity(row, hook) for hook in hooks}
        targets = {t for hook in hooks for t in hook["targets"] if not client_target(t)}
        operations = sorted({mapping[t]["candidate"] for t in targets if t in mapping})
        action = row.get("actions", {}).get(key)
        evidence = "unobserved"
        if action:
            evidence = "linked" if action.get("scenarios") else "review_only"
            if any(reason.startswith(key + ":") for reason in row.get("stale", ())):
                evidence = "stale"
        entry = dict(activity=next(iter(modes)) if len(modes) == 1 else "ambiguous",
                     evidence=evidence, operations=operations,
                     kinds=sorted({hook.get("kind", "unknown") for hook in hooks}),
                     targets=sorted({t for hook in hooks for t in hook["targets"]}))
        if any(not hook["targets"] for hook in hooks) or len(operations) != 1 or targets - mapping.keys():
            entry["sdk_review"] = "ambiguous" if operations else "unmapped"
        if (entry["activity"] not in {"client_only", "disabled", "ambiguous", "load"}
                and not any(hook.get("truncated_calls") for hook in hooks)):
            effects = sorted({BODY_EFFECTS[call] for hook in hooks
                              for call in hook.get("calls", ()) if call in BODY_EFFECTS})
            if effects:
                entry["effect_candidates"] = effects
        if category := row.get("modules", {}).get(hooks[0]["owner"], {}).get("category"):
            entry["category"] = category
        module = row.get("modules", {}).get(hooks[0]["owner"], {})
        if flags := {k: module[k] for k in ("enabledByDefault", "clientReplacement", "antiOverlap") if k in module}:
            entry["module"] = flags
        if action and evidence != "stale":
            # bind() validates the paths and resolves unique checklist labels.
            # Do not pass through an unresolved label pair or stale check.
            if isinstance(gap := action.get("mechanic"), dict):
                entry["mechanic"] = gap
            for field in ("rust", "scenarios", "client", "native_operation"):
                if action.get(field):
                    entry[field] = action[field]
        elif (evidence == "unobserved" and "sdk_review" not in entry
              and entry["activity"] in {"default_on", "unknown"}):
            if names is None:
                names = scenario_names(row)
            if hints := scenario_hints(hooks[0], names):
                entry["name_only_scenarios"] = hints
        result[key] = entry
    return result



GROUND_MODULE = "src/release_ground_routes.rs"
GROUND_ENTITY = "net/minecraft/world/entity/item/ItemEntity"
GROUND_STACK = "net/minecraft/world/item/ItemStack"
GROUND_ITEM = "net/minecraft/world/item/Item"
GROUND_FORGE = "net/minecraftforge/registries/RegistryObject"


def ground_item_reads(body):
    # The original must read the same ItemEntity's stack and compare the exact item holder.
    result = set()
    for i in range(1, len(body) - 4):
        get, holder, read, cast, is_item = body[i:i + 5]
        if (body[i - 1][0] == "LOAD" and len(holder) == 4
                and get in (("INVOKEVIRTUAL", GROUND_ENTITY, n, f"()L{GROUND_STACK};")
                            for n in ("m_32055_", "getItem"))
                and holder[0] == "GETSTATIC" and holder[3] == f"L{GROUND_FORGE};"
                and read == ("INVOKEVIRTUAL", GROUND_FORGE, "get", "()Ljava/lang/Object;")
                and cast == ("CHECKCAST", GROUND_ITEM)
                and is_item in (("INVOKEVIRTUAL", GROUND_STACK, n, f"(L{GROUND_ITEM};)Z")
                                for n in ("m_150930_", "is"))):
            result.add(holder[1:])
    return result


def ground_registry_items(tables, owner, namespace):
    from port_items import FORGE, NEO, registries
    holders = registries(tables, "ITEM")
    body = tables.get((owner, "<clinit>", "()V"), [])
    registered = {}
    names = set()
    for i in range(4, len(body)):
        ref, name, handle, call, put = body[i - 4:i + 1]
        if (ref[0] != "GETSTATIC" or holders.get(ref[1:]) != namespace
                or name[0] != "STRING" or not re.fullmatch(r"[a-z0-9_./-]+", name[1])
                or call[:3] not in (("INVOKEVIRTUAL", FORGE, "register"),
                                    ("INVOKEVIRTUAL", NEO + "$Items", "registerItem"))
                or len(handle) != 7 or handle[0] != "LAMBDA" or handle[3:5] != ("STATIC", owner)
                or len(put) != 4 or put[:2] != ("PUTSTATIC", owner) or body.count(put) != 1):
            continue
        item = f"{namespace}:{name[1]}"
        if item in names:
            raise ValueError(f"{owner}: duplicate item ground registration {item}")
        names.add(item)
        registered[put[1:]] = (item, handle[4:])
    return registered


def ground_zeta(tables, block, item, handler):
    zeta_block = "org/violetmoon/zeta/block/ZetaBlock"
    zeta_item = "org/violetmoon/zeta/item/ZetaBlockItem"
    zeta_module = "Lorg/violetmoon/zeta/module/ZetaModule;"
    block_ref = "Lnet/minecraft/world/level/block/Block;"
    props = "Lnet/minecraft/world/item/Item$Properties;"
    operands = f"({block_ref}{props})"
    hook = f"(L{GROUND_STACK};L{GROUND_ENTITY};)Z"
    ctor = tables.get((block, "<init>", f"({zeta_module})V"), [])
    provided = tables.get((block, "provideItemBlock", operands + "Lnet/minecraft/world/item/BlockItem;"), [])
    update = tables.get((item, "onEntityItemUpdateZeta", hook), [])
    own_use = ("INVOKEVIRTUAL", item, handler, f"(L{GROUND_STACK};)V")
    parent = ("INVOKESPECIAL", zeta_block, "<init>",
              f"(Ljava/lang/String;{zeta_module}Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V")
    chain = ctor[4:ctor.index(parent)] if ctor.count(parent) == 1 else []
    if (len(ctor) < 7 or ctor[:2] != [("INSTANCE",), ("LOAD", "0")] or ctor[2][0] != "STRING"
            or ctor[3] != ("LOAD", "1") or not chain
            or any(op[0] in {"STORE", "LOAD", "?", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW"}
                   or op[0].endswith("RETURN") or op[0].startswith(("IF", "GOTO", "JSR", "RET"))
                   for op in chain)
            or (block, "<type>", zeta_block) not in tables or (item, "<type>", zeta_item) not in tables
            or (item, handler, f"(L{GROUND_STACK};)V") not in tables
            or provided != [("INSTANCE",), ("NEW", item), ("DUP",), ("LOAD", "1"), ("LOAD", "2"),
                            ("INVOKESPECIAL", item, "<init>", operands + "V"), ("ARETURN",)]
            or update != [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), own_use,
                          ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
                          ("INVOKESPECIAL", zeta_item, "onEntityItemUpdateZeta", hook), ("IRETURN",)]):
        raise ValueError(f"{block}: review Zeta dropped-item allocation or callback")
    return ctor[2][1]


def ground_custom_items(tables, item, drop, gate, allocator, registered):
    level = "Lnet/minecraft/world/level/Level;"
    entity = "Lnet/minecraft/world/entity/Entity;"
    stack = f"L{GROUND_STACK};"
    gate_call = ("INVOKEVIRTUAL", item, gate, f"({level}{stack})Z")
    create = ("INVOKEVIRTUAL", item, allocator, f"({level}L{GROUND_ENTITY};{stack})L{drop};")
    body = tables.get((item, "createEntity", f"({level}{entity}{stack}){entity}"), [])
    dropped = (drop, "<type>", GROUND_ENTITY) in tables
    if (tables.get((item, "hasCustomEntity", f"({stack})Z")) != [("INSTANCE",), ("INT", "1"), ("IRETURN",)]
            or len(body) < 16 or body[-14:] != [
                ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "3"), gate_call, ("IFEQ", str(len(body) - 3)),
                ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("CHECKCAST", GROUND_ENTITY),
                ("LOAD", "3"), create, ("GOTO", str(len(body) - 2)), ("ACONST_NULL",), ("ARETURN",)]
            or not dropped or (item, allocator, create[-1]) not in tables or (drop, "tick", "()V") not in tables):
        raise ValueError(f"{item}: review the conditional custom ItemEntity factory")
    selected = []
    for name, site in registered.values():
        if not site[-1].endswith(f")L{item};"):
            continue
        code = tables.get(site, [])
        if (len(code) < 6 or code[:3] != [("STATIC",), ("NEW", item), ("DUP",)]
                or code[-2][:3] != ("INVOKESPECIAL", item, "<init>") or code[-1] != ("ARETURN",)
                or any(op[0].startswith(("IF", "GOTO", "JSR", "TABLESWITCH", "LOOKUPSWITCH"))
                       or op[0].endswith("RETURN") for op in code[1:-1])):
            raise ValueError(f"{name}: ambiguous custom dropped-item allocation")
        selected.append(name)
    return selected


def reviewed_gameplay_archive(jar, source):
    if (not isinstance(source, dict) or source.keys() != {"file", "sha256"}
            or not isinstance(source["file"], str) or not re.fullmatch(r"[a-zA-Z0-9_+.-]{1,126}\.jar", source["file"])
            or not isinstance(source["sha256"], str) or not re.fullmatch(r"[a-f0-9]{64}", source["sha256"])):
        raise ValueError("invalid separate gameplay archive")
    return safe_path(Path(jar).with_name(source["file"])), source["sha256"]


def ground_routes(jar, policy, *, expected=None):
    import zipfile
    from port_factory_receivers import ClassIndex, OWNER
    routes = {}
    if (not isinstance(policy, dict) or policy.keys() - {"namespace", "groups", "archive"}
            or not {"namespace", "groups"}.issubset(policy)
            or not isinstance(policy["namespace"], str) or not re.fullmatch(r"[a-z0-9_.-]+", policy["namespace"])
            or not isinstance(policy["groups"], dict) or not 1 <= len(policy["groups"]) <= 32):
        raise ValueError("expected a namespace and reviewed ground-item groups")
    ns = policy["namespace"]
    if "archive" in policy:
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    release = Release.members(jar)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during ground-item analysis")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        methods = index.tables["--tables"]
        for key, spec in sorted(policy["groups"].items()):
            if (not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,60}", key)
                    or not isinstance(spec, dict) or not all(isinstance(v, str) and v for v in spec.values())):
                raise ValueError("invalid ground-item group")
            class_roles = ("source", "block", "item", "drop", "registry")
            owners = [spec[role] for role in class_roles if role in spec]
            if any(not OWNER.fullmatch(owner) for owner in owners):
                raise ValueError("invalid ground-item owner")
            index.add(owners)
            if spec.keys() == {"block", "item", "handler"}:
                found = [f"{ns}:{ground_zeta(methods, spec['block'], spec['item'], spec['handler'])}"]
            elif spec.keys() == {"source", "method", "registry", "field"}:
                targets = {h for (c, m, _), body in methods.items() if (c, m) == (spec["source"], spec["method"])
                           for h in ground_item_reads(body) if h[:2] == (spec["registry"], spec["field"])}
                known = ground_registry_items(methods, spec["registry"], ns)
                found = [known[h][0] for h in targets if h in known]
            elif spec.keys() == {"item", "drop", "registry", "gate", "allocator"}:
                known = ground_registry_items(methods, spec["registry"], ns)
                found = ground_custom_items(methods, spec["item"], spec["drop"], spec["gate"], spec["allocator"], known)
            else:
                raise ValueError(f"{key}: unknown ground-item registration shape")
            if (not 1 <= len(found) <= 64 or len(found) != len(set(found))
                    or any(not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", name) for name in found)):
                raise ValueError(f"{key}: missing or ambiguous target items")
            if any(name in prior for prior in routes.values() for name in found):
                raise ValueError(f"{key}: duplicate ground-item dispatch")
            routes[key] = sorted(found)
    return routes


def ground_module(routes):
    lines = [
        "// Generated by scripts/port_hooks.py from reviewed released item hooks.",
        "use moddedmc_api::{RegistrationError, Registry, stacks::{GroundEntities, GroundItemTick}};",
        "",
        "fn register(",
        "    ground: GroundEntities,",
        "    registry: &mut Registry<'_>,",
        "    max_y_exclusive: f64,",
        "    tick: fn(GroundItemTick<'_>),",
        "    items: &[&str],",
        ") -> Result<(), RegistrationError> {",
        "    for &id in items {",
        "        ground.on_item_tick(registry, id, max_y_exclusive, tick)?;",
        "    }",
        "    Ok(())",
        "}",
    ]
    for group, ids in sorted(routes.items()):
        name = group.upper() + "_ITEMS"
        entries = ", ".join(json.dumps(i) for i in sorted(ids))
        lines.append("")
        if len(entries) < 45:
            lines.append(f"pub(crate) const {name}: &[&str] = &[{entries}];")
        else:
            lines.append(f"pub(crate) const {name}: &[&str] = &[")
            lines.extend(f"    {json.dumps(i)}," for i in sorted(ids))
            lines.append("];")
        lines.extend([
            f"pub(crate) fn {group}(",
            "    ground: GroundEntities,",
            "    registry: &mut Registry<'_>,",
            "    max_y_exclusive: f64,",
            "    tick: fn(GroundItemTick<'_>),",
            ") -> Result<(), RegistrationError> {",
            "    register(",
            "        ground,",
            "        registry,",
            "        max_y_exclusive,",
            "        tick,",
            f"        {name},",
            "    )",
            "}",
        ])
    lines[1:2] = ["use moddedmc_api::{", "    RegistrationError, Registry,",
                  "    stacks::{GroundEntities, GroundItemTick},", "};"]
    return ("\n".join(lines) + "\n").encode()


OFFER_MODULE = "src/release_admission.rs"
ITEM_STACK = "net/minecraft/world/item/ItemStack"
STACK_TYPE = f"L{ITEM_STACK};"
HANDLER_HELPER = "net/neoforged/neoforge/items/ItemHandlerHelper"
INSERT_STACKED = ("INVOKESTATIC", HANDLER_HELPER, "insertItemStacked",
                  f"(Lnet/neoforged/neoforge/items/IItemHandler;{STACK_TYPE}Z){STACK_TYPE}")
STACK_COUNT = ("INVOKEVIRTUAL", ITEM_STACK, "getCount", "()I")
STACK_EMPTY = ("INVOKEVIRTUAL", ITEM_STACK, "isEmpty", "()Z")
TRANSACTION = "net/neoforged/neoforge/transfer/transaction/Transaction"
TX_TYPE = f"L{TRANSACTION}Context;"
ITEM_RESOURCE = "net/neoforged/neoforge/transfer/item/ItemResource"
RESOURCE_TYPE = f"L{ITEM_RESOURCE};"
RESOURCE = "Lnet/neoforged/neoforge/transfer/resource/Resource;"


def direct_remainder(code, desc):
    """A legacy handler returns the complete caller-selected stack remainder."""
    return (desc == f"({STACK_TYPE}Z){STACK_TYPE}" and 6 <= len(code) <= 128
            and code[0] == ("INSTANCE",) and code.count(INSERT_STACKED) == 1
            and all(i > 0 and code[i - 1] == ("LOAD", "1") for i, op in enumerate(code[:-1])
                    if op == ("ARETURN",))
            and code[-5][0] == "LOAD"
            and code[-4:] == [("LOAD", "1"), ("LOAD", "2"), INSERT_STACKED, ("ARETURN",)])


def routed_remainder(code, owner, desc):
    """Separate positive progress from empty and forward the refused stack."""
    argument = re.fullmatch(r"\((L[\w/$]+;)\)V", desc)
    if not argument or len(code) > 384 or code[:1] != [("INSTANCE",)]:
        return False
    calls = [idx for idx, op in enumerate(code)
             if op[:3] == ("INVOKESTATIC", "org/violetmoon/zeta/util/MiscUtil", "putIntoInv")
             and len(op) == 4 and op[3].startswith("(" + STACK_TYPE) and op[3].endswith(")" + STACK_TYPE)]
    if not calls:
        return False
    for idx in calls:
        body = code[idx:idx + 17]
        if len(body) != 17:
            return False
        put, save, _, _, _, field, _, _, _, flag, *_, effect = body
        target = str(idx + 16)  # Table jump operands exclude the INSTANCE marker.
        loaded = ("LOAD", save[1]) if len(save) == 2 and save[0] == "STORE" else ()
        if (not loaded or code[idx - 2:idx] != [("INT", "0"), ("INT", "0")]
                or flag[0] != "STORE" or field[:2] != ("GETFIELD", argument[1][1:-1])
                or len(field) != 4 or field[3] != STACK_TYPE
                or effect[:2] != ("INVOKEVIRTUAL", owner) or len(effect) != 4
                or effect[3] != f"({argument[1]}{STACK_TYPE})V"
                or body != [
                    put, save, loaded, STACK_COUNT, ("LOAD", "1"), field, STACK_COUNT,
                    ("IF_ICMPEQ", target), ("INT", "1"), flag,
                    loaded, STACK_EMPTY, ("IFNE", target), ("LOAD", "0"), ("LOAD", "1"), loaded, effect,
                ]):
            return False
    return True


def counted_credit(code):
    """Use the real accepted count for source debit and reporting in the same transaction."""
    if len(code) > 96 or code[:1] != [("INSTANCE",)]:
        return False
    offers = [n for n, op in enumerate(code) if len(op) == 4
              and op[0] in {"INVOKEVIRTUAL", "INVOKEINTERFACE"} and op[2:] == (
                  "insert", f"({RESOURCE_TYPE}I{TX_TYPE})I")]
    debits = [n for n, op in enumerate(code) if len(op) == 4
              and op[0] in {"INVOKEVIRTUAL", "INVOKEINTERFACE"} and op[2:] == (
                  "extract", f"(I{RESOURCE}I{TX_TYPE})I")]
    if len(offers) != 1 or len(debits) != 1:
        return False
    at, = offers
    debit, = debits
    stored = code[at + 1:at + 2]
    if at < 5 or not stored or len(stored[0]) != 2 or stored[0][0] != "STORE" or debit <= at + 6:
        return False
    item, amount, unbox, tx = code[at - 4:at]
    accepted = ("LOAD", stored[0][1])
    protected = {("STORE", op[1]) for op in (item, tx, accepted) if len(op) == 2}
    return (all(load[0] == "LOAD" for load in (item, amount, tx)) and len({item, amount, tx, accepted}) == 4
            and unbox == ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I")
            and code[at + 2:at + 4] == [accepted, ("IFLE", str(len(code) - 2))]
            and code[debit - 3:debit] == [item, accepted, tx]
            and not any(op in protected for op in code[at + 2:])
            and code[debit + 3:debit + 6] == [item, accepted, (
                "INVOKEVIRTUAL", ITEM_RESOURCE, "toStack", f"(I){STACK_TYPE}")]
            and code[-1] == ("RETURN",))


def whole_quoted_offer(code):
    """A short source or a nonempty simulated remainder refuses the real debit."""
    calls = [i for i, op in enumerate(code) if op == INSERT_STACKED]
    if len(calls) != 2:
        return False
    simulate, settle = calls
    if simulate < 20 or settle != simulate + 18 or len(code) <= settle + 1:
        return False
    start = simulate - 4
    target, offered, copy, flag = code[start:simulate]
    if (target[0] != "LOAD" or offered[0] != "LOAD"
            or copy != ("INVOKEVIRTUAL", ITEM_STACK, "copy", f"(){STACK_TYPE}") or flag != ("INT", "1")):
        return False
    save = code[simulate + 1]
    debit = settle - 10
    if (len(save) != 2 or save[0] != "STORE"
            or code[simulate + 2:simulate + 5] != [
                ("LOAD", save[1]), STACK_EMPTY, ("IFNE", str(debit - 1))]
            or code[simulate + 5] != ("INT", "0") or code[simulate + 6][0] != "STORE"
            or code[simulate + 7][0] != "GOTO"):
        return False
    network, match, sample, count, execute, request, paid, destination, reopened, write = code[debit:settle]
    quote = start - 10
    if (any(load[0] != "LOAD" for load in (network, match, sample, offered)) or count != STACK_COUNT
            or execute != ("INT", "0") or write != ("INT", "0")
            or len(request) != 4 or request[0] != "INVOKEINTERFACE"
            or not request[3].endswith(f"IZ){STACK_TYPE}")
            or len(paid) != 2 or paid[0] != "STORE" or reopened != ("LOAD", paid[1])
            or destination != target or code[settle + 1] != ("POP",)):
        return False
    return (code[quote - 5:quote + 6] == [
                network, match, sample, STACK_COUNT, ("INT", "1"), request,
                ("STORE", offered[1]), offered, STACK_COUNT, sample, STACK_COUNT]
            and code[quote + 6:quote + 10] == [
                ("IF_ICMPGE", str(start - 1)), ("INT", "0"),
                code[simulate + 6], code[simulate + 7]])


def release_admission(jar, policy, *, expected=None):
    """Generate shared SDK offer modes only for unambiguous active release paths."""
    import zipfile
    from port_factory_receivers import ClassIndex, OWNER
    if (not isinstance(policy, dict) or not {"offers"} <= policy.keys() <= {"offers", "archive"}
            or not isinstance(policy["offers"], dict) or not 1 <= len(policy["offers"]) <= 24):
        raise ValueError("expected reviewed offer policies")
    if "archive" in policy:
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    release = Release.members(jar)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during offer analysis")
    found = {}
    with zipfile.ZipFile(jar) as archive, reuse_registration_process():
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        methods = index.tables["--tables"]
        traced = {}
        for key, spec in sorted(policy["offers"].items()):
            if (not re.fullmatch(r"[a-z][a-z0-9_]{0,31}", key)
                    or not isinstance(spec, dict) or spec.keys() != {"owner", "method", "form"}
                    or not all(isinstance(v, str) and v for v in spec.values())
                    or not OWNER.fullmatch(spec["owner"])):
                raise ValueError("invalid offer policy")
            owner, member = spec["owner"], spec["method"]
            index.add([owner])
            overloads = [(desc, code) for (cls, name, desc), code in methods.items()
                         if (cls, name) == (owner, member)]
            if len(overloads) != 1:
                raise ValueError(f"{owner}.{member}: missing or ambiguous offer method")
            desc, code = overloads[0]
            mode = "Prefix"
            match spec["form"]:
                case "whole_before_debit":
                    valid = whole_quoted_offer(code)
                    mode = "Whole"
                case "remainder":
                    valid = direct_remainder(code, desc)
                case "routed_remainder":
                    valid = routed_remainder(code, owner, desc)
                case "counted_credit":
                    if owner not in traced:
                        data = archive.read(owner + ".class")  # ClassIndex bounded and hash-checked this class.
                        if hashlib.sha256(data).hexdigest() != release.hashes["class", owner + ".class"]:
                            raise ValueError(f"{owner}: release changed during offer callback analysis")
                        line, = read_classes("ReadPortHooks", bytearray(struct.pack(">I", len(data)) + data), "trace")
                        frame = json.loads(line)
                        if frame.get("owner") != owner:
                            raise ValueError(f"{owner}: active entry could not be read")
                        traced[owner] = frame.get("links", {})
                    links = traced[owner].get(member + desc, [])
                    linked = [(o, n, d) for (o, n, d), body in methods.items() if o == owner
                              and f"{o}.{n}{d}" in links and counted_credit(body)]
                    root = f"{TRANSACTION}.openRoot()L{TRANSACTION};"
                    commit = f"{TRANSACTION}.commit()V"
                    iterate = next((ref for ref in links if ref.endswith(
                        ".iterate(Lnet/neoforged/neoforge/transfer/ResourceHandler;"
                        "Lorg/apache/commons/lang3/function/TriConsumer;)V")), None)
                    valid = (len(linked) == 1 and root in links and commit in links and iterate
                             and links.index(root) < links.index(".".join(linked[0][:2]) + linked[0][2])
                             < links.index(iterate) < links.index(commit))
                case _:
                    raise ValueError(f"{key}: unsupported offer analysis")
            if not valid:
                raise ValueError(f"{owner}.{member}: review changed destination admission")
            found[key] = mode
    return found


def offer_module(modes):
    lines = ["// Generated by scripts/port_hooks.py from released item delivery methods.",
             "use moddedmc_api::containers::OfferAdmission;", ""]
    lines.extend(f"pub(crate) const {name.upper()}: OfferAdmission = OfferAdmission::{mode};"
                 for name, mode in sorted(modes.items()))
    return ("\n".join(lines) + "\n").encode()


def bind_settings(row):
    """Representative shortest literal-read paths, not registration or execution evidence."""
    source = row.pop("_access", {})
    fields = {owner + "." + name: module_default(row["modules"].get(owner))
              for owner, names in row.get("config", {}).items() for name in names}
    if not fields:
        return
    # Keep only exact links emitted by the reader: static calls and same-class
    # private helpers, not virtual dispatch, writes or inferred callbacks.
    graph = {}
    budget = 16_384
    for method, refs in source.items():
        local = [r for r in refs if r in fields or r in source]
        if len(refs) > 64 or any(not symbol(r) for r in refs):
            graph[method] = None
            continue
        budget -= len(local)
        if budget < 0:
            row["review"].append("too many candidate configuration reads")
            return
        if local:
            graph[method] = local
    for site, entry in row["triage"].items():
        if site not in graph:
            continue
        reads, via = {}, {site: []}
        pending = deque([site])
        while pending:
            method = pending.popleft()
            if graph[method] is None:
                entry["settings_review"] = "incomplete"
                break
            for ref in graph[method]:
                if ref in fields:
                    reads.setdefault(ref, dict(via=via[method], module_default=fields[ref]))
                elif ref in graph and ref not in via:
                    if len(via[method]) == 3:
                        entry["settings_review"] = "incomplete"
                        continue
                    via[ref] = [*via[method], ref]
                    pending.append(ref)
            if len(via) > 32 or len(reads) > 24:
                entry["settings_review"] = "incomplete"
                break
        if reads and "settings_review" not in entry:
            entry["settings_reads"] = reads


def trace_helper_effects(graph, row, start, *, callback=False, finals=None):
    """One deterministic shortest path through retained exact nodes, or incomplete.

    The ordinary reader selects classes by hook/effect markers. A helper-only
    class with no marker can be unobserved; a missing path is not a negative.
    """
    finals = finals or {}
    initial = (start,) if callback else ()
    pending = deque([(start, initial, ())])
    visited = {start}
    found = {}
    partial = False
    while pending:
        method, via, dispatch = pending.popleft()
        edges = [(ref, False) for ref in graph[method]["refs"]]
        edges.extend((ref, True) for ref in graph[method].get("virtual_refs", ()))
        for ref, virtual in edges:
            proof = finals.get(ref) if virtual else None
            if virtual and proof not in {"final_class", "final_method"}:
                continue
            if operation := BODY_EFFECTS.get(ref):
                if via:
                    result = dict(via=list(via), call=ref)
                    if dispatch:
                        result["final_dispatch"] = [dict(method=target, proof=kind) for target, kind in dispatch]
                    found.setdefault(operation, result)
                continue
            helper = graph.get(ref)
            if helper is None or ref in visited:
                continue
            if (helper["client_only"]
                    or module_default(row.get("modules", {}).get(helper["owner"]))
                    in {"client_only", "disabled", "ambiguous"}):
                continue
            if len(via) - int(callback) >= 3 or len(visited) >= 32:
                partial = True
                continue
            visited.add(ref)
            pending.append((ref, (*via, ref), (*dispatch, (ref, proof)) if virtual else dispatch))
    return dict(sorted(found.items())), partial


def bind_helper_effects(row):
    """Static candidate evidence, not a new hook or a live scenario result.

    Registration method paths and each adjacent static callback are reported
    separately. A missing path is not evidence that an effect is absent.
    """
    graph = row.pop("_effect_access", {})
    finals = row.pop("_effect_final", {})
    listeners = row.pop("_listener_effect_access", {})
    truncated = row.pop("_effect_truncated", False)
    row.pop("_effect_edges", None)
    row.pop("_listener_effect_count", None)
    if not graph:
        return
    hooks = defaultdict(list)
    for hook in row["hooks"]:
        hooks[port_actions.key(hook)].append(hook)
    for site, entry in row["triage"].items():
        if (entry["activity"] in {"client_only", "disabled", "ambiguous", "load"}
                or any(hook.get("truncated_calls") for hook in hooks[site])):
            continue
        if site in graph and not graph[site]["client_only"]:
            found, partial = trace_helper_effects(graph, row, site, finals=finals)
            if partial or (truncated and found):
                entry["effect_helper_review"] = "incomplete"
            # A recorded exact path is still a candidate even when another
            # branch was omitted. Never claim that traversal was exhaustive.
            if found:
                entry["effect_helper_paths"] = found
                entry["effect_candidates"] = sorted(set(entry.get("effect_candidates", ())) | found.keys())
        seen = set()
        for callback in sorted(listeners.get(site, []), key=lambda item: (item["target"], item["callback"])):
            target, name = callback["target"], callback["callback"]
            if (target, name) in seen:
                continue
            seen.add((target, name))
            helper = graph.get(name)
            if (callback["client_only"] or not helper or helper["client_only"]
                    or module_default(row.get("modules", {}).get(helper["owner"]))
                    in {"client_only", "disabled", "ambiguous"}):
                continue
            found, partial = trace_helper_effects(graph, row, name, callback=True, finals=finals)
            if found:
                result = dict(target=target, callback=name, hint=callback["hint"],
                              sdk=sorted(found), paths=found, evidence="candidate_only")
                if partial or truncated:
                    result["helper_review"] = "incomplete"
                entry.setdefault("listener_effects", []).append(result)


def triage_counts(row):
    return dict(sorted(Counter(f"{v['activity']}/{v['evidence']}"
                               for v in row.get("triage", {}).values()).items()))


def select(rows, patterns):
    """Choose the same reviewed JVM sites on both sides of an update."""
    mapping = aliases()
    reviewed = defaultdict(list)
    linked = {p for p in patterns if p.startswith(("mechanic:", "rust:", "scenario:", "triage:", "native:"))}
    matched = set()
    for row in rows:
        # Current sites come first. Retain the same sites on the old side of a diff.
        for site, item in row.get("triage", {}).items():
            names = reviewed[row["port"], site]
            if not names:
                names.append(f"triage:{item['activity']}/{item['evidence']}")
                if op := item.get("native_operation"):
                    names.append("native:" + op)
        for site, action in row.get("actions", {}).items():
            if row.get("triage", {}).get(site, {}).get("evidence") == "stale":
                continue
            names = reviewed[row["port"], site]
            if isinstance(gap := action.get("mechanic"), dict):
                names.append(f"mechanic:{gap['heading']}/{gap['label']}")
            if source := action.get("rust"):
                names.append(f"rust:{Path(row['port']).name}/{source}")
            names.extend(f"scenario:{name}" for name in action.get("scenarios", []))

    def matches(row, hook):
        targets = hook["targets"]
        site = port_actions.key(hook)
        info = row.get("triage", {}).get(site, {})
        effects = list(info.get("effect_candidates", ()))
        if hook.get("kind") == "listener":
            for callback in info.get("listener_effects", ()):
                if callback["target"] in targets and callback["hint"] == hook.get("callback_hint"):
                    effects.extend(callback["sdk"])
        local = reviewed.get((row["port"], site), ())
        hits = {p for p in linked if any(fnmatchcase(name, p) for name in local)}
        if hits:
            matched.update(hits)
            return True
        names = [row["port"], hook["owner"], site, *targets]
        # Keep the same priority as rank(): reviewed operation, inferred ray,
        # then broad event aliases. Carry an exact review to the old side only
        # for the same port and JVM site.
        operations = [name.removeprefix("native:") for name in local if name.startswith("native:")]
        if not operations:
            if inferred := ray_operation(row, site):
                operations = [inferred]
            else:
                operations = [mapping[t]["candidate"] for t in targets if t in mapping]
        names.extend(operations)
        # Effects are separate candidate evidence for exact helper/listener paths.
        names.extend(effects)
        return any(fnmatchcase(name, pattern) for name in names for pattern in patterns)

    for row in rows:
        row["hooks"] = [h for h in row["hooks"] if matches(row, h)]
        sites = {port_actions.key(h) for h in row["hooks"]}
        if "triage" in row:
            row["triage"] = {k: v for k, v in row["triage"].items() if k in sites}
        if "actions" in row:
            row["actions"] = {k: v for k, v in row["actions"].items() if k in sites}
        row["registrations"] = [call for call in row["registrations"]
                                if any(fnmatchcase(name, p) for p in patterns
                                       for name in (row["port"], call["owner"], call["call"]))]
    if missing := linked - matched:
        raise ValueError(f"no reviewed handler matches {sorted(missing)}")


def report(entries, patterns=(), comparisons=None, *, draft_settings=False, preloaded=None):
    if preloaded is not None:
        current_raw, previous_raw, before = preloaded
        current = _finalize_rows(current_raw)
        previous = _finalize_rows(previous_raw)
    else:
        trace = {i for i, entry in enumerate(comparisons or [])
                 if any(diff["status"] != "normalized" for diff in entry.get("methods", {}).values())}
        current = scan(entries, trace, draft_settings=draft_settings)
        before = [i for i, row in enumerate(current) if "against" in row]
        previous = scan([dict(port=current[i]["port"], jar=current[i]["against"]) for i in before],
                        {j for j, i in enumerate(before) if i in trace})
    for row in current:
        port_actions.bind(row)
    mapping = aliases()
    for row in current + previous:
        row["triage"] = triage(row, mapping)
        bind_item_rays(row)
        bind_settings(row)
        bind_helper_effects(row)
    if patterns:
        select(current + previous, patterns)
    for i, old in zip(before, previous, strict=True):
        row = current[i]
        old_keys, new_keys = declarations(old), declarations(row)
        row["changes"] = {"previous_sha256": old["sha256"],
                          "added": [json.loads(k) for k in sorted((new_keys - old_keys).elements())],
                          "removed": [json.loads(k) for k in sorted((old_keys - new_keys).elements())]}
        for key in ("modules", "config"):
            changed = sorted(k for k in row[key].keys() | old[key].keys() if row[key].get(k) != old[key].get(k))
            if changed:
                row["changes"][key] = changed
        if comparisons is not None:
            row["changes"]["impact"] = port_actions.impact(row, old, comparisons[i]["methods"])
    for row in current:
        del row["links"]
    return {"releases": current, "selection": list(patterns), **rank(current)}


def summary(result, limit):
    counts = Counter(result["totals"])
    print(f"Scanned {counts['releases']} releases for {counts['ports']} ports. Found {counts['mixin']} "
          f"Mixin declarations, {counts['subscriber']} subscribers, {counts['listener']} listener sites "
          f"and {counts['override']} matching overrides.")
    print(f"Excluded {counts['client_only']} client hooks and {counts['unresolved']} unresolved hooks "
          f"from the ranking. Review {counts['review']} warnings and {counts['nested']} nested archives.")
    if result.get("uncached"):
        print(f"{len(result['uncached'])} frozen releases are not cached.")
    for row in result["releases"]:
        if row["modules"] or row["config"]:
            replacements = sum(a.get("clientReplacement") is True for a in row["modules"].values())
            phases = Counter(h.get("phase") for h in row["hooks"])
            print(f"{row['port']}: {phases['play']} Zeta play, {phases['load']} load, "
                  f"{len(row['modules'])} modules ({replacements} client replacements), "
                  f"{sum(map(len, row['config'].values()))} config fields")
        if row["triage"]:
            print("  Handler defaults and server checks: " + ", ".join(
                f"{label} {count}" for label, count in triage_counts(row).items()))
        for problem in row.get("stale", []):
            print(f"  Check binding: {problem}")
        if delta := row.get("changes"):
            print(f"{Path(row['jar']).name}: +{len(delta['added'])} / -{len(delta['removed'])} hook changes")
    for section, field, title in (("candidates", "candidate", "ABI candidate for review"),
                                  ("reviewed_operations", "native_operation", "Reviewed SDK operation"),
                                  ("unmapped", "target", "Unmapped Java target"),
                                  ("registration_shapes", "call", "Registration call")):
        print(f"Ports  Methods  {title}")
        for group in result[section][:limit]:
            print(f"{len(group['ports']):5}  {group['methods']:7}  {group[field]}")
    if result["selection"]:
        include_client = any(p.startswith(("triage:", "native:")) for p in result["selection"])
        print("Matching hooks" if include_client else "Matching server hooks")
        sites = [(row, hook) for row in result["releases"] for hook in row["hooks"]
                 if include_client or not hook["client_only"]]
        for row, hook in sites[:limit]:
            operation = hook.get("operation", hook.get("phase", hook["kind"]))
            locations = [at.get("value", "?") for at in many(hook.get("annotation", {}).get("at"))
                         if isinstance(at, dict) and symbol(at.get("value"))]
            if locations:
                operation += " " + ",".join(locations)
            if hook.get("annotation", {}).get("cancellable"):
                operation += " cancellable"
            site = port_actions.key(hook)
            evidence = row["triage"][site]
            status = f"{evidence['activity']}/{evidence['evidence']}"
            print(f"{row['port']}  {site}  [{operation}, {status}]")
            if native := evidence.get("native_operation"):
                print("  Reviewed SDK operation: " + native)
            elif evidence["operations"]:
                print("  SDK candidates: " + ", ".join(evidence["operations"]))
            if evidence.get("name_only_scenarios"):
                print("  Name matches only: " + ", ".join(evidence["name_only_scenarios"]))
            if evidence.get("effect_candidates"):
                print("  SDK body effects (check guards): " + ", ".join(evidence["effect_candidates"]))
            if binding := row.get("actions", {}).get(port_actions.key(hook)):
                print("  " + port_actions.summary(binding))
                if isinstance(mechanic := binding.get("mechanic"), dict):
                    print(f"  {mechanic['heading']} / {mechanic['label']} (MECHANICS.md line {mechanic['line']})")
        if len(sites) > limit:
            print(f"{len(sites) - limit} more sites. Increase --limit or use --json.")
    print("Static evidence only. Check runtime registration, side, ordering, cancellation and overrides.")


# The actual Java clock, not a local visual counter or a day-time value.
# Only a direct persisted world-time remainder comparison with zero is an
# admitted schedule. The consuming runtime retains every surrounding guard.
WORLD_TICK_GATES = "src/release_world_tick_gates.rs"
WORLD_LEVEL = "net/minecraft/world/level/Level"
WORLD_ENTITY = "net/minecraft/world/entity/Entity"
WORLD_LIVING = "net/minecraft/world/entity/LivingEntity"
WORLD_BREATHE = "net/neoforged/neoforge/event/entity/living/LivingBreatheEvent"


def _period_level_call(op, owners):
    return (len(op) == 4 and op[0] == "INVOKEVIRTUAL" and op[1] in owners
            and op[2] in {"level", "m_9236_"} and op[3] == f"()L{WORLD_LEVEL};")


def _period_receiver(methods, owner, descriptor, static, code, index, source):
    from port_classfile import method_descriptor
    from port_item_profiles import parameter_slots

    kind = source["kind"]
    if not static and any(op[:2] in (("STORE", "0"), ("INC", "0")) for op in code[:index]):
        return False
    if kind == "argument":
        parsed = method_descriptor(descriptor)
        if parsed is None:
            return False
        args, _ = parsed
        parameter = source["parameter"]
        if parameter >= len(args) or args[parameter] != f"L{WORLD_LEVEL};":
            return False
        slot = str(parameter_slots(args, 0 if static else 1)[parameter])
        return (index >= 1 and code[index - 1] == ("LOAD", slot)
                and not any(op[:2] in (("STORE", slot), ("INC", slot)) for op in code[:index]))
    if kind == "this_level":
        return (not static and index >= 2 and code[index - 2] == ("LOAD", "0")
                and code[index - 1] in {("GETFIELD", cls, "level", f"L{WORLD_LEVEL};")
                    for cls in (owner, "net/minecraft/world/level/block/entity/BlockEntity")})
    if kind == "entity_field":
        entity, field = source["class"], source["field"]
        ref = (owner, field, f"L{entity};")
        if (static or index < 3 or code[index - 3:index - 1] != [("LOAD", "0"), ("GETFIELD", *ref)]
                or not _period_level_call(code[index - 1], {entity, WORLD_ENTITY, WORLD_LIVING})):
            return False
        # A selected actor field is assigned from the real constructor argument,
        # rather than periodically replaced by another world's reference.
        writes = [(name, desc, ops, i) for (cls, name, desc), ops in methods.items() if cls == owner
                  for i, op in enumerate(ops) if op == ("PUTFIELD", *ref)]
        if len(writes) != 1:
            return False
        name, desc, ops, i = writes[0]
        if (name != "<init>" or desc != f"(L{entity};)V" or i < 3
                or ops[:1] != [("INSTANCE",)] or ops[i - 2:i] != [("LOAD", "0"), ("LOAD", "1")]
                or any(op[:2] in (("STORE", "0"), ("STORE", "1"), ("INC", "0"), ("INC", "1"))
                       for op in ops[:i])):
            return False
        constructor = ops[1:]
        return owned_control_scope(constructor, control_edges(constructor), i - 1, owner, None)
    # The existing registered breathing event explicitly takes the Level of
    # the supplied living entity. Follow only those two original local stores.
    if not static or descriptor != f"(L{WORLD_BREATHE};)V" or index < 8:
        return False
    prefix = code[:6]
    if (len(prefix) != 6 or prefix[0] != ("LOAD", "0")
            or prefix[1] not in {("INVOKEVIRTUAL", cls, "getEntity", f"()L{WORLD_LIVING};")
                for cls in (WORLD_BREATHE, "net/neoforged/neoforge/event/entity/living/LivingEvent")}
            or len(prefix[2]) != 2 or prefix[2][0] != "STORE"
            or prefix[3] != ("LOAD", prefix[2][1])
            or not _period_level_call(prefix[4], {WORLD_ENTITY, WORLD_LIVING})
            or len(prefix[5]) != 2 or prefix[5][0] != "STORE"):
        return False
    slot = prefix[5][1]
    return (code[index - 1] == ("LOAD", slot)
            and not any(op[:2] in (("STORE", slot), ("INC", slot)) for op in code[6:index]))


def world_tick_divisor(methods, profile):
    owner, descriptor = profile["owner"], profile["method"][1]
    names = (profile["method"][0], *profile.get("aliases", []))
    bodies = [methods[(owner, name, descriptor)] for name in names if (owner, name, descriptor) in methods]
    if len(bodies) != 1 or not 1 <= len(bodies[0]) <= 4096:
        raise ValueError("ambiguous or absent world tick method")
    body = bodies[0]
    if body[:1] not in ([("STATIC",)], [("INSTANCE",)]):
        raise ValueError("unreadable world tick method")
    static, code = body[0] == ("STATIC",), body[1:]
    if not code or any(op[0].endswith("SWITCH") or op[0] in ("JSR", "JSR_W", "RET", "RET_W") for op in code):
        raise ValueError("unresolved world tick control flow")
    reachable = control_reachable(control_edges(code, value_returns=True), 0)
    found = []
    clocks = {("INVOKEVIRTUAL", WORLD_LEVEL, name, "()J") for name in ("getGameTime", "m_46467_")}
    for i, op in enumerate(code):
        if op not in clocks or i + 5 >= len(code):
            continue
        literal = code[i + 1]
        if (len(literal) != 2 or literal[0] != "LONG" or not literal[1].isdigit()
                or not 1 <= int(literal[1]) <= 1_000_000_000 or code[i + 2] != ("LREM",)
                or not _period_receiver(methods, owner, descriptor, static, code, i, profile["receiver"])):
            continue
        start = i + 3
        if profile["form"] == "stored_zero":
            # The long remainder is immediately stored and reloaded, so a
            # similarly named interval from another branch is not accepted.
            store = code[start]
            if (len(store) != 2 or store[0] != "STORE"
                    or code[start + 1:start + 2] != [("LOAD", store[1])]):
                continue
            start += 2
        tail = code[start:start + 3]
        if (len(tail) != 3 or tail[:2] != [("LONG", "0"), ("LCMP",)] or len(tail[2]) != 2
                or tail[2][0] not in ("IFEQ", "IFNE") or not tail[2][1].isdigit()
                or not 0 <= int(tail[2][1]) < len(code)):
            continue
        # A selected expression must be a real contiguous instruction sequence.
        # Reject any control-flow entry into its operand/comparison interior.
        receiver_width = {"argument": 1, "this_level": 2, "entity_field": 3, "living_event": 1}
        first = i - receiver_width[profile["receiver"]["kind"]]
        if first not in reachable:
            continue
        if any(len(branch) == 2 and branch[0].startswith(("IF", "GOTO", "JSR"))
               and branch[1].isdigit() and first < int(branch[1]) <= start + 2 for branch in code):
            continue
        found.append(int(literal[1]))
    if len(found) != 1:
        raise ValueError("expected one direct world-clock zero-remainder gate: " + owner)
    return found[0]


def released_world_tick_gates(jar, policy, expected):
    import zipfile

    from port_classfile import method_descriptor
    from port_factory_receivers import ClassIndex, OWNER

    if (not isinstance(policy, dict) or policy.keys() != {"profiles"}
            or not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected)
            or not isinstance(policy["profiles"], dict) or not 1 <= len(policy["profiles"]) <= 64):
        raise ValueError("invalid pinned world tick gate policy")
    profiles = policy["profiles"]
    owners, declarations = set(), set()
    receiver_fields = {"argument": {"parameter"}, "this_level": set(),
                       "entity_field": {"class", "field"}, "living_event": set()}
    for name, row in sorted(profiles.items()):
        required = {"owner", "method", "receiver", "form", "rust_clock"}
        if (not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", name)
                or not isinstance(row, dict) or not required <= row.keys() <= required | {"aliases"}
                or not isinstance(row["owner"], str) or not OWNER.fullmatch(row["owner"])
                or not isinstance(row["method"], list) or len(row["method"]) != 2
                or not all(isinstance(part, str) for part in row["method"])
                or not re.fullmatch(r"[A-Za-z0-9_$]{1,128}", row["method"][0])
                or method_descriptor(row["method"][1]) is None
                or not isinstance(row["form"], str) or row["form"] not in {"direct_zero", "stored_zero"}
                or not isinstance(row["rust_clock"], str) or row["rust_clock"] not in {"i64", "u64"}
                or not isinstance(row.get("aliases", []), list) or len(row.get("aliases", [])) > 3
                or any(not isinstance(alias, str) or not re.fullmatch(r"[A-Za-z0-9_$]{1,128}", alias)
                    for alias in row.get("aliases", []))):
            raise ValueError("invalid world tick gate method")
        aliases = [row["method"][0], *row.get("aliases", [])]
        sources = {(row["owner"], alias, row["method"][1]) for alias in aliases}
        if len(sources) != len(aliases) or sources & declarations:
            raise ValueError("duplicate world tick gate method")
        declarations.update(sources)
        receiver = row["receiver"]
        if (not isinstance(receiver, dict) or not isinstance(receiver.get("kind"), str)
                or receiver["kind"] not in receiver_fields
                or receiver.keys() != {"kind"} | receiver_fields[receiver["kind"]]
                or ("parameter" in receiver and (type(receiver["parameter"]) is not int
                    or not 0 <= receiver["parameter"] <= 127))
                or ("class" in receiver and (not isinstance(receiver["class"], str)
                    or not OWNER.fullmatch(receiver["class"])))
                or ("field" in receiver and (not isinstance(receiver["field"], str)
                    or not re.fullmatch(r"[A-Za-z0-9_$]{1,128}", receiver["field"])))):
            raise ValueError("invalid world tick receiver")
        owners.add(row["owner"])
    release = Release.members(jar)
    if release.sha256 != expected:
        raise ValueError("world tick gate release changed; review its source")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"})
        index.require(owners)
        methods = index.tables["--typed-tables"]
    return {name: dict(period=world_tick_divisor(methods, row), rust_clock=row["rust_clock"])
            for name, row in sorted(profiles.items())}


def world_tick_gates_module(profiles):
    lines = ["// @generated by scripts/port_native.py --world-tick-gates. Do not edit.", ""]
    for name, row in sorted(profiles.items()):
        period, rust_clock = row["period"], row["rust_clock"]
        expr = (f"game_time.rem_euclid({period}) == 0" if rust_clock == "i64"
                else f"game_time.is_multiple_of({period})")
        lines.extend([f"pub(crate) const fn {name}_due(game_time: {rust_clock}) -> bool {{",
                      f"    {expr}", "}", ""])
    return ("\n".join(lines).rstrip() + "\n").encode()
