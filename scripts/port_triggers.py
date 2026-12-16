"""Generate reviewed advancement criteria and their native trigger registrations."""

import argparse
import json
import re
import sys
import zipfile
from pathlib import Path

import port_features
from port_crafting import item
from port_jar import CONDITIONS, Release, canonical, changed_files, decode, lang, safe_path, write_files

RULES = "trigger-rules.json"
OUTPUT = "src/release_triggers.rs"


def target(value, trigger, stat, labels):
    fields = {"criteria", "requirements", "display", "parent", "sends_telemetry_event"}
    if (not isinstance(value, dict) or value.keys() - fields - CONDITIONS
            or not isinstance(value.get("criteria"), dict) or len(value["criteria"]) != 1
            or type(value.get("sends_telemetry_event", False)) is not bool):
        raise ValueError("expected a single criterion without rewards or extra fields")
    key, criterion = next(iter(value["criteria"].items()))
    if (not re.fullmatch("[a-zA-Z0-9_.-]+", key) or value.get("requirements", [[key]]) != [[key]]
            or not isinstance(criterion, dict) or criterion.get("trigger") != trigger):
        raise ValueError("review changed criterion or trigger")
    if stat:
        condition = criterion.get("conditions")
        if (criterion.keys() != {"trigger", "conditions"} or not isinstance(condition, dict)
                or condition.keys() != {"type", "bounds", "value"} or condition["type"] != "minecraft:custom"
                or condition["value"] != stat or not isinstance(condition["bounds"], dict)):
            raise ValueError("review custom stat binding")
        bounds = condition["bounds"]
        if (not bounds or bounds.keys() - {"min", "max"}
                or any(type(n) is not int or not 0 <= n <= 2**31 - 1 for n in bounds.values())
                or bounds.get("min", 0) > bounds.get("max", 2**31 - 1)):
            raise ValueError("invalid inclusive stat bounds")
        criterion = dict(criterion, trigger=stat)
    elif criterion.keys() != {"trigger"}:
        raise ValueError("expected an event without arguments")
    result = {k: v for k, v in value.items() if k in fields}
    result["criteria"] = {key: criterion}
    if "display" in result:
        display = result["display"]
        if not isinstance(display, dict) or not isinstance(display.get("icon"), dict):
            raise ValueError("review advancement display")
        icon = display["icon"]
        if (icon.keys() not in ({"id"}, {"item"}, {"item", "nbt"})
                or "nbt" in icon and icon["nbt"] != "{Damage:0}"):
            raise ValueError("review non-default icon components")
        display = dict(display, icon={"id": item(icon.get("id", icon.get("item")))})
        for field in ("title", "description"):
            component = display.get(field)
            if isinstance(component, dict) and "translate" in component and "fallback" not in component:
                key = component["translate"]
                if not isinstance(key, str) or not isinstance(labels.get(key), str):
                    raise ValueError(f"missing or ambiguous translation {key!r}")
                display[field] = dict(component, fallback=labels[key])
        result["display"] = display
    return result


def generate(jar, port, *, digest=None, peers=None):
    policy = decode(safe_path(port / RULES).read_bytes(), RULES)[0]
    if not isinstance(policy, dict) or not policy:
        raise ValueError(f"expected named trigger bindings in {RULES}")
    labels = {}

    def visit(kind, path, raw):
        if kind == "assets" and re.fullmatch(r"assets/[^/]+/lang/en_us\.json", path):
            labels[path.split("/")[1]] = lang(raw, path)

    release = Release(jar, visit, normalize=False)
    if digest and digest != release.sha256:
        raise ValueError("release changed during trigger analysis")
    features = None
    files, ids, stats, disabled, parents = {}, {}, set(), [], {}
    for name, rule in sorted(policy.items()):
        if not re.fullmatch("[A-Z][A-Z_0-9]*", name):
            raise ValueError(f"invalid Rust trigger name {name!r}")
        if isinstance(rule, str):
            rule = dict(advancement=rule, trigger=rule)
        if (not isinstance(rule, dict) or not {"advancement", "trigger"} <= rule.keys()
                or rule.keys() - {"advancement", "trigger", "stat", "feature"}):
            raise ValueError(f"invalid trigger binding for {name}")
        advancement, trigger = item(rule["advancement"]), item(rule["trigger"])
        stat = item(rule["stat"]) if "stat" in rule else None
        feature = item(rule["feature"]) if "feature" in rule else None
        native = stat or trigger
        namespace = advancement.split(":")[0]
        if namespace == "minecraft" or native.split(":")[0] != namespace or native in ids.values():
            raise ValueError(f"expected distinct native triggers in the advancement namespace for {name}")
        ids[name] = native
        if stat:
            stats.add(name)
        path = canonical(advancement.replace(":", "/advancement/", 1) + ".json")
        output = port / "resources/data" / path
        if path in release.issues or path not in release.data or output in files:
            raise ValueError(f"missing, duplicate or invalid advancement {path}")
        value = release.data[path][0]
        try:
            normalized = target(value, trigger, stat, labels.get(namespace, {}))
            if bool(value.keys() & CONDITIONS) != bool(feature):
                raise ValueError("review added or removed feature condition")
            if feature:
                if features is None:
                    features = port_features.bindings(release, port, peers)
                if feature not in features:
                    raise ValueError(f"missing reviewed feature {feature}")
                node = port_features.condition(value, {feature: features[feature]})
                if not node or node[0] != "config":
                    raise ValueError("expected a reviewed native config switch")
                disabled.append((node[1], path.replace("/", ":", 1)))
            if "parent" in normalized:
                parents[path] = canonical(item(normalized["parent"]).replace(":", "/advancement/", 1) + ".json")
        except ValueError as error:
            raise ValueError(f"{path}: {error}") from error
        files[output] = (json.dumps(normalized, ensure_ascii=False, indent=2) + "\n").encode()
    for child in parents:
        seen = set()
        while child in parents:
            if child in seen:
                raise ValueError(f"cyclic advancement parent {child}")
            seen.add(child)
            child = parents[child]
        path = port / "resources/data" / child
        if path not in files and not safe_path(path).is_file():
            raise ValueError(f"missing advancement parent {child}")
    lines = ["//! Generated by scripts/port_triggers.py from reviewed release criteria.",
             "use moddedmc_api::{RegistrationError, Registry, mobs::Mobs};", ""]
    for name, key in ids.items():
        declaration = f'pub(super) const {name}: &str = "{key}";'
        lines.append(declaration if len(declaration) <= 100 else declaration.replace(" = ", " =\n    "))
    lines.extend(["", "#[rustfmt::skip]",
                  "pub(super) fn register(registry: &mut Registry<'_>, mobs: &Mobs) -> Result<(), RegistrationError> {"])
    for name in ids:
        lines.append(f"    mobs.register_criterion_trigger(registry, {name})?;")
        if name in stats:
            lines.append(f"    mobs.register_custom_stat(registry, {name})?;")
    for module, path in disabled:
        lines.extend([f"    if !crate::{module}::enabled() {{",
                      "        moddedmc_api::resources::require().map_err(|_| RegistrationError::InvalidDefinition)?",
                      f'            .disable_pack_resource(registry, "{path}")?;', "    }"])
    files[port / OUTPUT] = "\n".join([*lines, "    Ok(())", "}", ""]).encode()
    return files


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, required=True)
    parser.add_argument("--against", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args(argv)
    try:
        files = generate(args.jar, args.port)
        old = generate(args.against, args.port) if args.against else {}
        changes = changed_files(files, old, args.write)
        if args.write:
            write_files(changes)
        print(f"{len(files) - 1} reviewed advancements, {len(changes)} changed files")
        return int(args.check and bool(changes))
    except (ValueError, OSError, zipfile.BadZipFile) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
