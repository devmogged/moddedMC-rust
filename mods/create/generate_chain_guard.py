"""Convert the Create 6.0.10 conveyor partial OBJs into companion display meshes."""
import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

SOURCE = 'assets/create/models/block/chain_conveyor/'
# The released assets are ARR. Never write their converted geometry into the
# tracked resources tree. This local pack is an input to pack-mod -AssetPack.
OUTPUT = Path(__file__).resolve().parents[2] / 'cache/create-chain-meshes.zip'
PREFIX = 'assets/create/moddedmc/meshes/moddedmc/parts/logistics/chain/'
PARTS = {
    'guard': ('conveyor_ports.obj', '59bd9c9887ac7e3c5412581fdf86032d87c91b7293f92a9e022321ac3b4dfe89', {'port': 'conveyor_port'}, 12, 4),
    'wheel': ('conveyor_wheel.obj', 'cad368de465653187947247d46b051c339a6714783a165601b5c3081759900c3', {'casing': 'conveyor_casing'}, 72, 12),
    'shaft': ('conveyor_shaft.obj', '303042a4e511ad642a39bce95ce5d1d0de1b03643b99942551907165ed419707', {'axis': 'axis', 'axis_top': 'axis_top', 'bullwheel': 'bullwheel'}, 7, 0),
}


def descriptor(source, textures, expected_quads, expected_triangles):
    vertices, uv, layers = [], [], {}
    material = None
    triangles = 0
    for line in source.splitlines():
        words = line.split()
        if not words:
            continue
        kind, *args = words
        if kind == 'v':
            vertices.append(tuple(float(v) - .5 for v in args))
        elif kind == 'vt':
            # All three partial model JSONs declare flip_v.
            uv.append((float(args[0]), 1 - float(args[1])))
        elif kind == 'usemtl':
            material = args[0]
        elif kind == 'f':
            if material not in textures or len(args) not in (3, 4):
                raise ValueError('Unexpected conveyor face or material')
            indices = [tuple(int(i) - 1 for i in point.split('/')) for point in args]
            face = [list(vertices[v] + uv[t]) for v, t, _ in indices]
            if len(face) == 3:
                # The renderer submits quads; repeat the final corner so its
                # second triangle has zero area while preserving the first.
                face.append(face[-1])
                triangles += 1
            layers.setdefault(material, []).append(face)
    if sum(map(len, layers.values())) != expected_quads + expected_triangles or triangles != expected_triangles:
        raise ValueError('Unexpected released conveyor topology')
    return {'version': 1, 'layers': [
        {'texture': f'create:textures/block/{textures[material]}.png',
         'full_bright': False, 'quads': faces}
        for material, faces in layers.items()
    ]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('jar', type=Path)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    entries = {}
    with ZipFile(args.jar) as jar:
        for part, (filename, digest, textures, quads, triangles) in PARTS.items():
            source = jar.read(SOURCE + filename)
            if hashlib.sha256(source).hexdigest() != digest:
                raise ValueError(f'Expected the exact Create 6.0.10 {filename}')
            model = descriptor(source.decode('utf-8'), textures, quads, triangles)
            entries[PREFIX + part + '.json'] = (json.dumps(model, separators=(',', ':')) + '\n').encode('utf-8')
            print(f'{part}: {quads} released quads and {triangles} triangles; layers {[(layer["texture"], len(layer["quads"])) for layer in model["layers"]]}')
    if args.check:
        with ZipFile(OUTPUT) as archive:
            if set(archive.namelist()) != set(entries) or any(archive.read(name) != data for name, data in entries.items()):
                raise SystemExit('Generated local conveyor asset pack differs from the release')
    else:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        with ZipFile(OUTPUT, 'w') as archive:
            for name, data in entries.items():
                archive.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
        print(f'Local asset pack: {OUTPUT}')


if __name__ == '__main__':
    main()
