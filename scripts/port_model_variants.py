"""Audit ordinary Java blockstate model lists without admitting runtime content."""

import argparse
import json
import re
from types import SimpleNamespace
from zipfile import BadZipFile, ZipFile

from port_blocks import valid_model
from port_jar import MAX_MEMBER, decode, identifier

RESOURCE = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")


def resource_id(name):
    return bool(RESOURCE.fullmatch(name) and all(identifier(part) for part in name.split(":")[1].split("/")))


def audit_state(reg, raw, name):
    """Keep source order for weighted choice; never feed these rows to native generation."""
    value, _ = decode(raw, name)
    if not isinstance(value, dict) or set(value) != {"variants"}:
        raise ValueError(f"{name}: not an ordinary variants blockstate")
    variants = value["variants"]
    if not isinstance(variants, dict) or not variants:
        raise ValueError(f"{name}: empty or invalid variants")
    result = []
    for props, entry in variants.items():
        options = entry if isinstance(entry, list) else [entry]
        if not options:
            raise ValueError(f"{name}[{props}]: empty model choices")
        choices = []
        total = 0
        for option in options:
            if not isinstance(option, dict):
                raise ValueError(f"{name}[{props}]: invalid model choice")
            model = {key: value for key, value in option.items() if key != "weight"}
            weight = option.get("weight", 1)
            if type(weight) is not int or not 1 <= weight <= 2**31 - 1 - total:
                raise ValueError(f"{name}[{props}]: invalid or overflowing model weight")
            if not valid_model(reg, model):
                raise ValueError(f"{name}[{props}]: invalid or unresolved model")
            total += weight
            choices.append(dict(model=model["model"], x=model.get("x", 0), y=model.get("y", 0),
                                uvlock=model.get("uvlock", False), weight=weight))
        classification = "weighted-review-only" if len(choices) > 1 else "singleton-observed"
        result.append(dict(properties=props, classification=classification, choices=choices))
    return result


def audit_jar(path, names):
    if any(not resource_id(name) for name in names):
        raise ValueError("invalid block ID")
    with ZipFile(path) as jar:
        states = {}
        models = set()
        wanted = {f"assets/{ns}/blockstates/{name}.json": key
                  for key in names for ns, name in [key.split(":")]}
        for entry in jar.infolist():
            asset = entry.filename
            if asset in wanted:
                if asset in states or entry.file_size > MAX_MEMBER:
                    raise ValueError(f"duplicate or oversized blockstate: {asset}")
                states[asset] = entry
            elif match := re.fullmatch(r"assets/([a-z0-9_.-]+)/models/(block/.+)\.json", asset):
                model = f"{match[1]}:{match[2]}"
                if model in models or entry.file_size > MAX_MEMBER:
                    raise ValueError(f"duplicate or oversized block model: {asset}")
                models.add(model)
        reg = SimpleNamespace(block_models=models)
        return {key: audit_state(reg, jar.read(states[asset]), key)
                for asset, key in wanted.items() if asset in states}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar")
    parser.add_argument("blocks", nargs="+", metavar="namespace:block")
    args = parser.parse_args()
    try:
        evidence = audit_jar(args.jar, args.blocks)
        if missing := set(args.blocks) - evidence.keys():
            raise ValueError(f"missing blockstates: {', '.join(sorted(missing))}")
    except (ValueError, OSError, BadZipFile) as error:
        parser.error(str(error))
    print(json.dumps(evidence, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
