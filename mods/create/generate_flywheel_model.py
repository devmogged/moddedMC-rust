"""Bake Create 6.0.10's released flywheel for the stock client."""
import argparse
import json
import math
from pathlib import Path
import runpy
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
PREFIX = "assets/create/models/block/flywheel/"
MODEL = ROOT / "resources" / PREFIX
CAGE = runpy.run_path(str(ROOT.parent / "createaddition/generate_burner_cage.py"))
CONVERT = CAGE["convert_face"]
CONVERT.__globals__["EPS"] = 0.0001


def blend(a, b, t):
    return tuple(x + (y - x) * t for x, y in zip(a, b))


def strips(points, uvs):
    # The original end faces are triangles and trapezoids. A stock model
    # represents those faces with narrow, nonoverlapping rectangular strips.
    y = points[0][1]
    if any(abs(p[1] - y) > 0.0001 for p in points):
        raise ValueError(f"Expected a planar flywheel end face: {points}")
    bounds = [(min(p[i] for p in points), max(p[i] for p in points)) for i in (0, 2)]
    axis = min(range(2), key=lambda k: bounds[k][1] - bounds[k][0]) * 2
    across = 2 - axis
    start, end = bounds[axis // 2]
    steps = math.ceil((end - start) * 2)
    clockwise = sum(a[0] * b[2] - b[0] * a[2] for a, b in zip(points, points[1:] + points[:1]))
    direction = "down" if clockwise > 0 else "up"
    edges = list(zip(points, points[1:] + points[:1], uvs, uvs[1:] + uvs[:1]))
    for step in range(steps):
        lo = start + (end - start) * step / steps
        hi = start + (end - start) * (step + 1) / steps
        center = (lo + hi) / 2
        hits = []
        for a, b, ua, ub in edges:
            if min(a[axis], b[axis]) <= center < max(a[axis], b[axis]):
                t = (center - a[axis]) / (b[axis] - a[axis])
                hits.append((blend(a, b, t)[across], blend(ua, ub, t)))
        if len(hits) != 2:
            raise ValueError(f"Expected two flywheel strip edges: {hits}")
        (lower, uv_low), (upper, uv_high) = sorted(hits)
        a = [0, y, 0]
        b = [0, y, 0]
        a[axis], b[axis] = lo, hi
        a[across], b[across] = lower, upper
        corners = CAGE["corners"](a, b, direction)

        # Project the strip onto the interpolated source UVs. Both long sides
        # use the same sample along the narrow axis to avoid UV seams.
        mapped = [uv_low if corner[across] == lower else uv_high for corner in corners]
        u0, v0 = mapped[0]
        u1, v1 = mapped[2]
        span_u = abs(u1 - u0)
        span_v = abs(v1 - v0)
        if span_u >= span_v:
            v0, v1 = min(v0, v1), max(v0, v1)
        else:
            u0, u1 = min(u0, u1), max(u0, u1)
        uv = [u0, v0, u1, v1]
        rotation = 90 if corners[0][across] == corners[1][across] and span_v > span_u else 0
        if corners[0][across] != corners[1][across] and span_u >= span_v:
            rotation = 90
        face = {"uv": [round(x, 5) for x in uv]}
        if rotation:
            face["rotation"] = rotation
        yield {"from": [round(x, 6) for x in a], "to": [round(x, 6) for x in b], "faces": {direction: face}}


def bake(archive):
    points, uvs, baked = [], [], []
    source = archive.read(PREFIX + "flywheel.obj").decode()
    texture = None
    for line in source.splitlines():
        words = line.split()
        if not words:
            continue
        kind, *args = words
        if kind == "v":
            points.append(tuple(float(x) * 16 for x in args))
        elif kind == "vt":
            uvs.append((float(args[0]) * 16, (1 - float(args[1])) * 16))
        elif kind == "usemtl":
            texture = {"m_0": "#0", "m_1": "#1", "m_2": "#2"}[args[0]]
        elif kind == "f":
            indices = [tuple(int(x) - 1 for x in vertex.split("/")) for vertex in args]
            position = [points[v] for v, _, _ in indices]
            texcoord = [uvs[t] for _, t, _ in indices]
            try:
                elements = [CONVERT(position, texcoord)] if len(position) == 4 else strips(position, texcoord)
            except ValueError:
                elements = strips(position, texcoord)
            for element in elements:
                for face in element["faces"].values():
                    face["texture"] = texture
                baked.append(element)
    model = json.loads(archive.read(PREFIX + "flywheel.json"))
    model["display"] = json.loads(archive.read(PREFIX + "item.json"))["display"]
    return model, baked


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    with ZipFile(args.jar) as archive:
        fields, elements = bake(archive)
    data = json.dumps(fields, indent=2)[:-2] + ',\n  "elements": [\n'
    data += ",\n".join("    " + json.dumps(element) for element in elements) + "\n  ]\n}\n"
    output = MODEL / "flywheel.json"
    if args.check:
        if output.read_text(encoding="utf-8") != data:
            raise SystemExit(f"Generated model differs from {output}")
    else:
        MODEL.mkdir(parents=True, exist_ok=True)
        output.write_text(data, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
