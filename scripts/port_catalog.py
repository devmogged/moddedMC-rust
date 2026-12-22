"""Build and exercise the companion's Creative tab for generated native packages."""

import argparse
import hashlib
import json
import re
import zipfile
from collections import defaultdict
from pathlib import Path

from port_jar import identifier, write_files

SCENARIO = "client-creative.txt"


def files(port, report):
    """List generated registrations in declaration order within each group."""
    paths = defaultdict(list)
    eggs = [species["egg"]["id"] for species in report.get("creatures", {}).values() if "egg" in species]
    for key in [*report["blocks"], *report["items"], *eggs]:
        namespace, path = key.split(":", 1)
        if not identifier(namespace) or namespace == "minecraft":
            raise ValueError(f"invalid catalog namespace {namespace!r}")
        paths[namespace].append(path)
    report["catalogs"] = {ns: len(entries) for ns, entries in paths.items()}
    result = {}
    for ns, entries in paths.items():
        raw = (json.dumps(entries, indent=2) + "\n").encode()
        if len(raw) > 512 * 1024:
            raise ValueError(f"creative catalog for {ns} exceeds 512 KiB")
        result[port / f"resources/assets/{ns}/moddedmc/creative.json"] = raw
    return result


def entries(generated, dependencies):
    paths = {}
    for path, raw in generated.items():
        if path.parts[-5:-3] == ("resources", "assets") and path.parts[-2:] == ("moddedmc", "creative.json"):
            namespace = path.parts[-3]
            if namespace in paths:
                raise ValueError(f"duplicate creative catalog for {namespace}")
            paths[namespace] = json.loads(raw)
    if not paths:
        return None
    native = {}
    for dependency in dependencies.values():
        with zipfile.ZipFile(dependency.source_path) as jar:
            for name in jar.namelist():
                parts = name.split("/")
                if len(parts) != 4 or parts[0] != "assets" or parts[2:] != ["moddedmc", "creative.json"]:
                    continue
                if parts[1] in paths or parts[1] in native:
                    raise ValueError(f"duplicate creative catalog for {parts[1]}")
                entries = json.loads(jar.read(name))
                if not isinstance(entries, list):
                    raise ValueError(f"invalid creative catalog in {dependency.source_path}")
                native[parts[1]] = len(entries)
    if sum(map(len, paths.values())) + sum(native.values()) > 4096:
        raise ValueError("split the pack at 4096 creative entries")
    if native:
        # Native catalogs can include component variants and conditional items.
        # Their final order must come from a separate fixture.
        return None
    # The host traverses namespaces in sorted order and keeps each catalog's order.
    return [f"{ns}:{name}" for ns in sorted(paths) for name in paths[ns]]


def samples(names, blocks):
    """State zero can use either a baked model or an overflow display, depending on the pack."""
    selected = {}
    for key, block in sorted(blocks.items()):
        ns, path = key.split(":")
        kind = block["kind"]
        for _, model, _, _ in block["variants"]:
            owner, location = model.split(":")
            if f"assets/{owner}/models/{location}.json" not in names:
                raise ValueError(f"missing packaged model {model} for {key}")
        props, model, _, _ = block["variants"][0]
        if kind in ("slab", "stairs"):
            props += ",waterlogged=false"
        display = f"moddedmc/display/{path}/0"
        if kind == "wall":
            display = f"moddedmc/multipart/{path}"
        overlay = f"assets/{ns}/items/{display}.json" in names
        if kind == "wall" and not overlay:
            raise ValueError(f"missing multipart display for {key}")
        state = f"{key}[{props}]" if props else key
        selected.setdefault((kind, overlay), dict(state=state, model=f"{ns}:{display}" if overlay else model,
                                                  display=overlay))
    return list(selected.values())


def capture(run, directory, models, report):
    packs = list((run / "cache/moddedmc").glob("resource-pack-*.zip"))
    if len(packs) != 1:
        raise ValueError("expected one resource pack from the final generated gameplay run")
    with zipfile.ZipFile(packs[0]) as pack:
        names = set(pack.namelist())
        namespaces = {key.split(":")[0] for key in models}
        for name in sorted(names):
            parts = name.split("/", 3)
            if (len(parts) == 4 and parts[0] == "assets" and parts[1] in namespaces
                    and parts[2] in {"items", "models"} and name.endswith(".json")
                    and b'"moddedmc:block/placeholder"' in pack.read(name)):
                raise ValueError(f"placeholder in server pack {name}, check local asset dependencies")
    if "assets/moddedmc/moddedmc/creative-v1.bin" not in names:
        raise ValueError("missing Creative catalog in the server resource pack")
    for key in models:
        namespace, path = key.split(":")
        if f"assets/{namespace}/items/{path}.json" not in names:
            raise ValueError(f"missing packaged item definition for {key}")
    chosen = samples(names, report["blocks"])
    raw = scenario(models, chosen)
    write_files({directory / SCENARIO: raw})
    report["client"] = dict(sha256=hashlib.sha256(raw).hexdigest(), entries=len(models), samples=chosen)


def scenario(models, chosen=()):
    places, checks = [], []
    for i, sample in enumerate(chosen):
        x, z = -5 + 2 * (i % 6), 2 * (i // 6)
        places.append(f"cmd setblock {x} 150 {z} {sample['state']}")
        if sample["display"]:
            command = "assert_item_displays"
            assertion = dict(pos=[x, 150, z], model=sample["model"], count=1)
        else:
            command = "assert_model"
            assertion = dict(pos=[x, 150, z], expected=sample["model"])
        checks.append(f"client {command} {json.dumps(assertion)}")
    if chosen:
        places.append("tick 5")
        checks.append('client screenshot {"name":"generated-blocks","hide_hud":true}')
    setup = "".join(line + "\n" for line in places)
    visuals = "".join(line + "\n" for line in checks)
    expect = json.dumps({"pointer": "/creative_tab/models", "equals": models}, separators=(",", ":"))
    return f"""seed 12345
area -6 145 -6 6 158 6
properties gamemode=creative
gamerules deterministic
start
cmd difficulty peaceful
cmd time set noon
cmd weather clear
cmd fill -6 149 -6 6 149 6 minecraft:smooth_stone
cmd fill -6 150 -6 6 155 6 minecraft:air
cmd execute if block 0 149 -5 minecraft:smooth_stone
expect ^Test passed
{setup}client join
client wait_resource_pack {{"required":true,"timeout_ms":60000}}
client camera {{"pos":[0.5,150,-4.5],"yaw":0,"pitch":12}}
client wait_chunks
client-step 10 wait_ticks {{"ticks":10}}
{visuals}client-step 10 open_screen {{"screen":"inventory"}}
client-step 10 wait_ticks {{"ticks":10}}
client read_screen {{"creative_tab":"moddedmc:server_mods"}}
client assert_result {expect}
client close_screen
client assert_no_render_errors
client disconnect
stop
""".encode()


def registration_scenario(archive, digest, namespace):
    """Make an operator registration and client wire-model test, not a Creative UI test."""
    package = archive.stem
    if archive.suffix != ".mmc" or not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("expected a native package named <crate>.mmc")
    if not identifier(namespace) or namespace == "minecraft":
        raise ValueError("expected a non-vanilla namespace")
    if not re.fullmatch(r"[a-fA-F0-9]{64}", digest):
        raise ValueError("expected a complete package SHA-256")
    member = f"assets/{namespace}/moddedmc/creative.json"
    with archive.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != digest.lower():
            raise ValueError("native package SHA-256 differs")
        source.seek(0)
        with zipfile.ZipFile(source) as pack:
            matches = [i for i in pack.infolist() if i.filename == member]
            if len(matches) != 1 or matches[0].file_size > 512 * 1024:
                raise ValueError(f"expected one bounded {member}")
            paths = json.loads(pack.read(matches[0]))
    if not isinstance(paths, list) or not 1 <= len(paths) <= 4096:
        raise ValueError("expected between 1 and 4096 Creative entries")
    seen = set()
    lines = ["# Operator registration/readback only, not obtaining or using the items in Survival.",
             f"mods target/mods/{package}.mmc", "start", "botstart tabqa",
             r"await 100 \[bot\] joined as tabqa", "cmd gamemode creative tabqa"]
    for path in paths:
        if not isinstance(path, str) or not all(identifier(p) for p in path.split("/")):
            raise ValueError("expected plain item paths; component variants require a separate fixture")
        if path in seen:
            raise ValueError(f"duplicate Creative item: {path}")
        seen.add(path)
        item = f"{namespace}:{path}"
        lines.extend([f"cmd item replace entity tabqa hotbar.0 with {item}",
                      f"await-cmd 15 Found 1 matching item && clear tabqa {item} 0",
                      f"bot expect inventory-within 15 slot 36 {item} 1",
                      f"await 20 expect inventory ok slot 36 {re.escape(item)} 1"])
    return ("\n".join([*lines, "bot quit", "stop",
                      r"reject-log (?i)panicked|failed to register|\[bot\] error"]) + "\n").encode()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Generate a headless registration check from a sealed native package")
    parser.add_argument("--mmc", type=Path, required=True)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--namespace", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.output.exists():
            raise ValueError("choose a new output file")
        write_files({args.output: registration_scenario(args.mmc, args.sha256, args.namespace)})
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.exit(1, f"{error}\n")
