"""Join reviewed Registrate fluid factories to paired tags, buckets and mixing recipes."""

import argparse
import json
import re
import zipfile
from pathlib import Path

import port_basin
from port_crafting import item, opening
from port_items import Registrations, method_groups
from port_jar import Release, canonical, changed_files, decode, safe_path, write_files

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
                or any(op[0].startswith(("IF", "GOTO")) or op[0] in ("?", "LOOKUPSWITCH", "TABLESWITCH")
                       for op in code)):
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
        if (len(body) != 6 or body[:2] != [("STATIC",), ("LOAD", "0")] or body[2][0] != "FLOAT"
                or body[3][0] != "INVOKEVIRTUAL" or body[3][2:] != ("blastResistance", f"(F)L{body[3][1]};")
                or body[4:] != [("POP",), ("RETURN",)]):
            found[key] = {"review": "custom fluid properties"}
            continue
        textures = [op[1] for op in code[:roots[0]] if op[0] == "STRING"]
        if len(textures) != 2 or not all(re.fullmatch(r"[a-z0-9_-]+(?:/[a-z0-9_-]+)*", t) for t in textures):
            found[key] = {"review": "dynamic fluid textures"}
            continue
        resistance = float(body[2][1])
        if not 0 <= resistance <= 3.4e38:
            raise ValueError("invalid fluid blast resistance")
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
    for owner in [policy["factory"].split("#")[0], *policy["helpers"]]:
        digest = release.hashes.get(("class", owner + ".class"))
        if not digest or owner in evidence:
            raise ValueError(f"missing or duplicate fluid helper {owner}")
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
    if old["classes"] != new["classes"] or old["factory"] != new["factory"]:
        raise ValueError("review changed fluid factory or helper bytecode")
    if {key: v["variant"] for key, v in old["pairs"].items()} != {key: v["variant"] for key, v in new["pairs"].items()}:
        raise ValueError("review changed fluid or bucket membership")


def summary(chosen):
    return dict(registrations=len(chosen["pairs"]), skipped_optional=chosen["skipped"],
                classes=chosen["classes"], resources=len(chosen["resources"]))


def module(chosen):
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path)
    parser.add_argument("--scenario", type=Path, help="generate powered basin tests for every reviewed pair")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
        if not args.port:
            if args.write or args.check or args.scenario:
                parser.error("--write, --check and --scenario need a reviewed --port")
            release, _, rows = scan(args.jar)
            print(json.dumps(dict(sha256=release.sha256, factories=rows), sort_keys=True))
            return 0
        rules = safe_path(args.port / RULES)
        chosen = select(args.jar, decode(rules.read_bytes(), rules)[0])
        files = {args.port / OUTPUT: module(chosen)}
        files.update((args.port / k, v) for k, v in chosen["resources"].items())
        changes = changed_files(files, {}, args.write)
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
