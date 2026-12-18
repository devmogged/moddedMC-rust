"""Audit a pinned NeoForge additive loot codec without loading mods or changing recipes."""

import argparse
import hashlib
import json
import re
import struct
import tomllib
import zipfile
from pathlib import Path

from port_items import NEO, method_groups
from port_jar import Release, decode, safe_path
from port_loot_injections import LIST, key, listed, location, object_keys

MANIFEST = "META-INF/neoforge.mods.toml"
SERIALIZERS = "net/neoforged/neoforge/registries/NeoForgeRegistries"
BUS = "Lnet/neoforged/bus/api/IEventBus;"
REGISTER = f"L{NEO};"
SUPPLIER = "Ljava/util/function/Supplier;"
GUAVA = "Lcom/google/common/base/Supplier;"
STRING = "Ljava/lang/String;"
ADDITIVE = "net/neoforged/neoforge/common/loot/AddTableLootModifier"
CONDITIONS = "[Lnet/minecraft/world/level/storage/loot/predicates/LootItemCondition;"
RESOURCE = "Lnet/minecraft/resources/ResourceKey;"
ARRAY = "Lit/unimi/dsi/fastutil/objects/ObjectArrayList;"
APPLY = "(" + ARRAY + "Lnet/minecraft/world/level/storage/loot/LootContext;)" + ARRAY
MAP = "Lcom/mojang/serialization/MapCodec;"
BUILDER = "Lcom/mojang/serialization/codecs/RecordCodecBuilder"
INSTANCE = BUILDER + "$Instance;"
PRODUCTS = "Lcom/mojang/datafixers/Products"
APP = "Lcom/mojang/datafixers/kinds/App;"
FUNCTION = "Ljava/util/function/Function;"
ID = re.compile(r"[A-Za-z_$][A-Za-z0-9_$]{0,127}")
OWNER = re.compile(r"(?:[a-zA-Z_][a-zA-Z_0-9]*/)+[A-Za-z_$][A-Za-z_0-9$]*")
VERSION = re.compile(r"(?:0|[1-9][0-9]{0,4})(?:\.(?:0|[1-9][0-9]{0,4})){0,3}")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def version(value):
    require(isinstance(value, str) and VERSION.fullmatch(value), "review nonnumeric release version")
    parts = tuple(map(int, value.split(".")))
    return parts + (0,) * (4 - len(parts))


def identity(jar, spec, *, visit=None):
    require(object_keys(spec, ("id", "version", "sha512"))
            and isinstance(spec["sha512"], str) and re.fullmatch("[0-9a-f]{128}", spec["sha512"]),
            "expected one exact release pin")
    require(isinstance(spec["id"], str) and re.fullmatch(r"[a-z][a-z0-9_]{1,63}", spec["id"]),
            "expected a literal NeoForge mod ID")
    version(spec["version"])
    jar = safe_path(jar)
    with jar.open("rb") as stream:
        require(hashlib.file_digest(stream, "sha512").hexdigest() == spec["sha512"],
                f"{spec['id']}: exact release SHA-512 mismatch")
    release = Release(jar, visit, normalize=False)
    with zipfile.ZipFile(jar) as archive:
        require(("other", MANIFEST) in release.hashes and archive.getinfo(MANIFEST).file_size <= 64 << 10,
                "expected a bounded NeoForge manifest")
        raw = archive.read(MANIFEST)
    require(hashlib.sha256(raw).hexdigest() == release.hashes["other", MANIFEST], "manifest changed during review")
    metadata = tomllib.loads(raw.decode("utf-8-sig"))
    mods = metadata.get("mods")
    require(metadata.get("modLoader") == "javafml" and isinstance(mods, list) and len(mods) == 1
            and isinstance(mods[0], dict)
            and (mods[0].get("modId"), mods[0].get("version")) == (spec["id"], spec["version"]),
            "NeoForge release identity does not match the pin")
    return release, metadata


def dependency(consumer, provider, metadata):
    groups = metadata.get("dependencies", {})
    require(isinstance(groups, dict), "unsupported NeoForge dependency declarations")
    rows = groups.get(consumer["id"], [])
    require(isinstance(rows, list) and all(isinstance(row, dict) for row in rows),
            "unsupported NeoForge dependency entries")
    found = [row for row in rows if row.get("modId") == provider["id"]]
    require(len(found) == 1 and found[0].get("type") == "required" and found[0].get("side") == "BOTH",
            "expected exactly one required NeoForge provider on both sides")
    constraint = found[0].get("versionRange")
    require(isinstance(constraint, str) and len(constraint) <= 32, "review unsupported provider range")
    match = re.fullmatch(r"\[([0-9.]+)(,\)|\])", constraint)
    require(match, "review nonexact or nonnumeric provider range")
    minimum, actual = version(match[1]), version(provider["version"])
    require(actual >= minimum if match[2] == ",)" else actual == minimum,
            "provider version outside the declared range")
    return constraint


class SelectedClasses:
    """Feed only the three reviewed class paths into the existing bounded table reader."""

    def __init__(self, *owners):
        self.classes = bytearray()
        self.wanted = {owner + ".class" for owner in owners}
        self.paths = self.wanted.copy()
        require(len(self.wanted) == 3, "expected distinct entrypoint, registry, and codec classes")

    def __call__(self, kind, path, raw):
        if kind != "class":
            return
        if path.startswith("META-INF/versions/") and path.split("/", 3)[-1] in self.paths:
            raise ValueError("review a multi-release override of a selected provider class")
        if path in self.wanted:
            require(0 < len(raw) <= 128 << 10, f"{path}: unsupported class size")
            self.classes.extend(struct.pack(">I", len(raw)))
            self.classes.extend(raw)
            self.wanted.remove(path)

    def methods(self):
        require(not self.wanted, "pinned provider class is absent")
        return next(method_groups([self], "--tables"))


def method(rows, owner, name, desc, mode):
    code = rows.get((owner, name, desc), [])
    require(code and code[0] == (mode,), f"{owner}.{name}: missing or opaque method")
    return code[1:]


def final_field(rows, field, mode):
    owner, name, desc = field
    return (mode, name, desc) in rows.get((owner, "<fields>", "-"), [])


def registration(rows, namespace, codec_id, registry, implementation):
    code = method(rows, registry, "<clinit>", "()V", "STATIC")
    create = ("INVOKESTATIC", NEO, "create", "(Lnet/minecraft/core/Registry;" + STRING + ")" + REGISTER)
    bind = ("INVOKEVIRTUAL", NEO, "register",
            "(" + STRING + SUPPLIER + ")Lnet/neoforged/neoforge/registries/DeferredHolder;")
    require(len(code) >= 10 and code[:3] == [
        ("GETSTATIC", SERIALIZERS, "GLOBAL_LOOT_MODIFIER_SERIALIZERS", "Lnet/minecraft/core/Registry;"),
        ("STRING", namespace), create,
    ] and code[-1] == ("RETURN",) and (len(code) - 5) % 5 == 0,
        "expected a literal global loot codec registry")
    register = code[3][1:]
    require(code[3][0] == "PUTSTATIC" and len(register) == 3 and register[0] == registry
            and register[2] == REGISTER and final_field(rows, register, "STATIC"),
            "expected a final global loot registry field")
    seen, outputs, supplied = set(), set(), None
    for start in range(4, len(code) - 1, 5):
        access, name, ref, call, output = code[start:start + 5]
        require(access == ("GETSTATIC", *register) and len(name) == 2 and name[0] == "STRING"
                and len(ref) == 4 and ref[0] == "GETSTATIC" and ref[3] == SUPPLIER and call == bind
                and len(output) == 4 and output[:2] == ("PUTSTATIC", registry)
                and output[3] in (SUPPLIER, "Lnet/neoforged/neoforge/registries/DeferredHolder;")
                and final_field(rows, output[1:], "STATIC"),
                "review an indirect or overwritten codec registration")
        literal = key(namespace + ":" + name[1])
        require(literal not in seen and output[2] not in outputs, "ambiguous codec registration")
        seen.add(literal)
        outputs.add(output[2])
        if literal == codec_id:
            supplied = ref[1:]
    require(supplied and supplied[0] == implementation and final_field(rows, supplied, "STATIC"),
            "selected codec does not bind the declared implementation supplier")
    return register, supplied


def lifecycle(rows, entrypoint, namespace, register):
    metadata = rows.get((entrypoint, "<type>", "java/lang/Object"), [])
    require([op for op in metadata if op[0] == "MOD"] == [("MOD", namespace)],
            "expected a common NeoForge @Mod entrypoint")
    signature = [desc for owner, name, desc in rows if owner == entrypoint and name == "<init>"]
    require(len(signature) == 1 and signature[0] in ("(" + BUS + ")V", "(" + BUS + "Lnet/neoforged/fml/ModContainer;)V"),
            "review a different entrypoint constructor")
    code = method(rows, entrypoint, "<init>", signature[0], "INSTANCE")
    shape = [("GETSTATIC", *register), ("LOAD", "1"), ("INVOKEVIRTUAL", NEO, "register", "(" + BUS + ")V")]
    sites = [i for i in range(len(code)) if code[i:i + 3] == shape]
    require(len(sites) == 1 and not any(op[:2] in (("STORE", "1"), ("INC", "1")) for op in code),
            "expected one attachment to the constructor's unchanged mod bus")
    site, = sites
    # Branch targets from the reader index instructions, not byte offsets. Check
    # both sides of every supported branch. The attach must dominate every return.
    seen, pending, returns = set(), [(0, False)], 0
    while pending:
        i, attached = pending.pop()
        if (i, attached) in seen:
            continue
        seen.add((i, attached))
        require(0 <= i < len(code), "entrypoint leaves its reviewed constructor")
        op = code[i]
        if op == ("RETURN",):
            require(attached, "codec registry does not attach on every normal path")
            returns += 1
            continue
        if op[0].startswith("IF") or op[0] in ("GOTO", "GOTO_W"):
            require(len(op) == 2 and op[1].isdigit(), "unresolved entrypoint branch")
            target = int(op[1])
            require(i < target < len(code) and target not in (site + 1, site + 2),
                    "review cyclic or partial mod-bus attachment")
            pending.append((target, attached))
            if op[0].startswith("GOTO"):
                continue
        else:
            require(not op[0].endswith("RETURN")
                    and op[0] not in ("LOOKUPSWITCH", "TABLESWITCH", "JSR", "JSR_W", "RET", "ATHROW"),
                    "review unsupported constructor control flow")
        pending.append((i + 1, attached or i == site + 2))
    require(returns > 0, "entrypoint has no reviewed normal return")
    return ["<init>", signature[0]]


def lambda_to(op, name, result, kind, owner, signature):
    require(len(op) == 7 and op[:5] == ("LAMBDA", name, "()" + result, kind, owner)
            and ID.fullmatch(op[5]) and op[6] == signature, "review an indirect codec method reference")
    return op[5]


def codec_body(rows, supplier):
    owner = supplier[0]
    get = ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;")
    require((owner, "<type>", ADDITIVE) in rows
            and method(rows, owner, "codec", "()" + MAP, "INSTANCE") == [
                ("GETSTATIC", *supplier), get, ("CHECKCAST", MAP[1:-1]), ("ARETURN",),
            ], "expected the registered codec on a direct additive modifier")
    init = method(rows, owner, "<clinit>", "()V", "STATIC")
    require(len(init) == 4 and init[1:] == [
        ("INVOKESTATIC", "com/google/common/base/Suppliers", "memoize", "(" + GUAVA + ")" + GUAVA),
        ("PUTSTATIC", *supplier), ("RETURN",),
    ], "review an indirect or overwritten codec supplier")
    factory = lambda_to(init[0], "get", GUAVA, "STATIC", owner, "()" + MAP)
    make = method(rows, owner, factory, "()" + MAP, "STATIC")
    require(len(make) == 3 and make[1:] == [
        ("INVOKESTATIC", BUILDER[1:], "mapCodec", "(" + FUNCTION + ")" + MAP), ("ARETURN",),
    ], "expected a RecordCodecBuilder map codec")
    build = lambda_to(make[0], "apply", FUNCTION, "STATIC", owner, "(" + INSTANCE + ")" + APP)
    instructions = method(rows, owner, build, "(" + INSTANCE + ")" + APP, "STATIC")
    require((owner, "codecStart", "(" + INSTANCE + ")" + PRODUCTS + "$P1;") not in rows
            and len(instructions) == 13 and instructions[:4] == [
        ("LOAD", "0"), ("INVOKESTATIC", owner, "codecStart", "(" + INSTANCE + ")" + PRODUCTS + "$P1;"),
        ("GETSTATIC", "net/minecraft/core/registries/Registries", "LOOT_TABLE", RESOURCE),
        ("INVOKESTATIC", RESOURCE[1:-1], "codec", "(" + RESOURCE + ")Lcom/mojang/serialization/Codec;"),
    ] and instructions[5] == ("INVOKEINTERFACE", "com/mojang/serialization/Codec", "fieldOf", "(" + STRING + ")" + MAP)
        and instructions[7:10] == [
            ("INVOKEVIRTUAL", MAP[1:-1], "forGetter", "(" + FUNCTION + ")" + BUILDER + ";"),
            ("INVOKEVIRTUAL", PRODUCTS[1:] + "$P1", "and", "(" + APP + ")" + PRODUCTS + "$P2;"), ("LOAD", "0"),
        ] and instructions[11:] == [
            ("INVOKEVIRTUAL", PRODUCTS[1:] + "$P2", "apply",
             "(Lcom/mojang/datafixers/kinds/Applicative;Ljava/util/function/BiFunction;)" + APP), ("ARETURN",),
        ], "expected one required ResourceKey field on the loot-table codec")
    field = instructions[4]
    require(len(field) == 2 and field[0] == "STRING" and ID.fullmatch(field[1])
            and field[1] not in ("type", "conditions"),
            "expected an exact literal JSON key")
    getter_desc = "(L" + owner + ";)" + RESOURCE
    getter = lambda_to(instructions[6], "apply", FUNCTION, "STATIC", owner, getter_desc)
    read = method(rows, owner, getter, getter_desc, "STATIC")
    require(len(read) == 3 and read[0] == ("LOAD", "0") and read[-1] == ("ARETURN",)
            and len(read[1]) == 4 and read[1][:2] == ("GETFIELD", owner) and read[1][3] == RESOURCE
            and final_field(rows, read[1][1:], "INSTANCE"), "expected a literal getter of the constructor table")
    constructor = "(" + CONDITIONS + RESOURCE + ")V"
    require(instructions[10] == ("LAMBDA", "apply", "()Ljava/util/function/BiFunction;",
                                 "CONSTRUCTOR", owner, "<init>", constructor)
            and method(rows, owner, "<init>", constructor, "INSTANCE") == [
                ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("INVOKESPECIAL", ADDITIVE, "<init>", constructor),
                ("LOAD", "0"), ("LOAD", "2"), ("PUTFIELD", *read[1][1:]), ("RETURN",),
            ], "expected the decoded key forwarded directly to the additive constructor")
    code = method(rows, owner, "doApply", APPLY, "INSTANCE")
    require(len(code) == 12 and len(code[0]) == 4 and code[0][0] == "GETSTATIC" and code[0][3] == SUPPLIER
            and OWNER.fullmatch(code[0][1]) and ID.fullmatch(code[0][2]) and code[1:] == [
                get, ("CHECKCAST", "java/lang/Boolean"), ("INVOKEVIRTUAL", "java/lang/Boolean", "booleanValue", "()Z"),
                ("IFEQ", "10"), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
                ("INVOKESPECIAL", ADDITIVE, "doApply", APPLY), ("ARETURN",), ("LOAD", "1"), ("ARETURN",),
            ], "expected a positive config gate and unchanged original loot when disabled")
    return dict(required_field=field[1], gate=list(code[0][1:]), gate_when=True, semantics="append_on_gate")


def resource(release, path):
    require(path in release.data and path not in release.issues, f"missing or malformed loot resource {path}")
    return release.data[path][0]


def survey(release, codec, field, *, record_other=False):
    selected, other = {}, {}
    for name in listed(resource(release, LIST)):
        raw = resource(release, location(name, "loot_modifiers"))
        require(isinstance(raw, dict), f"{name}: unsupported modifier object")
        actual = key(raw.get("type"))
        if actual != codec:
            if record_other:
                other[name] = actual
            continue
        if field not in raw:
            selected[name] = dict(status="required_field_missing", fields=sorted(raw.keys() - {"type", "conditions"}))
            continue
        conditions = raw.get("conditions")
        if (not object_keys(raw, ("type", "conditions", field)) or not isinstance(conditions, list)
                or len(conditions) != 1 or not object_keys(conditions[0], ("condition", "loot_table_id"))
                or conditions[0]["condition"] != "neoforge:loot_table_id"):
            selected[name] = dict(status="unsupported_definition")
            continue
        selected[name] = dict(status="required_field_matches_review_only", table=key(raw[field]),
                              target=key(conditions[0]["loot_table_id"]))
    return selected, other


def audit(consumer_jar, provider_jar, policy):
    require(object_keys(policy, ("consumer", "provider", "codec")), "expected a pinned provider review policy")
    consumer_pin, provider_pin, codec = (policy[k] for k in ("consumer", "provider", "codec"))
    require(object_keys(codec, ("id", "entrypoint", "registry", "implementation")), "expected one selected loot codec")
    owners = [codec[k] for k in ("entrypoint", "registry", "implementation")]
    require(all(isinstance(s, str) and len(s) <= 256 and OWNER.fullmatch(s) for s in owners),
            "expected bounded provider class names")
    capture = SelectedClasses(*owners)
    consumer, metadata = identity(consumer_jar, consumer_pin)
    provider, _ = identity(provider_jar, provider_pin, visit=capture)
    provider_id = provider_pin["id"]
    codec_id = key(codec["id"])
    require(codec_id.split(":")[0] == provider_id, "codec namespace does not belong to the pinned provider")
    required = dependency(consumer_pin, provider_pin, metadata)
    rows = capture.methods()
    register, supplier = registration(rows, provider_id, codec_id, codec["registry"], codec["implementation"])
    entry = lifecycle(rows, codec["entrypoint"], provider_id, register)
    contract = codec_body(rows, supplier)
    field = contract["required_field"]
    require(("class", contract["gate"][0] + ".class") in provider.hashes,
            "the Boolean gate is not owned by this release")
    cases, other = survey(consumer, codec_id, field, record_other=True)
    controls, _ = survey(provider, codec_id, field)
    require(cases and controls and all(row["status"] == "required_field_matches_review_only" for row in controls.values()),
            "expected release-owned controls using the decoded provider field")
    return dict(provider_range=required, register=list(register), constructor=entry,
                contract=contract, consumer=cases, other_codecs_review_only=other, provider_controls=controls)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("consumer", type=Path)
    parser.add_argument("provider", type=Path)
    parser.add_argument("receipt", type=Path)
    parser.add_argument("--check", action="store_true", help="fail if exact review evidence changed or is missing")
    args = parser.parse_args()
    try:
        path = safe_path(args.receipt)
        require(path.stat().st_size <= 128 << 10, "oversized provider review receipt")
        spec, _ = decode(path.read_bytes(), path)
        require(object_keys(spec, ("format", "policy"), ("expected",)) and type(spec["format"]) is int
                and spec["format"] == 1, "unsupported provider review receipt")
        actual = audit(args.consumer, args.provider, spec["policy"])
        if args.check:
            require(json.dumps(spec.get("expected"), sort_keys=True) == json.dumps(actual, sort_keys=True),
                    "review changed additive codec provenance or JSON field results")
            mismatches = sum(row["status"] == "required_field_missing" for row in actual["consumer"].values())
            print(f"{mismatches} missing required keys; {len(actual['provider_controls'])} provider controls; "
                  f"{len(actual['other_codecs_review_only'])} other codec definitions under review; nothing lowered")
        else:
            print(json.dumps(actual, indent=2))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
