"""Convert Create 6.0.10's released campfire OBJ to baked block models."""
import argparse
import hashlib
import importlib.util
import json
import sys
from collections import Counter
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent
OUTPUT = ROOT / 'resources/assets/create/models/block/moddedmc'
SOURCE = 'assets/create/models/block/blaze_burner/campfire.obj'
SOURCE_HASH = '94f599ddfac38da70eff7b093b5ff90efc167ff56e5828f7e8c5541a36c0ed43'


def convert(jar):
    spec = importlib.util.spec_from_file_location(
        'cage_converter', ROOT.parent / 'createaddition/generate_burner_cage.py')
    converter = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(converter)
    # The released flame plane has rounded OBJ vertices (six decimal places).
    converter.EPS = 0.0001
    with ZipFile(jar) as archive:
        obj = archive.read(SOURCE)
    if hashlib.sha256(obj).hexdigest() != SOURCE_HASH:
        raise ValueError('Expected the exact Create 6.0.10 campfire OBJ')
    vertices, uvs, elements = [], [], []
    material = None
    counts = Counter()
    for line in obj.decode().splitlines():
        words = line.split()
        if not words:
            continue
        kind, *args = words
        if kind == 'v':
            vertices.append(tuple(float(v) * 16 for v in args))
        elif kind == 'vt':
            uvs.append((float(args[0]) * 16, (1 - float(args[1])) * 16))
        elif kind == 'usemtl':
            material = args[0]
        elif kind == 'f':
            indices = [tuple(int(v) - 1 for v in pair.split('/')) for pair in args]
            if len(indices) != 4 or material not in ('Blazier', 'Campfire'):
                raise ValueError('Unexpected released quad or material')
            element = converter.convert_face(
                [vertices[v] for v, _, _ in indices],
                [uvs[t] for _, t, _ in indices],
            )
            for face in element['faces'].values():
                face['texture'] = '#cage' if material == 'Blazier' else '#fire'
            counts[material] += 1
            elements.append(element)
    if counts != {'Blazier': 38, 'Campfire': 4}:
        raise ValueError(f'Unexpected released faces: {counts}')
    return elements


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('jar', type=Path)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    elements = convert(args.jar)
    models = {
        'lit_burner_regular': {
            'credit': 'Vanilla planar conversion of Create 6.0.10 campfire.obj.',
            'parent': 'minecraft:block/block',
            'textures': {'cage': 'create:block/blaze_heater_brazier',
                         'fire': 'minecraft:block/campfire_fire',
                         'particle': 'create:block/dark_metal_block'},
            'elements': elements,
        },
        'lit_burner_soul': {
            'parent': 'create:block/moddedmc/lit_burner_regular',
            'textures': {'cage': 'create:block/blaze_heater_brazier_soul',
                         'fire': 'minecraft:block/soul_campfire_fire'},
        },
    }
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for name, model in models.items():
        path = OUTPUT / f'{name}.json'
        data = json.dumps(model, indent=2) + '\n'
        if args.check:
            if path.read_text(encoding='utf-8') != data:
                raise SystemExit(f'Generated {path} differs')
        else:
            path.write_text(data, encoding='utf-8', newline='\n')
    print(f'{len(elements)} released lit burner quads converted')


if __name__ == '__main__':
    main()
