"""Bake Farmer's Delight 1.3.4 rope multipart geometry into static models."""

import copy
import json
from pathlib import Path


ASSETS = Path(__file__).resolve().parents[1] / "resources/assets/farmersdelight"
MODELS = ASSETS / "models/block"
DIRECTIONS = {"north": "east", "east": "south", "south": "west", "west": "north"}
FLAGS = ("north", "east", "south", "west", "tied_to_bell")


def rotate_point(point):
    x, y, z = point
    return [16 - z, y, x]


def rotate_element(element):
    """The released blockstate's clockwise Y rotation, about the block centre."""
    start = rotate_point(element["from"])
    end = rotate_point(element["to"])
    element["from"] = [min(a, b) for a, b in zip(start, end)]
    element["to"] = [max(a, b) for a, b in zip(start, end)]
    if "rotation" in element:
        rotation = element["rotation"]
        assert rotation["angle"] == 0
        rotation["origin"] = rotate_point(rotation["origin"])
    faces = {}
    for direction, face in element["faces"].items():
        if "cullface" in face:
            face["cullface"] = DIRECTIONS.get(face["cullface"], face["cullface"])
        faces[DIRECTIONS.get(direction, direction)] = face
    element["faces"] = faces


def generate():
    parts = json.loads((ASSETS / "blockstates/rope.json").read_text())["multipart"]
    base = json.loads((MODELS / "rope_post.json").read_text())
    for bits in range(1, 32):
        result = copy.deepcopy(base)
        result["elements"] = []
        state = {flag: bool(bits & (1 << i)) for i, flag in enumerate(FLAGS)}
        for part in parts:
            if not all(state[key] == (value == "true") for key, value in part.get("when", {}).items()):
                continue
            spec = part["apply"]
            source = MODELS / (spec["model"].split("/")[-1] + ".json")
            model = json.loads(source.read_text())
            assert model["textures"] == base["textures"]
            assert spec.get("x", 0) == 0 and not spec.get("uvlock", False)
            assert spec.get("y", 0) in (0, 90)
            for element in model["elements"]:
                if spec.get("y") == 90:
                    rotate_element(element)
                result["elements"].append(element)
        path = MODELS / f"rope_connected_{bits:02x}.json"
        path.write_text(json.dumps(result, separators=(",", ":")) + "\n", encoding="utf-8")


if __name__ == "__main__":
    generate()
