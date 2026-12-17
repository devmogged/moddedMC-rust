"""Generate a separate Fortune I upper-bound trial, never a test of default drop rates."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import zipfile

import port_board
import port_crafting
import port_jar


def upper_bound(value, tags):
    """Project the expected count only. The .mmc keeps its actual chance data."""
    if not isinstance(value.get("group", ""), str):
        raise ValueError("expected a cutting group name")
    results = value.get("result")
    if not isinstance(results, list) or not 1 <= len(results) <= 4:
        raise ValueError("expected one to four cutting results")
    chances, projected = [], []
    for row in results:
        if not isinstance(row, dict):
            raise ValueError("expected a cutting result")
        chance = row.get("chance", 1)
        if type(chance) not in (int, float) or not 0 < chance <= 1:
            raise ValueError("expected a cutting chance in (0, 1]")
        chances.append(chance)
        projected.append(dict(row, chance=1))
    case = port_board.case_for(dict(value, result=projected), tags, {})
    return dict(case, chances=chances)


def explicit_items(spec):
    """Only flat literal alternatives; no tag expansion or Java predicates."""
    result = set()
    for choice in spec if isinstance(spec, list) else [spec]:
        if isinstance(choice, dict) and choice.keys() == {"item"}:
            choice = choice["item"]
        if isinstance(choice, str) and not choice.startswith("#"):
            result.add(port_crafting.item(choice))
    return result


def examples(source, tags, provider=None):
    # Neither the drop nor the board records a recipe ID. Refuse ambiguous
    # examples, including a competing ordinary recipe in the loaded provider.
    seen, cases, conditional, ordinary = {}, [], [], []
    provider_conditional, candidates, conditional_pairs = [], [], []
    for release in ([provider, source] if provider else [source]):
        for path, (value, _) in sorted(release.data.items()):
            if path.split("/")[1] != "recipe":
                continue
            if path in release.issues or not isinstance(value, dict):
                raise ValueError(f"{path}: unresolved recipe")
            if value.get("type") != port_board.TYPE:
                continue
            if value.keys() & port_jar.CONDITIONS:
                (conditional if release is source else provider_conditional).append(path)
                inputs = value.get("ingredients")
                if isinstance(inputs, list) and len(inputs) == 1:
                    conditional_pairs.append((path, explicit_items(inputs[0]), explicit_items(value.get("tool"))))
                continue
            try:
                case = upper_bound(value, tags)
            except ValueError as error:
                raise ValueError(f"{path}: {error}") from error
            pair = case["input"], case["tool"]
            if pair in seen:
                raise ValueError(f"{path}: shared cutting input and tool with {seen[pair]}")
            seen[pair] = path
            record = dict(path=path, **case)
            candidates.append((record,
                               explicit_items(value["ingredients"][0]) | {case["input"]},
                               explicit_items(value["tool"]) | {case["tool"]}))
            if release is source:
                if min(case["chances"]) < 1:
                    cases.append(record)
                else:
                    ordinary.append(path)
    if not cases:
        raise ValueError("no unconditional chance outputs; use the ordinary --board check")
    for case in cases:
        for path, inputs, tools in conditional_pairs:
            if case["input"] in inputs and case["tool"] in tools:
                raise ValueError(f"{case['path']}: possible conditional cutting collision with {path}")
        for candidate, inputs, tools in candidates:
            if candidate is not case and case["input"] in inputs and case["tool"] in tools:
                raise ValueError(f"{case['path']}: shared cutting input and tool with {candidate['path']}")
    return dict(cases=cases, ordinary=ordinary, conditional=conditional,
                provider_conditional=provider_conditional)


def generate(args):
    root = Path(__file__).resolve().parents[1]
    fd = root / "mods/farmersdelight"
    fixture = port_jar.safe_path(root / "tests/fixtures/farmersdelight-release-config/common.json")
    config = fixture.read_bytes()
    settings, _ = port_jar.decode(config, fixture)
    bonus = settings["crafting"]["cuttingBoardFortuneBonus"]
    if type(bonus) not in (int, float) or bonus != 1:
        raise ValueError("expected cuttingBoardFortuneBonus=1 in the release fixture")
    output = port_jar.safe_path(args.out.absolute())
    if output.suffix != ".txt" or not output.is_relative_to(root / "cache") or output.exists():
        raise ValueError("choose a new .txt under cache/")
    if bool(args.addon) != bool(args.package) or args.package == "farmersdelight":
        raise ValueError("supply --addon and its distinct --package together")
    steps = port_crafting.opening(["farmersdelight"] + ([args.package] if args.addon else []))
    source_path = Path(os.path.relpath(fixture, output.parent)).as_posix()
    steps.insert(1, f"config-file {source_path} farmersdelight/common.json")
    provider = port_jar.Release(args.provider)
    lock = fd / "module-lock.json"
    pinned, _ = port_jar.decode(lock.read_bytes(), lock)
    if provider.sha256 != pinned["sha256"]:
        raise ValueError("use the pinned Farmer's Delight release")
    source = port_jar.Release(args.addon) if args.addon else provider
    tags = port_crafting.tag_examples(fd, alternatives=True, dependencies=[source])
    overrides = {}
    for assignment in args.ingredient:
        tag, _, example = assignment.partition("=")
        if tag in overrides:
            raise ValueError(f"duplicate tag example: {tag}")
        overrides[port_crafting.item(tag)] = port_crafting.item(example)
    tags.update(overrides)
    result = examples(source, tags, provider if args.addon else None)
    steps.extend(port_board.board_steps(result["cases"], forced_fortune=True))
    steps.extend([r"reject (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit", "stop"])
    raw = ("\n".join(steps) + "\n").encode()
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("xb") as f:
        f.write(raw)
    return dict(result, release_sha256=source.sha256, provider_sha256=provider.sha256,
                fixture_sha256=hashlib.sha256(config).hexdigest(), scenario_sha256=hashlib.sha256(raw).hexdigest(),
                scope="Fortune I, bonus 1.0; excludes conditional recipes, normal odds, abilities and tag variants")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("provider", type=Path, help="pinned Farmer's Delight JAR")
    parser.add_argument("--addon", type=Path, help="optional add-on release JAR")
    parser.add_argument("--package", help="add-on .mmc name without extension")
    parser.add_argument("--ingredient", action="append", default=[], help="tag=item example (repeatable)")
    parser.add_argument("--out", type=Path, required=True, help="new scenario file under cache/")
    try:
        print(json.dumps(generate(parser.parse_args(argv)), indent=2, sort_keys=True))
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
