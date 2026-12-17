"""Index actual hook declarations and rank shared review work. No mod classes are loaded."""

import csv
import hashlib
import json
import os
import re
import struct
from collections import Counter, defaultdict, deque
from fnmatch import fnmatchcase
from pathlib import Path

import port_actions
from port_classfile import read_classes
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
}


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
        for call, count in method.get("registrations", {}).items():
            if symbol(call):
                row["registrations"].append(dict(site, call=call, count=count))
            else:
                row["review"].append(f"{owner}.{signature}: invalid registration call")
    if mixin and not seen:
        row["review"].append(f"{owner}: no recognized mixin method")


class Batch:
    def __init__(self, trace=False, overrides=()):
        self.trace = trace
        self.overrides = overrides
        self.markers = MARKERS + tuple(sorted({target.partition(".")[0].encode() for target in overrides}))
        self.frames = bytearray()
        self.pending = []

    def visit(self, row, kind, name, raw):
        if kind == "mixin":
            config(row, name, raw)
        if kind != "class" or (not self.trace and not any(src in raw for src in self.markers)):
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

    def finish(self):
        if not self.pending:
            return
        lines = read_classes("ReadPortHooks", self.frames, *SPEC_SCALARS, *self.overrides,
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


def scan(entries, trace=()):
    contracts = sorted(target for target, group in aliases().items() if group.get("kind") == "override")
    batches = Batch(False, contracts), Batch(True, contracts)
    rows = []
    seen = set()
    for index, entry in enumerate(entries):
        batch = batches[index in trace]
        port = os.path.normpath(entry["port"].replace("\\", "/")).replace("\\", "/")
        row = dict(entry, port=port, sides=defaultdict(set), hooks=[], registrations=[], review=[], raw=[],
                   modules={}, config={}, links={}, edges=0)
        release = Release(entry["jar"], lambda *args: batch.visit(row, *args))
        if (port, release.sha256) in seen:
            raise ValueError(f"duplicate release for {entry['port']}")
        seen.add((port, release.sha256))
        row["sha256"] = release.sha256
        row["owners"] = {name.removesuffix(".class") for kind, name in release.hashes if kind == "class"}
        row["classes"] = len(row["owners"])
        row["nested"] = sorted(name for kind, name in release.hashes if kind == "nested")
        row["loaders"] = sorted({LOADERS[name] for _, name in release.hashes if name in LOADERS})
        rows.append(row)
    for batch in batches:
        batch.finish()
    for row in rows:
        for path, result in sorted(row.pop("raw")):
            record(row, path, result)
        del row["sides"], row["owners"], row["edges"]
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


def report(entries, patterns=(), comparisons=None):
    trace = {i for i, entry in enumerate(comparisons or [])
             if any(diff["status"] != "normalized" for diff in entry.get("methods", {}).values())}
    current = scan(entries, trace)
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
