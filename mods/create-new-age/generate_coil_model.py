"""Translate the released generator OBJ into vanilla model elements.

The 46 cuboid objects and 16 rectangular tube faces retain their vertex and
texture coordinates. Vanilla elements cannot express the 32 tapered tube
quads; use bounded strips instead of a fictitious cage or a custom OBJ loader.
"""
import itertools
import math


EPS = 0.0002  # Blockbench's exported diagonal vertices have rounded decimals.

# Vanilla FaceInfo vertex order (top-left, bottom-left, bottom-right, top-right).
CORNERS = {
    'down': ((0, 0, 1), (0, 0, 0), (1, 0, 0), (1, 0, 1)),
    'up': ((0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)),
    'north': ((1, 1, 0), (1, 0, 0), (0, 0, 0), (0, 1, 0)),
    'south': ((0, 1, 1), (0, 0, 1), (1, 0, 1), (1, 1, 1)),
    'west': ((0, 1, 0), (0, 0, 0), (0, 0, 1), (0, 1, 1)),
    'east': ((1, 1, 1), (1, 0, 1), (1, 0, 0), (1, 1, 0)),
}


def rotate(p, angle):
    c, s = math.cos(math.radians(angle)), math.sin(math.radians(angle))
    x, y, z = p
    return (8 + c * (x - 8) + s * (z - 8), y, 8 - s * (x - 8) + c * (z - 8))


def close(a, b):
    return all(abs(x - y) < EPS for x, y in zip(a, b))


def bounds(points):
    return tuple(tuple(fn(p[i] for p in points) for i in range(3)) for fn in (min, max))


def corners(lo, hi, direction):
    return [tuple((lo, hi)[bit][i] for i, bit in enumerate(vertex)) for vertex in CORNERS[direction]]


def uv_face(uvs):
    """Preserve UV assignment including mirrored axes and quarter-turns."""
    ul, uh = min(p[0] for p in uvs), max(p[0] for p in uvs)
    vl, vh = min(p[1] for p in uvs), max(p[1] for p in uvs)
    for u0, u1 in ((ul, uh), (uh, ul)):
        for v0, v1 in ((vl, vh), (vh, vl)):
            order = [(u0, v0), (u0, v1), (u1, v1), (u1, v0)]
            for shift in range(4):
                if all(close(a, order[(i + shift) % 4]) for i, a in enumerate(uvs)):
                    result = {'uv': [round(v, 6) for v in (u0, v0, u1, v1)], 'texture': '#0'}
                    if shift:
                        result['rotation'] = shift * 90
                    return result
    raise ValueError(f'Non-rectangular UV assignment: {uvs}')


def element(lo, hi, angle, faces):
    result = {'from': [round(v, 6) for v in lo], 'to': [round(v, 6) for v in hi], 'faces': faces}
    if angle:
        result['rotation'] = {'origin': [8, 8, 8], 'axis': 'y', 'angle': angle}
    return result


def rectangular_face(points, uvs, lo, hi):
    # Check winding too: a plane with coincident opposite faces must retain
    # only the outward-facing quad, not both sides.
    for direction in CORNERS:
        expected = corners(lo, hi, direction)
        for shift in range(4):
            if all(close(expected[i], points[(i + shift) % 4]) for i in range(4)):
                return direction, uv_face([uvs[(i + shift) % 4] for i in range(4)])
    raise ValueError(f'Not a rectangular face: {points}')


def convert_box(faces):
    for angle in (0, 45, -45):
        local = [([rotate(p, -angle) for p in points], uvs) for points, uvs in faces]
        lo, hi = bounds([p for points, _ in local for p in points])
        try:
            result = dict(rectangular_face(points, uvs, lo, hi) for points, uvs in local)
        except ValueError:
            continue
        if len(result) != len(faces):
            raise ValueError('Duplicate cuboid face')
        return element(lo, hi, angle, result)
    raise ValueError('Unsupported cuboid orientation')


def tube_face(points, uvs):
    # Rotate diagonal tube sides into the same local axis as cardinal sides.
    for angle in (0, 45, -45):
        local = [rotate(p, -angle) for p in points]
        lo, hi = bounds(local)
        try:
            direction, face = rectangular_face(local, uvs, lo, hi)
        except ValueError:
            continue
        return [element(lo, hi, angle, {direction: face})], True

    # The remaining quads have two parallel edges at different radii. Work
    # in the local yaw where those edges run along X or Z. Four strips give
    # a small, closed-looking rim/shoulder while retaining its actual extent.
    for angle in (0, 45, -45):
        local = [rotate(p, -angle) for p in points]
        for along in (0, 2):
            radial = 2 - along
            pairs = sorted(range(4), key=lambda i: local[i][radial])
            a, b = pairs[:2], pairs[2:]
            if abs(local[a[0]][radial] - local[a[1]][radial]) > EPS or abs(local[b[0]][radial] - local[b[1]][radial]) > EPS:
                continue
            if abs(local[a[0]][1] - local[a[1]][1]) > EPS or abs(local[b[0]][1] - local[b[1]][1]) > EPS:
                continue
            if abs(local[a[0]][radial] - local[b[0]][radial]) < EPS:
                continue
            a.sort(key=lambda i: local[i][along]); b.sort(key=lambda i: local[i][along])
            if abs(local[a[0]][along] - local[a[1]][along]) < EPS or abs(local[b[0]][along] - local[b[1]][along]) < EPS:
                continue
            # Cross product preserves the released outward normal.
            v = [local[1][i] - local[0][i] for i in range(3)]
            w = [local[2][i] - local[0][i] for i in range(3)]
            normal = (v[1]*w[2]-v[2]*w[1], v[2]*w[0]-v[0]*w[2], v[0]*w[1]-v[1]*w[0])
            if abs(normal[1]) < EPS:
                continue
            top = 'up' if normal[1] > 0 else 'down'
            side = ('east' if normal[0] > 0 else 'west') if radial == 0 else ('south' if normal[2] > 0 else 'north')
            u0, v0 = (min(p[i] for p in uvs) for i in range(2))
            u1, v1 = (max(p[i] for p in uvs) for i in range(2))
            result = []
            for step in range(4):
                t0, t1 = step / 4, (step + 1) / 4
                def interp(i, t):
                    return tuple(local[a[i]][j] + (local[b[i]][j] - local[a[i]][j]) * t for j in range(3))
                strip = [interp(i, t) for i, t in itertools.product(range(2), (t0, t1))]
                low, high = bounds(strip)
                face = {'uv': [round(x, 6) for x in (u0, v0+(v1-v0)*t0, u1, v0+(v1-v0)*t1)], 'texture': '#0'}
                result.append(element(low, high, angle, {top: face, **({side: face} if high[1] - low[1] > EPS else {})}))
            return result, False
    raise ValueError('Unsupported tube face')


def coil_elements(obj):
    vertices, texcoords, objects = [], [], []
    for line in obj.splitlines():
        parts = line.split()
        if not parts:
            continue
        kind, *args = parts
        if kind == 'o':
            objects.append((args[0], []))
        elif kind == 'v':
            vertices.append(tuple(float(v)*16 for v in args))
        elif kind == 'vt':
            texcoords.append((float(args[0])*16, (1-float(args[1]))*16))
        elif kind == 'f':
            indices = [tuple(int(v)-1 for v in pair.split('/')) for pair in args]
            objects[-1][1].append(([vertices[v] for v, _, _ in indices], [texcoords[t] for _, t, _ in indices]))
    assert len(objects) == 47 and objects[0][0] == 'tube', 'Unexpected released OBJ topology'
    elements = []
    exact = 0
    for points, uvs in objects[0][1]:
        converted, rectangular = tube_face(points, uvs)
        exact += rectangular
        elements.extend(converted)
    assert exact == 16 and len(objects[0][1]) == 48
    elements.extend(convert_box(faces) for _, faces in objects[1:])
    assert all(-16 <= v <= 32 for e in elements for v in e['from'] + e['to'])
    return elements
