"""Release-verified flight meshes for Alex's Mobs 1.22.9, 4733c6f9."""
import json
import math
from pathlib import Path
import re

PREFIX = "assets/alexsmobs/"
JAVA = Path("src/main/java/com/github/alexthe666/alexsmobs/client/render")
FLIGHTS = {
    "ice_shard": (
        "IceShard",
        "a50169397ae1fadaa87f049b23a9765c2ab57b19",
        "9e04acdf6cd5b44415740e5f35f577460c0b977f",
    ),
    "hemolymph": (
        "Hemolymph",
        "7fc7ccfd851e8ce49927a66a7161413793af28fe",
        "343d8320815e7ec71f90d61543bf4e49743f6625",
    ),
}


def flight_mesh(kind, java):
    # The reviewed Java source emits two end faces and one blade four
    # times, rotating X by another 90 degrees before each blade.
    calls = re.findall(r"this\.drawVertex\(([^()]*)\);", java)
    if len(calls) != 12:
        raise ValueError("unexpected vertex program")
    points = []
    for call in calls:
        args = [v.strip() for v in call.split(",")]
        if len(args) != 12:
            raise ValueError("unexpected vertex signature")
        point = [float(v.rstrip("FfDd")) for v in args[3:8]]
        if not all(math.isfinite(v) for v in point):
            raise ValueError("nonfinite vertex")
        points.append(point)

    def face(start, angle):
        c, s = math.cos(angle), math.sin(angle)
        result = []
        for x, y, z, u, v in points[start:start + 4]:
            # ProjectileRigRendererMixin applies (+X,-Y,-Z) and follows
            # client motion. Convert the release's +X forward axis to -Z.
            yy, zz = y * c - z * s, y * s + z * c
            result.append([round(-zz, 8), round(-yy, 8), 4 - x, u, v])
        return result

    faces = [face(0, math.pi / 4), face(4, math.pi / 4)]
    faces.extend(face(8, math.pi / 4 + i * math.pi / 2) for i in range(1, 5))
    return {
        "version": 1,
        "coordinates": "citadel_model_pixels_radians",
        "texture_size": [32, 32],
        "textures": [f"alexsmobs:textures/entity/{kind}.png"],
        "scale": 0.9,  # release 0.05625 blocks per model pixel, times 16
        "parts": [{
            "name": "flight",
            "pivot": [0, 0, 0],
            "rotation": [0, 0, 0],
            "cubes": [],
            "faces": faces,
        }],
        "keyframes": {},
    }


def stage_arrow_flights(source, output, source_root, checked_java, read_asset, git_blob_id):
    root = source_root.resolve(strict=True)
    pending = {}
    for kind, (cls, java_id, png_id) in FLIGHTS.items():
        path = PREFIX + f"textures/entity/{kind}.png"
        renderer = root / JAVA / f"Render{cls}.java"
        # Preserve unrelated, intentionally narrow existing staging fixtures.
        if path not in source.NameToInfo and not renderer.exists():
            continue
        renderer = renderer.resolve(strict=True)
        if not renderer.is_relative_to(root):
            raise ValueError("renderer escaped supplied checkout")
        java = checked_java(renderer, java_id)
        png = read_asset(source, path)
        if git_blob_id(png) != png_id:
            raise ValueError(f"wrong release texture: {path}")
        output.getinfo(path)
        target = PREFIX + f"moddedmc/mob_models/{kind}.json"
        if target in source.NameToInfo or target in output.NameToInfo:
            raise ValueError(f"duplicate flight rig: {target}")
        pending[target] = json.dumps(flight_mesh(kind, java), separators=(",", ":"))
    for target, data in pending.items():
        output.writestr(target, data)
