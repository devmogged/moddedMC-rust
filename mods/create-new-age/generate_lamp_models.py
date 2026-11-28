"""Flatten released lamp-post multipart models for the host's single-model states.

Usage: py -3 mods/create-new-age/generate_lamp_models.py path/to/exact-release.jar
Original model credit and BSD-3-Clause license retained in the crate.
"""
import copy
import json
from pathlib import Path
import sys
import zipfile

ROOT = Path(__file__).parent / "resources"
DIR = "assets/create_new_age/models/block/lamp_post"
RING = ["north", "east", "south", "west"]


def rotate(point, steps):
    x, y, z = point
    for _ in range(steps):
        x, z = 16 - z, x
    return [x, y, z]


def arm(elements, steps):
    result = copy.deepcopy(elements)
    for e in result:
        a, b = rotate(e["from"], steps), rotate(e["to"], steps)
        e["from"], e["to"] = list(map(min, zip(a,b))), list(map(max, zip(a,b)))
        r = e.get("rotation")
        if r:
            r["origin"] = rotate(r["origin"], steps)
            if r["axis"] == "x":
                r["axis"] = "z" if steps % 2 else "x"
                if steps >= 2:
                    r["angle"] = -r["angle"]
        faces = {}
        for name, face in e["faces"].items():
            if name in RING:
                name = RING[(RING.index(name) + steps) % 4]
            else:
                rotation = (face.get("rotation",0) + (steps if name == "up" else -steps) * 90) % 360
                if rotation:
                    face["rotation"] = rotation
                else:
                    face.pop("rotation", None)
            faces[name] = face
        e["faces"] = faces
    return result


with zipfile.ZipFile(sys.argv[1]) as jar:
    parts = {name:json.loads(jar.read(f"{DIR}/{name}.json")) for name in ("pole","top","bottom","center","side")}
    for mask in range(64):
        if mask & 60 and mask & 1:
            continue
        model = copy.deepcopy(parts["pole"])
        if mask & 2:
            model["elements"] += parts["top"]["elements"]
        if mask & 60:
            model["elements"] += parts["center"]["elements"]
        elif mask & 1:
            model["elements"] += parts["bottom"]["elements"]
        for bit, steps in [(4,0),(8,2),(16,3),(32,1)]:
            if mask & bit:
                model["elements"] += arm(parts["side"]["elements"],steps)
        dest = ROOT / DIR / f"native_{mask}.json"
        dest.parent.mkdir(parents=True,exist_ok=True)
        dest.write_text(json.dumps(model,separators=(",",":"))+"\n",encoding="utf-8")
    for name in ("recipe/shaped/lamp_post.json","loot_table/blocks/lamp_post.json"):
        path = "data/create_new_age/" + name
        dest = ROOT / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(jar.read(path))
