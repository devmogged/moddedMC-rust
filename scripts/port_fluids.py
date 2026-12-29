"""Generate reviewed native fluid registrations or Registrate tag-and-recipe families."""

import argparse
import json
import math
import re
import zipfile
from pathlib import Path

import port_basin
from port_classfile import builder_call, class_members, straight_line as straight
from port_crafting import item, opening
from port_items import FORGE, PROPS, Registrations, method_groups, property_chain, property_updates, registries
from port_jar import Release, canonical, changed_files, decode, safe_path, sibling_release_path, write_files

OUTPUT = "src/release_fluids.rs"
RULES = "fluids-rules.json"
BUILDER = "com/tterrag/registrate/builders/FluidBuilder"
ENTRY = "com/tterrag/registrate/util/entry/FluidEntry"


def factories(methods):
    """Report straight-line factory candidates. Only an explicit policy admits one."""
    found = {}
    for (owner, name, desc), code in methods.items():
        calls = [(i, op) for i, op in enumerate(code) if op[0] in ("INVOKEVIRTUAL", "INVOKESTATIC")]
        roots = [i for i, op in calls if op[2] == "fluid" and op[3].endswith(f")L{BUILDER};")]
        if not roots:
            continue
        key = f"{owner}#{name}{desc}"
        if (len(roots) != 1 or not desc.endswith(f")L{ENTRY};") or code[-1] != ("ARETURN",)
                or not straight(code)):
            found[key] = {"review": "conditional or composite registration"}
            continue
        chain = [(i, op[2]) for i, op in calls if i > roots[0] and op[1] == BUILDER]
        steps = [step for _, step in chain]
        if (steps[-1:] != ["register"] or code[-2] != ("INVOKEVIRTUAL", BUILDER, "register", f"()L{ENTRY};")
                or any(steps.count(k) != 1 for k in ("source", "block", "bucket", "register"))
                or steps.count("fluidProperties") != 1):
            found[key] = {"review": "incomplete source, block, bucket or property chain"}
            continue
        prop = code[next(i for i, step in chain if step == "fluidProperties") - 1]
        body = methods.get(prop[4:], []) if prop[:1] == ("LAMBDA",) and prop[3:4] == ("STATIC",) else []
        if (len(body) != 6 or body[:2] != [("STATIC",), ("LOAD", "0")]
                or len(body[3]) != 4 or body[3][2] != "blastResistance" or body[4:] != [("POP",), ("RETURN",)]):
            found[key] = {"review": "custom fluid properties"}
            continue
        try:
            resistance = literal_properties(body[2:4], body[3][1])["blast_resistance"]
        except ValueError:
            found[key] = {"review": "custom fluid properties"}
            continue
        textures = [op[1] for op in code[:roots[0]] if op[0] == "STRING"]
        if len(textures) != 2 or not all(re.fullmatch(r"[a-z0-9_-]+(?:/[a-z0-9_-]+)*", t) for t in textures):
            found[key] = {"review": "dynamic fluid textures"}
            continue
        found[key] = dict(textures=textures, resistance=resistance, steps=steps)
    return found


def scan(jar, expected=None):
    reg = Registrations()
    reg.markers = (BUILDER.encode(),)
    release = Release(jar, reg, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during fluid analysis")
    return release, reg, factories(next(method_groups([reg], "--tables")))


def resource(release, files, key):
    if canonical(key) != key or key in release.issues or key not in release.data:
        raise ValueError(f"{key}: missing or ambiguous fluid resource")
    value = release.data[key][0]
    if not isinstance(value, dict):
        raise ValueError(f"{key}: expected an object")
    files[key] = value
    return value


def tag(release, files, kind, key):
    namespace, path = item(key).split(":")
    value = resource(release, files, f"{namespace}/tags/{kind}/{path}.json")
    if (value.keys() - {"replace", "values"} or value.get("replace", False) is not False
            or not isinstance(value.get("values"), list) or not value["values"]):
        raise ValueError(f"{key}: expected a nonempty additive tag")
    return value["values"]


def subgroups(release, files, kind, group):
    required, optional = set(), set()
    prefix = f"#{group}/"
    for entry in tag(release, files, kind, group):
        target = required
        if isinstance(entry, dict) and entry.keys() == {"id", "required"} and entry["required"] is False:
            entry, target = entry["id"], optional
        if (not isinstance(entry, str) or not entry.startswith(prefix)
                or not re.fullmatch("[a-z0-9_-]+", entry[len(prefix):])
                or entry[len(prefix):] in required | optional):
            raise ValueError(f"{group}: ambiguous nested tag {entry!r}")
        target.add(entry[len(prefix):])
    return required, optional


def mixing_pair(release, files, source, rules):
    """Match a forward and heated inverse recipe, including the input tag's actual member."""
    namespace, path = source.split(":")

    def recipe(direction):
        key = f"{namespace}/recipe/mixing/{path}_from_{direction}.json"
        value = resource(release, files, key).copy()
        if value.pop("fabric:load_conditions", []) != rules["enabled_conditions"]:
            raise ValueError(f"{key}: review changed recipe conditions")
        result = port_basin.normalize(value, inline_bucket=rules["bucket"])
        if result["type"] != "create:mixing":
            raise ValueError(f"{key}: expected mixing")
        files[key] = result
        return result

    forward, inverse = recipe("item"), recipe("fluid")
    inputs, products = forward["ingredients"], forward["results"]
    if (len(inputs) != 2 or not isinstance(inputs[0], dict) or inputs[0].keys() != {"tag"} or len(products) != 1
            or products[0].get("id") != source or products[0].keys() != {"id", "amount"}
            or inputs[1] != dict(type="fluid_stack", fluid=rules["solvent"], amount=products[0]["amount"])
            or forward.get("heat_requirement", "none") != "none"
            or inverse.get("heat_requirement") != "heated"
            or inverse["ingredients"] != [dict(type="fluid_stack", fluid=source, amount=products[0]["amount"])]
            or len(inverse["results"]) != 1 or inverse["results"][0].keys() != {"id"}):
        raise ValueError(f"{source}: expected a reversible mixing pair")
    solid = inverse["results"][0]["id"]
    members = tag(release, files, "item", inputs[0]["tag"])
    if members not in ([solid], [dict(id=solid, required=False)]):
        raise ValueError(f"{source}: input tag does not match solid result")
    return inputs[0]["tag"], solid


def select(jar, policy, *, expected=None):
    if isinstance(policy, dict) and policy.keys() == {"native"}:
        native = policy["native"]
        return select_native_jar(jar, native, expected)
    release, reg, candidates = scan(jar, expected)
    return select_family(release, reg, candidates, policy)


def select_family(release, reg, candidates, policy):
    if (not isinstance(policy, dict)
            or policy.keys() - {"factory", "helpers", "source", "fluids", "buckets", "mixing", "dye_tint"}
            or type(policy.get("dye_tint", False)) is not bool
            or not all(isinstance(policy.get(k), str) for k in ("factory", "source", "fluids", "buckets"))
            or policy["source"].count("{variant}") != 1
            or not isinstance(policy.get("helpers"), list)
            or not all(isinstance(k, str) for k in policy["helpers"])):
        raise ValueError("expected a reviewed fluid factory, helpers and tag groups")
    factory = candidates.get(policy["factory"])
    if not factory or "review" in factory:
        raise ValueError("missing or unsupported fluid factory")
    evidence = {}
    shadows = class_members(release.hashes).numeric_shadows
    for owner in [policy["factory"].split("#")[0], *policy["helpers"]]:
        digest = release.hashes.get(("class", owner + ".class"))
        if not digest or owner in evidence:
            raise ValueError(f"missing or duplicate fluid helper {owner}")
        # The selected factory/helper receipt describes only the base class.
        if owner in shadows:
            raise ValueError(f"review version-specific fluid factory/helper {owner}")
        evidence[owner] = digest
    if "mixing" in policy:
        rules = policy["mixing"]
        if (not isinstance(rules, dict) or rules.keys() != {"bucket", "solvent", "enabled_conditions"}
                or not isinstance(rules["enabled_conditions"], list)
                or not all(isinstance(c, dict) for c in rules["enabled_conditions"])):
            raise ValueError("expected reviewed mixing units, solvent and enabled conditions")
        item(rules["solvent"])
    files, pairs, examples = {}, {}, {}
    fluids, buckets = policy["fluids"], policy["buckets"]
    names, skipped = subgroups(release, files, "fluid", fluids)
    if not names or (names, skipped) != subgroups(release, files, "item", buckets):
        raise ValueError("inconsistent fluid and bucket families")
    tints = {}
    if policy.get("dye_tint"):
        colors = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/dye_colors.json"
        if not colors.is_file():
            raise ValueError("target Minecraft dye colors are unavailable")
        tints = {v["name"]: v["texture_diffuse_color"] for v in json.loads(colors.read_bytes())}
        if names != tints.keys():
            raise ValueError("review differences from target Minecraft dye colors")
    for name in sorted(names):
        values = tag(release, files, "fluid", f"{fluids}/{name}")
        bucket = tag(release, files, "item", f"{buckets}/{name}")
        if len(values) != 2 or len(bucket) != 1:
            raise ValueError(f"{name}: expected a single source, flow and bucket")
        namespace, path = item(bucket[0]).split(":")
        if not path.endswith("_bucket") or "/" in path:
            raise ValueError(f"{name}: unsupported bucket naming")
        base = path.removesuffix("_bucket")
        source, flow = f"{namespace}:{base}", f"{namespace}:flowing_{base}"
        label = reg.labels.get(namespace, {}).get(f"item.{namespace}.{path}")
        if (source != policy["source"].replace("{variant}", name)
                or {item(v) for v in values} != {source, flow} or source in pairs
                or not isinstance(label, str) or not label.isprintable() or not 1 <= len(label) <= 128
                or bucket[0] not in reg.models):
            raise ValueError(f"{name}: missing or ambiguous fluid, bucket, model or label")
        pairs[source] = dict(flow=flow, bucket=bucket[0], label=label, variant=name, tint=tints.get(name, 0xffffff))
        if "mixing" in policy:
            key, solid = mixing_pair(release, files, source, policy["mixing"])
            examples[key] = solid
    resources = {f"resources/data/{k}": (json.dumps(v, indent=2, ensure_ascii=False) + "\n").encode()
                 for k, v in sorted(files.items())}
    return dict(pairs=pairs, skipped=sorted(skipped), classes=evidence, factory=factory,
                resources=resources, examples=examples)


def scenario(chosen, package):
    if "native_rows" in chosen:
        raise ValueError("native registration tables use the port's existing gameplay scenarios")
    cases = []
    for path, data in chosen["resources"].items():
        if "/recipe/mixing/" in path:
            case = port_basin.case_for(json.loads(data), chosen["examples"], {}, {})
            cases.append(dict(case, path=path))
    if not cases or len(cases) > 4096:
        raise ValueError("select a family with 1 to 4096 mixing recipes")
    lines = [*opening(["create", package]), *port_basin.basin_steps(cases),
             "reject (?i)panicked|trapped|failed to register|dependencies missing|registration failed",
             "bot quit", "stop"]
    return ("\n".join(lines) + "\n").encode()


def check_update(old, new):
    if "native_rows" in old or "native_rows" in new:
        if ("native_rows" not in old or "native_rows" not in new or old["native_abi"] != new["native_abi"]
                or [row[0] for row in old["native_rows"]] != [row[0] for row in new["native_rows"]]):
            raise ValueError("review changed native fluid registration identities or ABI")
        return
    if old["classes"] != new["classes"] or old["factory"] != new["factory"]:
        raise ValueError("review changed fluid factory or helper bytecode")
    if {key: v["variant"] for key, v in old["pairs"].items()} != {key: v["variant"] for key, v in new["pairs"].items()}:
        raise ValueError("review changed fluid or bucket membership")


def summary(chosen):
    if "native_rows" in chosen:
        return dict(registrations=len(chosen["native_rows"]), native_abi=chosen["native_abi"],
                    resources=len(chosen["resources"]))
    return dict(registrations=len(chosen["pairs"]), skipped_optional=chosen["skipped"],
                classes=chosen["classes"], resources=len(chosen["resources"]))


def module(chosen):
    if "native_rows" in chosen:
        return native_module(chosen["native_rows"], chosen["native_abi"], chosen.get("native_buckets"),
                             registration_glue=chosen.get("native_registration_glue", False))
    factory = chosen["factory"]
    lines = ["//! Generated by scripts/port_fluids.py.", "",
             f'pub(crate) const RESISTANCE: f32 = {factory["resistance"]!r};',
             'pub(crate) const TEXTURES: [&str; 2] = [' + ", ".join(json.dumps(t) for t in factory["textures"]) + '];',
             "", "#[rustfmt::skip]", "pub(crate) const FLUIDS: &[(&str, &str, &str, &str, u32)] = &["]
    for source, pair in chosen["pairs"].items():
        parts = [source, pair["flow"], pair["bucket"], pair["label"]]
        fields = ", ".join(json.dumps(s, ensure_ascii=False) for s in parts)
        lines.append(f'    ({fields}, 0x{pair["tint"]:06x}),')
    return ("\n".join([*lines, "];", ""])).encode()


# Native registrations bind tables, not loader execution. Both loader paths use
# the same scalar property reader and generate complete SDK definitions.
NEO_TYPE = "net/neoforged/neoforge/fluids/FluidType"
NEO_PROPERTIES = NEO_TYPE + "$Properties"
NEO_FLOW = "net/neoforged/neoforge/fluids/BaseFlowingFluid"
FORGE_TYPE = "net/minecraftforge/fluids/FluidType"
FORGE_FLOW = "net/minecraftforge/fluids/ForgeFlowingFluid"
FORGE_HOLDER = "Lnet/minecraftforge/registries/RegistryObject;"
SUPPLIER = "()Ljava/util/function/Supplier;"
FORGE_REGISTER = ("INVOKEVIRTUAL", FORGE, "register",
                  "(Ljava/lang/String;Ljava/util/function/Supplier;)" + FORGE_HOLDER)
REGISTRATE_REGISTER = ("INVOKEVIRTUAL", BUILDER, "register", f"()L{ENTRY};")
SETTERS = {
    "density": ("density", "I", -(2**31), 2**31 - 1),
    "viscosity": ("viscosity", "I", 1, 2**32 - 1),
    "explosionResistance": ("blast_resistance", "F", 0, 3.4e38),
    "blastResistance": ("blast_resistance", "F", 0, 3.4e38),
    "levelDecreasePerBlock": ("level_decrease", "I", 1, 8),
    "tickRate": ("tick_delay", "I", 1, 255),
    "slopeFindDistance": ("slope_find_distance", "I", 0, 255),
    "lightLevel": ("type_light", "I", 0, 15),
}
BASE_DEFAULTS = dict(density=1000, viscosity=1000, blast_resistance=100.0, tint_rgb=0xffffff,
                     tick_delay=5, level_decrease=1, slope_find_distance=4, source_conversion=False)


BUCKET_ACTIONS = {"BUCKET_FILL": "fill", "BUCKET_EMPTY": "empty"}
VANILLA_SOUNDS = {
    ("net/minecraft/sounds/SoundEvents", name, "Lnet/minecraft/sounds/SoundEvent;"): id
    for name, id in (
        ("BUCKET_FILL", "minecraft:item.bucket.fill"),
        ("BUCKET_EMPTY", "minecraft:item.bucket.empty"),
        ("BUCKET_FILL_LAVA", "minecraft:item.bucket.fill_lava"),
        ("BUCKET_EMPTY_LAVA", "minecraft:item.bucket.empty_lava"),
    )
}


def sound_setter(value, tail, owner):
    # Loader names are in the descriptor; never mistake an unrelated method
    # or a nonliteral holder projection for a bucket action.
    from port_mob_sounds import HOLDERS, SOUND

    if len(value) != 4 or value[0] != "GETSTATIC":
        return None
    loader, _, metadata = value[1].rpartition("/")
    if metadata != "SoundActions" or loader not in {
            "net/minecraftforge/common", "net/neoforged/neoforge/common"}:
        return None
    if (value[3] != f"L{loader}/SoundAction;" or not tail or len(tail[0]) != 4
            or tail[0][0] != "GETSTATIC"):
        return None
    holder = tail[0][3][1:-1]
    args = f"{value[3]}L{SOUND};"
    if holder in HOLDERS and len(tail) >= 4 and tail[1:3] == [
            ("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"), ("CHECKCAST", SOUND)]:
        index = 3
    elif tail[0][1:] in VANILLA_SOUNDS:
        index = 1
    else:
        return None
    if index >= len(tail) or not builder_call(tail[index], owner, {"sound"}, args):
        return None
    return index + 1, BUCKET_ACTIONS.get(value[2]), tail[0][1:]


def literal_properties(code, owner, *, metadata=False, sound_fields=None):
    """Read literal physics, optionally preserving separately typed bucket action bindings."""
    if len(code) > 64:
        raise ValueError("oversized fluid property chain")
    values = {}
    while code:
        value, *tail = code
        if metadata and len(tail) >= 1 and value[:2] == (
                "GETSTATIC", "net/minecraft/world/level/pathfinder/BlockPathTypes") and builder_call(
                    tail[0], owner, {"pathType", "adjacentPathType"}, value[3]):
            code = tail[1:]
            continue
        if metadata and (binding := sound_setter(value, tail, owner)):
            used, action, field = binding
            if sound_fields is not None and action is not None:
                if action in sound_fields:
                    raise ValueError(f"duplicate bucket {action} sound")
                sound_fields[action] = field
            code = tail[used:]
            continue
        if (not tail or len(tail[0]) != 4 or (rule := SETTERS.get(tail[0][2])) is None
                or not builder_call(tail[0], owner, {tail[0][2]}, rule[1])):
            raise ValueError("unsupported fluid property setter")
        field, kind, low, high = rule
        if len(value) != 2 or value[0] != ("INT" if kind == "I" else "FLOAT") or field in values:
            raise ValueError(f"{field}: computed or duplicate fluid property")
        scalar = int(value[1]) if kind == "I" else float(value[1])
        if not low <= scalar <= high:
            raise ValueError(f"{field}: unsupported fluid property")
        values[field] = scalar
        code = tail[1:]
    return values


def project_bucket_sounds(fields, aliases, verify=lambda _: True):
    # A JVM field name is not a sound ID. Resolve the actual registry factory.
    sounds = {}
    for action, field in fields.items():
        if not (key := VANILLA_SOUNDS.get(field) or aliases.get(field)) or (
                not key.startswith("minecraft:") and not verify(key)):
            raise ValueError(f"unresolved bucket {action} sound {field[0]}#{field[1]}")
        sounds[action] = item(key)
    return sounds


def assignments(methods):
    """Index isolated straight-line assignments, refusing duplicate ownership."""
    fields = {}
    for code in methods.values():
        linear = straight(code)
        start = 1
        for i, op in enumerate(code[1:], 1):
            if op[0] == "PUTSTATIC":
                key = op[1:]
                fields[key] = code[start:i + 1] if linear and key not in fields else None
                start = i + 1
    return fields


def lambda_target(op):
    if len(op) != 7 or op[0] != "LAMBDA" or not op[2].startswith("()") or op[3] != "STATIC":
        raise ValueError("expected an uncaptured fluid factory")
    return op[4:]


def deferred_binding(fields, key):
    code = fields.get(key)
    if (not code or len(code) != 5 or code[0][0] != "GETSTATIC" or code[0][3] != f"L{FORGE};"
            or code[1][0] != "STRING" or code[2][:3] != ("LAMBDA", "get", SUPPLIER)
            or code[3] != FORGE_REGISTER):
        raise ValueError(f"{key[1]}: unresolved deferred declaration")
    return code[1][1], lambda_target(code[2])


def registrate_native(methods, code, *, sound_fields=None):
    roots = [i for i, op in enumerate(code) if op[0] == "INVOKEVIRTUAL"
             and op[2] in {"fluid", "standardFluid"} and op[3].endswith(f")L{BUILDER};")]
    if (len(roots) != 1 or code[0][0] != "GETSTATIC" or code[1][0] != "STRING"
            or code[-2] != REGISTRATE_REGISTER or code[0][3] != f"L{code[roots[0]][1]};"):
        raise ValueError("unresolved Registrate constructor")
    root = roots[0]
    name = code[1][1]
    strings = [op[1] for op in code[2:root] if op[0] == "STRING"]
    if code[root][2] == "standardFluid" and not strings:
        # The standard named factory's resource conventions are independently
        # checked against the original assets in select_native.
        textures = [f"fluid/{name}_still", f"fluid/{name}_flow"]
    elif code[root][2] == "fluid" and len(strings) == 2:
        textures = strings
    else:
        raise ValueError("computed or ambiguous Registrate textures")
    calls = [(i, op[2]) for i, op in enumerate(code[root+1:-1], root+1)
             if op[:2] == ("INVOKEVIRTUAL", BUILDER)]
    steps = [name for _, name in calls]
    if (set(steps) - {"lang", "tag", "properties", "fluidProperties", "source", "block", "bucket", "register"}
            or steps[-1:] != ["register"]
            or any(steps.count(step) != 1 for step in ("properties", "fluidProperties", "source", "bucket"))):
        raise ValueError("incomplete or custom Registrate fluid chain")
    source = next(i for i, field in calls if field == "source")
    if code[source-1][3:] != ("CONSTRUCTOR", NEO_FLOW + "$Source", "<init>", f"(L{NEO_FLOW}$Properties;)V"):
        raise ValueError("unsupported fluid source constructor")
    props = {}
    for step, owner in (("properties", NEO_PROPERTIES), ("fluidProperties", NEO_FLOW + "$Properties")):
        index = next(i for i, field in calls if field == step)
        key = lambda_target(code[index-1])
        body = methods.get(key, [])
        if (key[2] != f"(L{owner};)V" or body[:2] != [("STATIC",), ("LOAD", "0")]
                or body[-2:] != [("POP",), ("RETURN",)] or not straight(body)):
            raise ValueError("unsupported fluid builder callback")
        props.update(literal_properties(body[2:-2], owner, metadata=owner == NEO_PROPERTIES,
                                        sound_fields=sound_fields))
    return name, f"flowing_{name}", name, name + "_bucket", textures, props


def forge_flow_factory(methods, key, variant):
    kind = FORGE_FLOW + "$" + variant
    props = FORGE_FLOW + "$Properties"
    code = methods.get(key, [])
    if (len(code) != 6 or code[:3] != [("STATIC",), ("NEW", kind), ("DUP",)]
            or code[3][0] != "INVOKESTATIC" or code[3][3] != f"()L{props};"
            or code[4:] != [("INVOKESPECIAL", kind, "<init>", f"(L{props};)V"), ("ARETURN",)]):
        raise ValueError(f"unsupported Forge {variant} constructor")
    return code[3][1:]


def forge_native(methods, fields, key, textures, namespace, *, bucket_items=None, sound_fields=None):
    source, constructor_key = deferred_binding(fields, key)
    flow_props = forge_flow_factory(methods, constructor_key, "Source")
    props = FORGE_FLOW + "$Properties"
    code = methods.get(flow_props, [])
    if (len(code) != 12 or code[:3] != [("STATIC",), ("NEW", props), ("DUP",)]
            or [code[i][0] for i in (3, 4, 5, 7, 9)] != ["GETSTATIC"]*5
            or code[4][1:] != key or code[6] != ("INVOKESPECIAL", props, "<init>",
                                                   "(" + "Ljava/util/function/Supplier;" * 3 + ")V")
            or not builder_call(code[8], props, {"bucket"}, "Ljava/util/function/Supplier;")
            or not builder_call(code[10], props, {"block"}, "Ljava/util/function/Supplier;")
            or code[11] != ("ARETURN",)):
        raise ValueError("unresolved Forge fluid pair, bucket or block relationship")
    flowing, flow_key = deferred_binding(fields, code[5][1:])
    if source == flowing or forge_flow_factory(methods, flow_key, "Flowing") != flow_props:
        raise ValueError("source and flowing variants do not share properties")
    type_name, type_key = deferred_binding(fields, code[3][1:])
    bucket, bucket_factory = deferred_binding(fields, code[7][1:])
    if bucket_items is not None:
        bucket_items[bucket] = deferred_bucket(methods, bucket_factory, key)
    block, _ = deferred_binding(fields, code[9][1:])
    for role, related in (("FLUID", [key, code[5][1:]]), ("ITEM", [code[7][1:]]), ("BLOCK", [code[9][1:]])):
        declaration = registries(methods, role)
        if any(declaration.get(fields[field][0][1:]) != namespace for field in related):
            raise ValueError(f"{source}: mismatched deferred {role.lower()} namespace")
    body = methods.get(type_key, [])
    owner = FORGE_TYPE + "$Properties"
    if (type_name != source or len(body) < 6 or not straight(body)
            or body[:1] != [("STATIC",)] or body[1][0] != "NEW" or body[2] != ("DUP",)
            or body[3] != ("INVOKESTATIC", owner, "create", f"()L{owner};")
            or body[-2:] != [("INVOKESPECIAL", body[1][1], "<init>", f"(L{owner};)V"), ("ARETURN",)]):
        raise ValueError("unresolved Forge fluid type factory")
    return source, flowing, block, bucket, textures, literal_properties(
        body[4:-2], owner, metadata=True, sound_fields=sound_fields)


# ItemBuilder defaults belong to the actual registered bucket, not the fluid source.
BUCKET = "net/minecraft/world/item/BucketItem"
ITEM_BUILDER = "com/tterrag/registrate/builders/ItemBuilder"
OPERATOR = "com/tterrag/registrate/util/nullness/NonNullUnaryOperator"
BIFUNCTION = "com/tterrag/registrate/util/nullness/NonNullBiFunction"


def property_operator(methods, op):
    key = lambda_target(op)
    body = methods.get(key, [])
    if (op[:3] != ("LAMBDA", "apply", f"()L{OPERATOR};") or key[2] != f"(L{PROPS};)L{PROPS};"
            or body[:2] != [("STATIC",), ("LOAD", "0")] or body[-1:] != [("ARETURN",)]):
        raise ValueError("unsupported bucket properties operator")
    return property_updates(body[2:-1], methods, {})


def bucket_library(jar, rule, outer=None):
    """Read only the declared, reviewer-pinned nested builder. Never load mod classes."""
    from port_items import nested_methods

    if not isinstance(rule, dict) or set(rule) not in (set(), {"member", "sha256"},
            {"member", "sha256", "provider", "provider_sha256"}):
        raise ValueError("invalid bucket item library")
    if not rule:
        return None
    if not isinstance(rule["member"], str) or not re.fullmatch(r"META-INF/jarjar/[\w+.-]+\.jar", rule["member"]):
        raise ValueError("invalid nested bucket library name")
    path = sibling_release_path(jar, rule["provider"], rule["provider_sha256"]) if "provider" in rule else jar
    methods = nested_methods(path, rule["member"], BUILDER, expected=rule["sha256"],
                             outer=None if "provider" in rule else outer,
                             outer_sha256=rule.get("provider_sha256"))
    factory = ("LAMBDA", "apply", f"()L{BIFUNCTION};", "CONSTRUCTOR", BUCKET, "<init>",
               f"(Lnet/minecraft/world/level/material/Fluid;L{PROPS};)V")
    delegate = ("INVOKEVIRTUAL", BUILDER, "bucket", f"(L{BIFUNCTION};)L{ITEM_BUILDER};")
    if methods.get((BUILDER, "bucket", f"()L{ITEM_BUILDER};")) != [
            ("INSTANCE",), ("LOAD", "0"), factory, delegate, ("ARETURN",)]:
        raise ValueError("custom default bucket constructor")
    code = methods.get(delegate[1:], [])
    modifiers = [code[i-1] for i, op in enumerate(code) if op == (
        "INVOKEVIRTUAL", ITEM_BUILDER, "properties", f"(L{OPERATOR};)L{ITEM_BUILDER};")]
    if len(modifiers) != 1:
        raise ValueError("ambiguous library bucket properties")
    return property_operator(methods, modifiers[0])


def registrate_bucket(methods, code, defaults):
    from port_registrate import TAG, tag_array
    if defaults is None:
        raise ValueError("Registrate item properties need their exact bucket library")
    components, meat, remainder = defaults
    components = components.copy()
    i = next(i for i, op in enumerate(code) if op[:3] == ("INVOKEVIRTUAL", BUILDER, "bucket"))
    if code[i][3] != f"()L{ITEM_BUILDER};":
        raise ValueError("custom Registrate bucket")
    # After bucket() only a settings operator, literal tags, or a demonstrably
    # dispenser-only post-registration callback may intervene before registration.
    local = code[i-1][1] if code[i-2][0] == "STORE" and code[i-1] == ("LOAD", code[i-2][1]) else None
    tail = code[i+1:-2]
    while tail:
        if tail == [("INVOKEVIRTUAL", ITEM_BUILDER, "build", "()Ljava/lang/Object;"), ("CHECKCAST", BUILDER)] or (
                local is not None and tail == [("INVOKEVIRTUAL", ITEM_BUILDER, "register",
                "()Lcom/tterrag/registrate/util/entry/ItemEntry;"), ("POP",), ("LOAD", local)]):
            return components, meat, remainder
        if len(tail) >= 2 and tail[1] == ("INVOKEVIRTUAL", ITEM_BUILDER, "properties", f"(L{OPERATOR};)L{ITEM_BUILDER};"):
            added, is_meat, replacement = property_operator(methods, tail[0])
            components.update(added)
            meat = meat or is_meat
            remainder = replacement or remainder
            tail = tail[2:]
            continue
        if (end := tag_array(tail,0)) is not None and end < len(tail) and tail[end] == (
                "INVOKEVIRTUAL", ITEM_BUILDER, "tag", f"([{TAG})L{ITEM_BUILDER};"):
            tail = tail[end+1:]
            continue
        consumer = "com/tterrag/registrate/util/nullness/NonNullConsumer"
        if (len(tail) >= 3 and tail[0][:3] == ("LAMBDA", "accept", f"()L{consumer};")
                and tail[1:3] == [("INVOKEVIRTUAL", ITEM_BUILDER, "onRegister",
                    f"(L{consumer};)Lcom/tterrag/registrate/builders/Builder;"), ("CHECKCAST", ITEM_BUILDER)]):
            body = methods.get(lambda_target(tail[0]), [])
            behavior = "net/minecraft/core/dispenser/DispenseItemBehavior"
            if (len(body) == 5 and body[:2] == [("STATIC",), ("LOAD", "0")] and body[2][0] == "GETSTATIC"
                    and body[2][3] == f"L{behavior};" and body[3:] == [("INVOKESTATIC",
                        "net/minecraft/world/level/block/DispenserBlock", "registerBehavior",
                        f"(Lnet/minecraft/world/level/ItemLike;L{behavior};)V"), ("RETURN",)]):
                tail = tail[3:]
                continue
        break
    raise ValueError("unresolved bucket builder or settings mutation")


def deferred_bucket(methods, factory, fluid_key):
    body = methods.get(factory, [])
    if (len(body) < 9 or body[:4] != [("STATIC",), ("NEW", BUCKET), ("DUP",), ("GETSTATIC", *fluid_key)]
            or body[-2:] != [("INVOKESPECIAL", BUCKET, "<init>", f"(Ljava/util/function/Supplier;L{PROPS};)V"), ("ARETURN",)]):
        raise ValueError("custom bucket factory or mismatched fluid source")
    return property_chain(body[4:-2], methods, {})


def select_native(release, reg, methods, policy, *, library=None, sound_catalog=None):
    if (not isinstance(policy, dict)
            or set(policy) - {"bucket_items", "bucket_sounds", "registration_glue"} != {"namespace", "abi", "rows"}
            or type(policy.get("bucket_sounds", False)) is not bool
            or type(policy.get("registration_glue", False)) is not bool
            or policy["abi"] not in (1, 2) or type(policy["abi"]) is not int
            or not isinstance(policy["rows"], list) or not 1 <= len(policy["rows"]) <= 128):
        raise ValueError("expected native namespace, ABI and 1 to 128 reviewed rows")
    if policy.get("registration_glue") and "bucket_items" not in policy:
        raise ValueError("native fluid registration glue requires reviewed bucket items")
    namespace = policy["namespace"]
    if not isinstance(namespace, str) or not re.fullmatch(r"[a-z0-9_.-]+", namespace):
        raise ValueError("expected a single native namespace")
    fields = assignments(methods)
    buckets = {} if "bucket_items" in policy else None
    output = []
    resources, sounds = {}, {}
    taken = set()
    for row in policy["rows"]:
        if (not isinstance(row, dict) or row.keys() - {"field", "textures", "label", "placement"}
                or not isinstance(row.get("field"), str)
                or not re.fullmatch(r"[a-zA-Z0-9_/$]+#[a-zA-Z0-9_]+", row["field"])):
            raise ValueError("expected a reviewed Java field")
        owner, field = row["field"].split("#")
        registrate = fields.get((owner, field, f"L{ENTRY};"))
        forge_key = (owner, field, FORGE_HOLDER)
        forge = fields.get(forge_key)
        if bool(registrate) == bool(forge) or (policy["abi"] == 1 and "placement" in row):
            raise ValueError(f"{field}: missing or ambiguous declaration or unsupported placement")
        sound_fields = {} if policy.get("bucket_sounds", False) else None
        if registrate:
            if "textures" in row:
                raise ValueError(f"{field}: unexpected Registrate texture override")
            source, flowing, block, bucket, textures, props = registrate_native(
                methods, registrate, sound_fields=sound_fields)
            if buckets is not None:
                buckets[bucket] = registrate_bucket(methods, registrate, library)
        else:
            source, flowing, block, bucket, textures, props = forge_native(
                methods, fields, forge_key, row.get("textures"), namespace,
                bucket_items=buckets, sound_fields=sound_fields)
        if not isinstance(textures, list) or len(textures) != 2 or not all(isinstance(path, str) for path in textures):
            raise ValueError("expected still/flow texture identifiers, not asset bytes")
        ids = [item(f"{namespace}:{key}") for key in (source, flowing, block, bucket, *textures)]
        if set(ids[:2]) & taken:
            raise ValueError(f"{source}: ambiguous source/flow membership")
        taken.update(ids[:2])
        release_label = reg.labels.get(namespace, {}).get(f"item.{namespace}.{bucket}")
        label = row.get("label", release_label)
        if (any(not isinstance(name, str) or not name.isprintable() or not 1 <= len(name) <= 128
                for name in (release_label, label)) or ids[3] not in reg.models):
            raise ValueError(f"{bucket}: missing label or bucket model")
        required = [f"blockstates/{block}.json", *(f"textures/{p}.png" for p in textures)]
        if any(("assets", f"assets/{namespace}/{path}") not in release.hashes for path in required):
            raise ValueError(f"{field}: blockstate or fluid texture reference not found in release")
        placement = row.get("placement", {})
        if (not isinstance(placement, dict) or placement.keys() - {"light_level", "fall_distance_modifier", "can_drown"}
                or ("light_level" in placement and (type(placement["light_level"]) is not int
                    or not 0 <= placement["light_level"] <= 15))
                or ("fall_distance_modifier" in placement and (type(placement["fall_distance_modifier"]) not in {int,float}
                    or not math.isfinite(placement["fall_distance_modifier"])
                    or not 0 <= placement["fall_distance_modifier"] <= 1))
                or ("can_drown" in placement and type(placement["can_drown"]) is not bool)):
            raise ValueError("invalid native placement projection")
        if sound_fields is not None:
            if sound_catalog is None:
                raise ValueError("expected exact release sound bindings")
            aliases, verify = sound_catalog
            actions = project_bucket_sounds(sound_fields, aliases, verify)
            resources[f"resources/data/{namespace}/fluid_transfer_sound/{source}.json"] = (
                json.dumps(actions, indent=2, sort_keys=True) + "\n").encode()
            sounds[ids[0]] = actions
        type_light = props.pop("type_light", 0)
        base = BASE_DEFAULTS | props
        v2 = {"light_level": type_light, "fall_distance_modifier": 1.0, "can_drown": False} | placement
        output.append((ids, label, base, v2))
    specs = None
    if buckets is not None:
        specs = {}
        for ids, label, _, _ in output:
            key = ids[3]
            components, _, remainder = buckets[key.split(":")[1]]
            if key in specs:
                raise ValueError("ambiguous bucket item registration")
            specs[key] = dict(label=label, model=key.replace(":", ":item/"), components=components,
                              crafting_remainder=remainder)
    result = dict(native_rows=output, native_abi=policy["abi"], native_buckets=specs,
                  resources=resources, native_sounds=sounds)
    if policy.get("registration_glue"):
        result["native_registration_glue"] = True
    return result


def native_module(rows, abi, buckets=None, *, registration_glue=False):
    if (type(registration_glue) is not bool or registration_glue
            and (type(abi) is not int or abi not in (1, 2) or not isinstance(buckets, dict)
                 or not rows or len(buckets) != len(rows)
                 or set(buckets) != {ids[3] for ids, _, _, _ in rows})):
        raise ValueError("native fluid registration glue requires an exact ABI and complete bucket items")
    v2 = abi == 2
    definition = "NativeFluidDefinition" + ("V2" if v2 else "")
    imports = (["use moddedmc_api::fluid_world::{NativeFluidDefinition, NativeFluidProperties};"] if not v2 else
               ["use moddedmc_api::fluid_world::{",
                "    NativeFluidDefinitionV2, NativeFluidProperties, NativeFluidPropertiesV2,", "};"])
    row_type = f"{definition}<'static>" if buckets is not None else f"({definition}<'static>, &str, &str, &str)"
    lines = ["//! Generated by scripts/port_fluids.py. Does not include release assets.", "", *imports, "",
             "#[rustfmt::skip]",
             f"pub(crate) const RELEASE_FLUIDS: [{row_type}; {len(rows)}] = ["]
    for ids, label, base, placement in rows:
        prefix = "" if buckets is not None else "("
        lines += [f"    {prefix}{definition} {{", *(f"        {key}: {json.dumps(value, ensure_ascii=False)},"
                   for key, value in zip(("source", "flowing", "block", "bucket", "still_texture", "flow_texture"), ids, strict=True))]
        if v2:
            lines += ["        properties: NativeFluidPropertiesV2 {", "            base: NativeFluidProperties {"]
        else:
            lines += ["        properties: NativeFluidProperties {"]
        spaces = " " * (16 if v2 else 12)
        for key, value in base.items():
            lines.append(f"{spaces}{key}: {json.dumps(value)},")
        if v2:
            lines += ["            },"]
            for key, value in placement.items():
                lines.append(f"            {key}: {json.dumps(float(value) if key == 'fall_distance_modifier' else value)},")
            lines += ["            can_push_entity: true,", "            can_swim: true,",
                      "            experience_vaporize_on_placement: false,"]
        lines += ["        },"]
        if v2:
            lines += ["        placement: None,"]
        if buckets is not None:
            lines.append("    },")
            continue
        namespace, bucket_path = ids[3].split(":")
        model = f"{namespace}:item/{bucket_path}"
        lines.append('    }, ' + ', '.join(json.dumps(v, ensure_ascii=False) for v in (bucket_path, model, label)) + '),')
    lines += ["];", ""]
    if buckets is not None:
        import port_native
        lines.extend((port_native.module(buckets, suffix="_bucket_items").decode().rstrip(), ""))
    if registration_glue:
        # Opt-in native lifecycle glue, not another source of fluid properties.
        # Preserve existing bucket-first registration and ABI-specific backend.
        require = "require_placement" if v2 else "require_native"
        lines += ["", "pub(crate) fn register_native_fluids(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {",
                  f"    let fluids = moddedmc_api::fluid_world::{require}()",
                  "        .map_err(|_| RegistrationError::InvalidDefinition)?;",
                  "    register_bucket_items(registry)?;",
                  "    for fluid in RELEASE_FLUIDS {",
                  "        fluids.register(registry, fluid)?;",
                  "    }", "    Ok(())", "}", ""]
    return "\n".join(lines).encode()


def read_native(jar, expected=None):
    reg = Registrations()
    reg.markers = (*reg.markers, BUILDER.encode(), FORGE_FLOW.encode())
    release = Release(jar, reg, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during native fluid analysis")
    return release, reg, next(method_groups([reg], "--tables"))


def select_native_jar(jar, policy, expected):
    release, reg, methods = read_native(jar, expected)
    library = bucket_library(jar, policy["bucket_items"], release) if "bucket_items" in policy else None
    sound_catalog = None
    if policy.get("bucket_sounds", False):
        import port_mob_sounds as voices

        visitor = voices.VoiceMethods()
        sound_release = Release(jar, visitor)
        if sound_release.sha256 != release.sha256:
            raise ValueError("release changed during sound analysis")
        sound_methods, = method_groups([visitor], "--mob-sounds")
        sound_catalog = (voices.registrations(sound_methods),
                         lambda sound: voices.available(sound, visitor.events, sound_release.hashes))
    return select_native(release, reg, methods, policy, library=library, sound_catalog=sound_catalog)


def native_candidates(methods):
    """Find fields that already fit the native emitter, before choosing policy or assets."""
    fields = assignments(methods)
    result = {}
    deferred = registries(methods, "FLUID")
    for key, code in fields.items():
        if not code:
            continue
        try:
            if code[-2] == REGISTRATE_REGISTER:
                source, flowing, *_ = registrate_native(methods, code)
                style = "registrate"
            elif code[-2] == FORGE_REGISTER and (namespace := deferred.get(code[0][1:])):
                _, constructor = deferred_binding(fields, key)
                if methods.get(constructor, [])[:2] != [("STATIC",), ("NEW", FORGE_FLOW + "$Source")]:
                    continue
                source, flowing, *_ = forge_native(methods, fields, key, None, namespace)
                style = "forge"
            else:
                continue
        except ValueError:
            continue
        result[f"{key[0]}#{key[1]}"] = dict(loader=style, source=source, flowing=flowing)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path)
    parser.add_argument("--against", type=Path, help="verify guarded generated output against this prior release")
    parser.add_argument("--scenario", type=Path, help="generate powered basin tests for every reviewed pair")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
        if not args.port:
            if args.write or args.check or args.scenario or args.against:
                parser.error("--write, --check, --against and --scenario need a reviewed --port")
            release, _, methods = read_native(args.jar)
            print(json.dumps(dict(sha256=release.sha256, factories=factories(methods),
                                  native_candidates=native_candidates(methods)), sort_keys=True))
            return 0
        rules = safe_path(args.port / RULES)
        policy = decode(rules.read_bytes(), rules)[0]
        chosen = select(args.jar, policy)
        files = {args.port / OUTPUT: module(chosen)}
        files.update((args.port / k, v) for k, v in chosen["resources"].items())
        prior = {}
        if chosen.get("native_sounds"):
            import port_mob_sounds
            nonvanilla = {
                fluid: {action: key for action, key in profile.items() if not key.startswith("minecraft:")}
                for fluid, profile in chosen["native_sounds"].items()
            }
            catalogs = port_mob_sounds.catalogs(args.port, nonvanilla)
            # The shared allowlist change is strictly additive, not a generated-file replacement.
            prior.update((path, path.read_bytes()) for path in catalogs if path.exists())
            files.update(catalogs)
        if args.against:
            before = select(args.against, policy)
            check_update(before, chosen)
            prior = {args.port / OUTPUT: module(before)}
            prior.update((args.port / k, v) for k, v in before["resources"].items())
        changes = changed_files(files, prior, args.write)
        if args.scenario:
            path = safe_path(args.scenario)
            if path.exists() or path.absolute() in {p.absolute() for p in files}:
                raise ValueError(f"{path}: choose a new scenario path")
            if args.check and changes:
                raise ValueError("check failed, fix generated files before creating a scenario")
            write_files({path: scenario(chosen, args.port.name)})
        if args.write:
            write_files(changes)
        print(json.dumps(dict(summary(chosen), changed=bool(changes)), sort_keys=True))
        return int(args.check and bool(changes))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
