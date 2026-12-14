"""Index actual hook declarations and rank shared review work. No mod classes are loaded."""

import csv
import hashlib
import json
import os
import re
import struct
from collections import Counter, defaultdict
from fnmatch import fnmatchcase
from pathlib import Path

from port_classfile import read_classes
from port_jar import MAX_TOTAL, RESERVED, Release, decode, safe_path

MARKERS = (b"org/spongepowered/asm/mixin/", b"com/llamalad7/mixinextras/", b"/SubscribeEvent;",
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
MAX_COMBINATIONS = 256
MAX_SYMBOL = 1024
CLIENT_PATHS = ("net/minecraft/client/", "net/neoforged/neoforge/client/", "net/minecraftforge/client/",
                "net/fabricmc/fabric/api/client/", "net/fabricmc/fabric/api/event/client/")
CLIENT_EVENTS = {"net/neoforged/fml/event/lifecycle/FMLClientSetupEvent",
                 "net/minecraftforge/fml/event/lifecycle/FMLClientSetupEvent"}
EVENT = re.compile(r"\(L([^;]+);\)V$")
LOCATOR = re.compile(r"(?:L([^;]+);)?([^\s(]+)(?:\(.*)?")
MANIFEST = Path(__file__).with_name("port_hook_candidates.json")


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


def record(row, path, result):
    if result.get("review"):
        row["review"].append(f"{path}: unsupported class or annotation")
        return
    owner = result["owner"]
    if not symbol(owner) or owner + ".class" != path:
        row["review"].append(f"{path}: invalid class name")
        return
    annotations = result["annotations"]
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
        calls = method.get("calls", [])
        if calls:
            common["calls"] = calls[:128]
            if len(calls) > 128:
                common["truncated_calls"] = True
        if len(active) > 64 or len(active) * len(json.dumps(common)) > 2 << 20:
            row["review"].append(f"{owner}.{signature}: excessive annotations or calls")
            continue
        for annotation in active:
            kind = simple(annotation)
            if kind == "SubscribeEvent" and annotation["@"].startswith(("Lnet/neoforged/", "Lnet/minecraftforge/")):
                target = event_type(signature)
                if not target:
                    row["review"].append(f"{owner}.{signature}: unknown event parameter")
                row["hooks"].append(dict(common, kind="subscriber", targets=[target] if target else [],
                                         annotation=annotation, client_only=client or client_target(target)))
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
    def __init__(self):
        self.frames = bytearray()
        self.pending = []

    def visit(self, row, kind, name, raw):
        if kind == "mixin":
            config(row, name, raw)
        if kind != "class" or not any(src in raw for src in MARKERS):
            return
        if name.startswith("META-INF/"):
            row["review"].append(f"{name}: versioned or embedded class")
            return
        if len(self.frames) + 4 + len(raw) > MAX_FRAMES:
            self.finish()
        self.frames.extend(struct.pack(">I", len(raw)))
        self.frames.extend(raw)
        self.pending.append((row, name))

    def finish(self):
        if not self.pending:
            return
        lines = read_classes("ReadPortHooks", self.frames)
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


def scan(entries):
    batch = Batch()
    rows = []
    seen = set()
    for entry in entries:
        port = os.path.normpath(entry["port"].replace("\\", "/")).replace("\\", "/")
        row = dict(entry, port=port, sides=defaultdict(set), hooks=[], registrations=[], review=[], raw=[])
        release = Release(entry["jar"], lambda *args: batch.visit(row, *args))
        if (port, release.sha256) in seen:
            raise ValueError(f"duplicate release for {entry['port']}")
        seen.add((port, release.sha256))
        row["sha256"] = release.sha256
        row["classes"] = sum(kind == "class" for kind, _ in release.hashes)
        row["nested"] = sorted(name for kind, name in release.hashes if kind == "nested")
        row["loaders"] = sorted({LOADERS[name] for _, name in release.hashes if name in LOADERS})
        rows.append(row)
    batch.finish()
    for row in rows:
        for path, result in sorted(row.pop("raw")):
            record(row, path, result)
        del row["sides"]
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
    counts = Counter(mixin=0, listener=0, subscriber=0, client_only=0, unresolved=0)
    for row in rows:
        port = row["port"]
        for hook in row["hooks"]:
            counts[hook["kind"]] += 1
            if hook["client_only"]:
                counts["client_only"] += 1
                continue
            if not hook["targets"]:
                counts["unresolved"] += 1
                continue
            site = (hook["owner"], hook["method"])
            kind = "mixin" if hook["kind"] == "mixin" else "event"
            for target in hook["targets"]:
                if client_target(target):
                    continue
                targets[kind, target][port].add(site)
                if group := mapping.get(target):
                    candidate = group["candidate"]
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
            "unmapped": [m for m in members if not m["candidate"]],
            "registration_shapes": group_rows(shapes, "call")}


def declarations(release):
    # Compare declarations, not method bodies. --methods handles implementation changes.
    return Counter(json.dumps({k: v for k, v in hook.items() if k not in {"calls", "truncated_calls"}},
                              sort_keys=True) for hook in release["hooks"])


def select(rows, patterns):
    """Narrow both releases by port, ABI candidate, Java target or handler."""
    mapping = aliases()

    def matches(row, hook):
        targets = hook["targets"]
        names = [row["port"], hook["owner"], hook["owner"] + "." + hook["method"], *targets]
        names.extend(mapping[t]["candidate"] for t in targets if t in mapping)
        return any(fnmatchcase(name, pattern) for name in names for pattern in patterns)

    for row in rows:
        row["hooks"] = [h for h in row["hooks"] if matches(row, h)]
        row["registrations"] = [call for call in row["registrations"]
                                if any(fnmatchcase(name, p) for p in patterns
                                       for name in (row["port"], call["owner"], call["call"]))]


def report(entries, patterns=()):
    current = scan(entries)
    before = [row for row in current if "against" in row]
    previous = scan([dict(port=row["port"], jar=row["against"]) for row in before])
    if patterns:
        select(current + previous, patterns)
    for row, old in zip(before, previous, strict=True):
        old_keys, new_keys = declarations(old), declarations(row)
        row["changes"] = {"previous_sha256": old["sha256"],
                          "added": [json.loads(k) for k in sorted((new_keys - old_keys).elements())],
                          "removed": [json.loads(k) for k in sorted((old_keys - new_keys).elements())]}
    return {"releases": current, "selection": list(patterns), **rank(current)}


def summary(result, limit):
    counts = Counter(result["totals"])
    print(f"Scanned {counts['releases']} releases for {counts['ports']} ports. Found {counts['mixin']} "
          f"Mixin declarations, {counts['subscriber']} subscribers and {counts['listener']} listener sites.")
    print(f"Excluded {counts['client_only']} client hooks and {counts['unresolved']} unresolved hooks "
          f"from the ranking. Review {counts['review']} warnings and {counts['nested']} nested archives.")
    if result.get("uncached"):
        print(f"{len(result['uncached'])} frozen releases are not cached.")
    for row in result["releases"]:
        if delta := row.get("changes"):
            print(f"{Path(row['jar']).name}: +{len(delta['added'])} / -{len(delta['removed'])} hook changes")
    for section, field, title in (("candidates", "candidate", "ABI candidate for review"),
                                  ("unmapped", "target", "Unmapped Java target"),
                                  ("registration_shapes", "call", "Registration call")):
        print(f"Ports  Methods  {title}")
        for group in result[section][:limit]:
            print(f"{len(group['ports']):5}  {group['methods']:7}  {group[field]}")
    if result["selection"]:
        print("Matching server hooks")
        sites = [(row, hook) for row in result["releases"] for hook in row["hooks"] if not hook["client_only"]]
        for row, hook in sites[:limit]:
            operation = hook.get("operation", hook["kind"])
            locations = [at.get("value", "?") for at in many(hook.get("annotation", {}).get("at"))
                         if isinstance(at, dict) and symbol(at.get("value"))]
            if locations:
                operation += " " + ",".join(locations)
            if hook.get("annotation", {}).get("cancellable"):
                operation += " cancellable"
            print(f"{row['port']}  {hook['owner']}.{hook['method']}  [{operation}]")
        if len(sites) > limit:
            print(f"{len(sites) - limit} more sites. Increase --limit or use --json.")
    print("Static evidence only. Check runtime registration, side, ordering, cancellation and overrides.")
