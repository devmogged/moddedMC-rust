"""Convert Create 6.0.10's shaftless flywheel for New Age's miniature display.

The released renderer scales this block model by 0.2. Leave that scale and
rotation to the existing display. Rectangular faces retain their original
geometry and UVs; horizontal triangles/trapezoids become four narrow strips.
"""
import json
from pathlib import Path
import sys
import zipfile

from generate_coil_model import EPS, bounds, corners, element, rectangular_face, rotate, uv_face


ANGLES = (0, 45, -45, 22.5, -22.5)
STRIPS = 4


def parse_faces(obj):
    vertices, texcoords, faces = [], [], []
    for line in obj.splitlines():
        parts = line.split()
        if not parts:
            continue
        kind, *args = parts
        if kind == 'v':
            vertices.append(tuple(float(v) * 16 for v in args))
        elif kind == 'vt':
            texcoords.append((float(args[0]) * 16, (1 - float(args[1])) * 16))
        elif kind == 'f':
            indices = [tuple(int(v) - 1 for v in pair.split('/')) for pair in args]
            faces.append(([vertices[v] for v, _, _ in indices], [texcoords[t] for _, t, _ in indices]))
    return faces


def flat_strips(points, uvs):
    if max(p[1] for p in points) - min(p[1] for p in points) > EPS:
        raise ValueError('Non-horizontal residual flywheel face')
    a, b, c = points[:3]
    normal_y = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2])
    direction = 'up' if normal_y > 0 else 'down'
    for angle in ANGLES:
        local = [rotate(p, -angle) for p in points]
        for radial in (0, 2):
            along = 2 - radial
            lo = min(p[radial] for p in local)
            hi = max(p[radial] for p in local)
            if hi - lo < EPS:
                continue
            low = [i for i, p in enumerate(local) if abs(p[radial] - lo) < EPS]
            high = [i for i, p in enumerate(local) if abs(p[radial] - hi) < EPS]
            if len(low) + len(high) != len(local) or not (1 <= len(low) <= 2 and 1 <= len(high) <= 2):
                continue
            low.sort(key=lambda i: local[i][along])
            high.sort(key=lambda i: local[i][along])
            if len(low) == 1:
                low *= 2
            if len(high) == 1:
                high *= 2
            # Released residual faces have constant V along each parallel edge.
            if any(abs(uvs[edge[0]][1] - uvs[edge[1]][1]) > EPS for edge in (low, high)):
                continue
            if abs(uvs[low[0]][1] - uvs[high[0]][1]) < EPS:
                continue
            result = []
            for j in range(STRIPS):
                t0, t1 = j / STRIPS, (j + 1) / STRIPS
                mid = (t0 + t1) / 2
                def blend(x, y, t):
                    return x + (y - x) * t
                edge_min, edge_max = [blend(local[low[i]][along], local[high[i]][along], mid) for i in range(2)]
                u_min, u_max = [blend(uvs[low[i]][0], uvs[high[i]][0], mid) for i in range(2)]
                v_low, v_high = [blend(uvs[low[0]][1], uvs[high[0]][1], t) for t in (t0, t1)]
                mn, mx = [0., a[1], 0.], [0., a[1], 0.]
                mn[radial], mx[radial] = blend(lo, hi, t0), blend(lo, hi, t1)
                mn[along], mx[along] = edge_min, edge_max
                # Assign UVs to actual vanilla corners, not an arbitrary face order.
                uv = [(u_min if abs(p[along] - edge_min) < EPS else u_max,
                       v_low if abs(p[radial] - mn[radial]) < EPS else v_high)
                      for p in corners(mn, mx, direction)]
                result.append(element(mn, mx, angle, {direction: uv_face(uv)}))
            return result
    raise ValueError(f'Cannot convert residual face: {points}')


def convert(obj):
    faces = parse_faces(obj)
    assert len(faces) == 164, 'Unexpected release flywheel topology'
    converted, exact = [], 0
    for points, uvs in faces:
        if len(points) == 4:
            for angle in ANGLES:
                local = [rotate(p, -angle) for p in points]
                lo, hi = bounds(local)
                try:
                    direction, face = rectangular_face(local, uvs, lo, hi)
                except ValueError:
                    continue
                converted.append(element(lo, hi, angle, {direction: face}))
                exact += 1
                break
            else:
                converted.extend(flat_strips(points, uvs))
        elif len(points) == 3:
            converted.extend(flat_strips(points, uvs))
        else:
            raise ValueError('Unexpected polygon')
    assert exact == 132
    assert len(converted) == 132 + (164 - 132) * STRIPS
    assert all(-16 <= v <= 32 for e in converted for v in e['from'] + e['to'])
    return {
        'parent': 'minecraft:block/block',
        'ambientocclusion': False,
        'textures': {'0': 'create:block/flywheel', 'particle': 'create:block/flywheel'},
        'credit': 'Native conversion of Create 6.0.10 shaftless flywheel; horizontal nonrectangular faces approximated',
        'elements': converted,
    }


if __name__ == '__main__':
    with zipfile.ZipFile(sys.argv[1]) as jar:
        model = convert(jar.read('assets/create/models/block/flywheel/flywheel_shaftless.obj').decode())
    target = Path(__file__).parent / 'resources/assets/create_new_age/models/block/stirling_flywheel_native.json'
    target.write_text(json.dumps(model, separators=(',', ':')) + '\n', encoding='utf-8')
