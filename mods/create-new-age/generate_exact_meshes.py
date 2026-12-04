"""Generate companion display meshes from the two pinned release OBJs.

The vanilla models remain fallbacks. Companion displays use block units
relative to their center, with the released UVs and polygon winding.
"""
import argparse
import json
import math
from pathlib import Path
import zipfile

from generate_stirling_flywheel import parse_faces


def mesh(obj, texture, expected_faces, expected_triangles):
    faces = parse_faces(obj)
    assert len(faces) == expected_faces
    assert sum(len(points) == 3 for points, _ in faces) == expected_triangles
    quads = []
    for points, uvs in faces:
        assert len(points) in (3, 4)
        quad = [[*(v / 16 - 0.5 for v in point), *(v / 16 for v in uv)]
                for point, uv in zip(points, uvs)]
        assert all(math.isfinite(v) for vertex in quad for v in vertex)
        a, b, c = quad[:3]
        u = [b[i] - a[i] for i in range(3)]
        v = [c[i] - a[i] for i in range(3)]
        normal = [u[1]*v[2]-u[2]*v[1], u[2]*v[0]-u[0]*v[2], u[0]*v[1]-u[1]*v[0]]
        assert any(abs(n) > 1e-10 for n in normal)
        if len(quad) == 3:
            quad.append(quad[-1][:])
        quads.append(quad)
    return {'version': 1, 'layers': [{'texture': texture, 'quads': quads}]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('new_age_jar', type=Path)
    parser.add_argument('create_jar', type=Path)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    with zipfile.ZipFile(args.new_age_jar) as jar:
        coil = mesh(jar.read('assets/create_new_age/models/block/generator_coil/generator_coil.obj').decode(),
                    'create_new_age:textures/block/generator_coil.png', 284, 0)
    with zipfile.ZipFile(args.create_jar) as jar:
        wheel = mesh(jar.read('assets/create/models/block/flywheel/flywheel_shaftless.obj').decode(),
                     'create:textures/block/flywheel.png', 164, 16)
    root = Path(__file__).parent / 'resources/assets/create_new_age/moddedmc/meshes/moddedmc'
    targets = [(root / f'display/generator_coil/{i}.json', coil) for i in range(3)]
    targets.append((root / 'parts/stirling/flywheel.json', wheel))
    for target, descriptor in targets:
        data = json.dumps(descriptor, separators=(',', ':')) + '\n'
        if args.check:
            assert target.read_text(encoding='utf-8') == data, target
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(data, encoding='utf-8')
        print(f'{target.name}: {len(descriptor["layers"][0]["quads"])} faces')


if __name__ == '__main__':
    main()
