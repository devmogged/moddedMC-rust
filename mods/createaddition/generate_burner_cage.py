"""Convert the released Create cage into vanilla one-face model elements.

The original OBJ and texture stay in the local 6.0.10 jar. Every released
quad is rectangular in a cardinal frame or a single 45-degree rotation.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
from zipfile import ZipFile


SOURCE = 'assets/create/models/block/blaze_burner/blaze_cage.obj'
SOURCE_HASH = 'ee15560be369d21289943a051f67adbafcd58e2feaf12ee5dc235464437d48f5'
OUTPUT = Path(__file__).parent / 'resources/assets/createaddition/models/block/liquid_burner/cage.json'
EPS = 0.00001
CORNERS = {
    'down': ((0, 0, 1), (0, 0, 0), (1, 0, 0), (1, 0, 1)),
    'up': ((0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)),
    'north': ((1, 1, 0), (1, 0, 0), (0, 0, 0), (0, 1, 0)),
    'south': ((0, 1, 1), (0, 0, 1), (1, 0, 1), (1, 1, 1)),
    'west': ((0, 1, 0), (0, 0, 0), (0, 0, 1), (0, 1, 1)),
    'east': ((1, 1, 1), (1, 0, 1), (1, 0, 0), (1, 1, 0)),
}


def close(a, b):
    return all(abs(x - y) < EPS for x, y in zip(a, b))


def rotate(point, axis, angle):
    x, y, z = (p - 8 for p in point)
    c, s = math.cos(math.radians(angle)), math.sin(math.radians(angle))
    if axis == 'x':
        p = (x, c*y-s*z, s*y+c*z)
    elif axis == 'y':
        p = (c*x+s*z, y, -s*x+c*z)
    else:
        p = (c*x-s*y, s*x+c*y, z)
    return tuple(v+8 for v in p)


def corners(lo, hi, face):
    return [tuple((lo, hi)[bit][i] for i, bit in enumerate(vertex)) for vertex in CORNERS[face]]


def uv_face(uvs):
    ul, uh = min(p[0] for p in uvs), max(p[0] for p in uvs)
    vl, vh = min(p[1] for p in uvs), max(p[1] for p in uvs)
    for u0, u1 in ((ul, uh), (uh, ul)):
        for v0, v1 in ((vl, vh), (vh, vl)):
            order = [(u0, v0), (u0, v1), (u1, v1), (u1, v0)]
            for shift in range(4):
                if all(close(a, order[(i+shift) % 4]) for i, a in enumerate(uvs)):
                    face = {'uv': [u0, v0, u1, v1], 'texture': '#cage'}
                    if shift:
                        face['rotation'] = shift*90
                    return face
    raise ValueError(f'Non-rectangular UV assignment: {uvs}')


def convert_face(points, uvs):
    for axis, angle in [('y', 0)] + [(axis, angle) for axis in 'xyz' for angle in (45, -45)]:
        local = [rotate(p, axis, -angle) for p in points]
        lo, hi = [[fn(p[i] for p in local) for i in range(3)] for fn in (min, max)]
        if sum(abs(a-b) < EPS for a, b in zip(lo, hi)) != 1:
            continue
        for direction in CORNERS:
            expected = corners(lo, hi, direction)
            for shift in range(4):
                if not all(close(p, local[(i+shift) % 4]) for i, p in enumerate(expected)):
                    continue
                face = uv_face([uvs[(i+shift) % 4] for i in range(4)])
                result = {'from': [round(v, 6) for v in lo], 'to': [round(v, 6) for v in hi],
                          'faces': {direction: face}}
                if angle:
                    result['rotation'] = {'origin': [8, 8, 8], 'axis': axis, 'angle': angle}
                return result
    raise ValueError(f'Unsupported released cage quad: {points}')


def read_faces(obj):
    vertices, texcoords, faces = [], [], []
    for line in obj.splitlines():
        words = line.split()
        if not words:
            continue
        kind, *args = words
        if kind == 'v':
            vertices.append(tuple(float(v)*16 for v in args))
        elif kind == 'vt':
            texcoords.append((float(args[0])*16, (1-float(args[1]))*16))
        elif kind == 'f':
            indices = [tuple(int(v)-1 for v in pair.split('/')) for pair in args]
            if len(indices) != 4:
                raise ValueError('Expected a quad')
            faces.append(([vertices[v] for v, _, _ in indices], [texcoords[t] for _, t, _ in indices]))
    if len(faces) != 38:
        raise ValueError(f'Unexpected released cage face count: {len(faces)}')
    return faces


def model_from_jar(jar):
    with ZipFile(jar) as archive:
        obj = archive.read(SOURCE)
    if hashlib.sha256(obj).hexdigest() != SOURCE_HASH:
        raise ValueError('Expected the exact Create 6.0.10 cage OBJ')
    faces = read_faces(obj.decode('utf-8'))
    elements = [convert_face(points, uv) for points, uv in faces]
    return {'credit': 'Vanilla planar-element conversion of Create 6.0.10 blaze_cage.obj.',
            'parent': 'minecraft:block/block',
            'textures': {'cage': 'create:block/blaze_heater_brazier', 'particle': 'create:block/dark_metal_block'},
            'elements': elements}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('jar', type=Path)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    model = model_from_jar(args.jar)
    data = json.dumps(model, indent=2) + '\n'
    if args.check:
        if OUTPUT.read_text(encoding='utf-8') != data:
            raise SystemExit('Generated cage differs')
    else:
        OUTPUT.write_text(data, encoding='utf-8')
    print(f'{len(model["elements"])} released cage quads converted')


if __name__ == '__main__':
    main()
