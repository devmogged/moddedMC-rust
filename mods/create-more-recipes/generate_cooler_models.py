"""Convert exact CMR 1.2.1-fix1 cooler OBJ faces for the stock baked-model loader.

The 38 m_0 cage faces match Create 6.0.10's released cage; the six m_1
faces are the snowman head. Retain both source model display transforms
and original CMR texture assignments. No additional block states.
"""
import argparse
import hashlib
import importlib.util
import json
from collections import Counter
from pathlib import Path
import sys

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent
MODELS = ROOT / 'resources/assets/cmr/models/block/snowman_cooler'
SOURCE_HASH = '9e6454000072ffaaa36497f37959895805a82dd8a0e78d0eb57c0ae872aaf8a3'
CONVERTER = ROOT.parent / 'createaddition/generate_burner_cage.py'

def convert():
    spec = importlib.util.spec_from_file_location('cage_converter', CONVERTER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    obj = (MODELS / 'item.obj').read_bytes().replace(b'\r\n', b'\n')
    if hashlib.sha256(obj).hexdigest() != SOURCE_HASH:
        raise ValueError('Expected exact released CMR 1.2.1-fix1 item.obj')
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
            if len(indices) != 4 or material not in ('m_0', 'm_1'):
                raise ValueError('Unexpected released quad or material')
            element = module.convert_face(
                [vertices[v] for v, _, _ in indices],
                [uvs[t] for _, t, _ in indices],
            )
            for face in element['faces'].values():
                face['texture'] = '#cage' if material == 'm_0' else '#snowman'
            counts[material] += 1
            elements.append((material, element))
    if counts != {'m_0': 38, 'm_1': 6}:
        raise ValueError(f'Unexpected released faces: {counts}')
    return elements

def model(elements, filled):
    textures = {'cage': 'cmr:block/snowman_cooler_brazier',
                'particle': 'create:block/dark_metal_block'}
    if filled:
        textures['snowman'] = 'cmr:block/snowman_idle'
    return {
        'credit': 'Vanilla planar conversion of CMR 1.2.1-fix1 item.obj.',
        'parent': 'minecraft:block/block',
        'textures': textures,
        'display': {
            'gui': {'rotation': [30, 315 if filled else 225, 0], 'scale': [.7, .7, .7]},
            'fixed': {'rotation': [0, 180 if filled else 0, 0], 'scale': [.5, .5, .5]},
        },
        'elements': [element for material, element in elements if filled or material == 'm_0'],
    }

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    elements = convert()
    for name, filled in [('block', False), ('block_with_blaze', True)]:
        result = model(elements, filled)
        data = json.dumps(result, indent=2) + '\n'
        path = MODELS / f'{name}.json'
        if args.check:
            if path.read_text(encoding='utf-8') != data:
                raise SystemExit(f'Generated {path} differs')
        else:
            path.write_text(data, encoding='utf-8', newline='\n')
        print(f'{name}: {len(result["elements"])} released quads')

if __name__ == '__main__':
    main()