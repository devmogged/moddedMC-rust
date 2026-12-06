"""Generate the 1.7.3 boiler side tiles and hide joined caps in the stock model."""
import argparse
import json
from pathlib import Path
from zipfile import ZipFile

MODELS = Path(__file__).parent / "resources/assets/railways/models"
TEMPLATE = Path("block/moddedmc/boiler")
# Create's HORIZONTAL_KRYPPERS tile order.
JOINS = {"negative": (3, (0,)), "positive": (2, (16,)), "both": (1, (0, 16))}


def write(path, data):
    path.write_text(json.dumps(data, separators=(",", ":")) + "\n", encoding="utf-8")


def joined_template(root, axis, join):
    tile, hidden = JOINS[join]
    u_tile, v_tile = (tile % 2) * 8, (tile // 2) * 8
    axis_index = 0 if axis == "x" else 2
    body = json.loads((MODELS / TEMPLATE / f"{root}.json").read_bytes())
    visible = []
    for part in body["elements"]:
        face = next(iter(part["faces"].values()))
        if face["texture"] == "#front" and part["from"][axis_index] in hidden:
            continue
        if face["texture"] == "#sides":
            u0, v0, u1, v1 = face["uv"]
            face["uv"] = [u0 / 2 + u_tile, v0 / 2 + v_tile, u1 / 2 + u_tile, v1 / 2 + v_tile]
        visible.append(part)
    body["elements"] = visible
    write(MODELS / TEMPLATE / f"{root}_join_{join}.json", body)


def generate(jar):
    for axis in ("x", "z"):
        for root in (axis, axis + "_raised"):
            for join in JOINS:
                joined_template(root, axis, join)
    with ZipFile(jar) as release:
        paths = set(release.namelist())
        originals = set()
        for path in paths:
            if not path.startswith("assets/railways/blockstates/") or not path.endswith("locometal_boiler.json"):
                continue
            for state in json.loads(release.read(path))["variants"].values():
                originals.add(Path(state["model"].removeprefix("railways:")))
        assert len(originals) == 1536
        for path in sorted(originals):
            base = json.loads((MODELS / path.with_suffix(".json")).read_bytes())
            base["textures"]["sides"] += "_connected"
            texture = base["textures"]["sides"].removeprefix("railways:")
            assert f"assets/railways/textures/{texture}.png" in paths
            parent = base["parent"]
            for join in JOINS:
                base["parent"] = f"{parent}_join_{join}"
                write(MODELS / path.with_name(f"{path.name}_join_{join}.json"), base)
        print(f"12 shared geometry templates and {len(originals) * len(JOINS)} material bindings")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path, help="Steam 'n' Rails 1.7.3 release JAR")
    generate(parser.parse_args().jar)
