"""Source-only compost Invoker evidence for directly platform-gated Architectury setup."""

import hashlib
import math
import re
import tomllib
import zipfile

from port_arch_factories import ARCH_HOLDER, REGISTER
from port_items import Registrations, method_groups
from port_jar import Release, decode

COMPOSTER = "net/minecraft/world/level/block/ComposterBlock"
DESC = "(FLnet/minecraft/world/level/ItemLike;)V"
INVOKER = "Lorg/spongepowered/asm/mixin/gen/Invoker;"
FABRIC = ("INVOKESTATIC", "dev/architectury/platform/Platform", "isFabric", "()Z")
GET = ("INVOKEINTERFACE", ARCH_HOLDER, "get", "()Ljava/lang/Object;")
CAST = ("CHECKCAST", "net/minecraft/world/level/ItemLike")
MAX_META = 64 << 10


def source_calls(methods, pairs):
    by_field = {p["item_field"]: p for p in pairs}
    for method, code in methods.items():
        if (method[2] != "()V" or len(code) != 7 or code[0] != ("STATIC",)
                or code[1][0] != "FLOAT" or code[2][0] != "GETSTATIC" or code[3:5] != [GET, CAST]
                or code[5][0] != "INVOKESTATIC" or code[5][3] != DESC or code[6] != ("RETURN",)):
            continue
        item = by_field.get(code[2][1:])
        if not item:
            continue
        chance = float(code[1][1])
        if math.isfinite(chance) and 0 < chance <= 1:
            yield method, code[5][1:], item, chance


def observed_guards(methods, subject, registry):
    """All observed calls must follow the same exact guard after registry setup."""
    calls = []
    invoke = ("INVOKESTATIC", *subject)
    before = [("GETSTATIC", *registry), ("INVOKEVIRTUAL", REGISTER, "register", "()V"), FABRIC]
    for caller, body in methods.items():
        ops = body[1:]
        if any(op[:1] == ("LAMBDA",) and op[3:] == ("STATIC", *subject) for op in ops):
            return []
        for i, op in enumerate(ops):
            if op != invoke:
                continue
            if (body[0] != ("STATIC",) or i < 4 or i + 1 >= len(ops)
                    or ops[i - 4:i - 1] != before or ops[i - 1] != ("IFEQ", str(i + 1))):
                return []
            # No other control-flow entry can jump straight to or around the checked guard.
            for at, earlier in enumerate(ops):
                if earlier[0] in {"TABLESWITCH", "LOOKUPSWITCH", "JSR", "JSR_W", "RET"}:
                    return []
                if earlier[0].startswith(("IF", "GOTO")):
                    target = int(earlier[1])
                    if not 0 <= target < len(ops) or (at != i - 1 and i - 4 < target <= i):
                        return []
            calls.append(dict(caller=caller, test_at=i - 2, call_at=i))
    return calls


def hook_matches(hook, member):
    owner, name, desc = member
    return (hook.get("owner") == owner and hook.get("method") == name + desc
            and hook.get("kind") == "mixin" and hook.get("operation") == "Invoker"
            and hook.get("client_only") is False and hook.get("annotation") == {"@": INVOKER, "value": "add"}
            and hook.get("target_classes") == [COMPOSTER] and hook.get("targets") == [COMPOSTER + ".add"])


def pinned(archive, release, kind, name):
    digest = release.hashes.get((kind, name))
    if not digest:
        return
    member = archive.getinfo(name)
    if member.file_size > MAX_META:
        return
    raw = archive.read(member)
    if hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError("release changed during mixin analysis")
    return raw


def configured_common(archive, release, loader, owner):
    """Require an explicitly configured common mixin; a packaged class alone is ambiguous."""
    if loader == "neoforge":
        meta = pinned(archive, release, "other", "META-INF/neoforge.mods.toml")
        if meta is None:
            return []
        rows = tomllib.loads(meta.decode("utf-8")).get("mixins", [])
        if not isinstance(rows, list):
            return []
        names = [r.get("config") for r in rows if isinstance(r, dict) and r.keys() == {"config"}]
    elif loader == "fabric":
        meta = pinned(archive, release, "other", "fabric.mod.json")
        if meta is None:
            return []
        data, _ = decode(meta, "fabric.mod.json")
        if not isinstance(data, dict):
            return []
        names = data.get("mixins", [])
    else:
        return []
    if not isinstance(names, list) or not 1 <= len(names) <= 16:
        return []
    result = []
    for name in names:
        if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9_.-]{1,96}\.json", name):
            continue
        body = pinned(archive, release, "mixin", name)
        if body is None:
            continue
        data = decode(body, name)[0]
        if not isinstance(data, dict) or any(x in data for x in ("plugin", "parent")):
            continue
        package = data.get("package")
        group = data.get("mixins")
        if not isinstance(package, str) or not isinstance(group, list) or len(group) > 512:
            continue
        prefix = package.replace(".", "/") + "/"
        entries = [prefix + x.replace(".", "/") for x in group if isinstance(x, str)]
        sides = [data.get(side, []) for side in ("client", "server")]
        if not all(isinstance(side, list) for side in sides):
            continue
        other_sides = [x for side in sides for x in side if isinstance(x, str)]
        if entries.count(owner) == 1 and owner not in {prefix + x.replace(".", "/") for x in other_sides}:
            result.append(dict(path=name, sha256=release.hashes["mixin", name]))
    return result


def evidence(release, methods, pairs):
    """Keep a conditional source registration separate from executable item maps."""
    candidates = list(source_calls(methods, pairs))
    if not candidates:
        return []
    # The additional scan has a single exact-name gate and supplies annotation/loader
    # evidence only. No Java class from the archive is linked or executed.
    from port_hooks import scan
    hooks, = scan([dict(jar=release.source_path, port="source-compost")])
    loaders = hooks["loaders"]
    if len(loaders) != 1 or loaders[0] not in ("neoforge", "fabric"):
        return []
    loader = loaders[0]
    marker = tuple(method[1].encode() for method, _, _, _ in candidates if len(method[1]) >= 4)
    if not marker:
        return []
    reader = Registrations()
    reader.markers = marker
    sample = Release(release.source_path, reader, normalize=False)
    if sample.sha256 != release.sha256 or hooks["sha256"] != sample.sha256:
        raise ValueError("release changed during compost analysis")
    callers = next(method_groups([reader], "--tables"))
    matches = []
    with zipfile.ZipFile(release.source_path) as archive:
        for method, member, item, chance in candidates:
            if len([h for h in hooks["hooks"] if hook_matches(h, member)]) != 1:
                continue
            configs = configured_common(archive, release, loader, member[0])
            guard = observed_guards(callers, method, item["item_registry"])
            if len(configs) != 1 or not guard:
                continue
            sources = [release.hashes.get(("class", owner + ".class"))
                       for owner in dict.fromkeys([method[0], member[0], *(g["caller"][0] for g in guard)])]
            if not all(sources):
                continue
            matches.append(dict(item=item["item"], item_field=item["item_field"], chance=chance, literal_type="float",
                                call=method, invoker=member, target=(COMPOSTER, "add", DESC), mixin_config=configs[0],
                                lifecycle=guard, platform_guard="fabric", archive_loader=loader,
                                status="inactive_on_locked_loader" if loader != "fabric" else "guard_matches_loader",
                                source_sha256=sources,
                                review="source guard only; no installed item map or precedence inferred"))
    return matches
