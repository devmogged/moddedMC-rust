"""Convert the pinned Create valve handle to stock-client model elements."""
import argparse
from collections import Counter
import json
from pathlib import Path
import runpy
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
BLOCK_MODEL = 'assets/create/models/block/valve_handle.json'
SOURCE = 'assets/create/models/block/valve_handle/valve_handle.obj'


def convert(archive):
    cage = runpy.run_path(str(ROOT.parent / 'createaddition/generate_burner_cage.py'))
    coil = runpy.run_path(str(ROOT.parent / 'create-new-age/generate_coil_model.py'))
    convert_face = cage['convert_face']
    convert_face.__globals__['EPS'] = coil['EPS']
    vertices, uvs, elements = [], [], []
    counts = Counter()
    for line in archive.read(SOURCE).decode('utf-8').splitlines():
        words = line.split()
        if not words:
            continue
        kind, *args = words
        if kind == 'v':
            vertices.append(tuple(float(v) * 16 for v in args))
        elif kind == 'vt':
            uvs.append((float(args[0]) * 16, (1 - float(args[1])) * 16))
        elif kind == 'f':
            indices = [tuple(int(value) - 1 for value in entry.split('/')) for entry in args]
            if len(indices) != 4:
                raise ValueError('Expected a valve handle quad')
            points = [vertices[v] for v, _, _ in indices]
            texcoords = [uvs[t] for _, t, _ in indices]
            try:
                elements.append(convert_face(points, texcoords))
                counts['rectangles'] += 1
            except ValueError:
                strips, rectangular = coil['tube_face'](points, texcoords)
                elements.extend(strips)
                counts['rectangles' if rectangular else 'tapered'] += 1
    if counts != {'rectangles': 44, 'tapered': 16}:
        raise ValueError(f'Expected Create 6.0.10 valve geometry, got {counts}')
    for element in elements:
        for face in element['faces'].values():
            face['texture'] = '#3'
    release = json.loads(archive.read(BLOCK_MODEL))
    return {key: release[key] for key in ('parent', 'textures', 'display')} | {'elements': elements}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('jar', type=Path)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    with ZipFile(args.jar) as archive:
        model = convert(archive)
    elements = model.pop('elements')
    header = json.dumps(model, indent=2).removesuffix('\n}')
    data = header + ',\n  "elements": [\n' + ',\n'.join('    ' + json.dumps(element) for element in elements) + '\n  ]\n}\n'
    output = ROOT / 'resources' / BLOCK_MODEL
    if args.check:
        if output.read_text(encoding='utf-8') != data:
            raise SystemExit(f'Generated model differs from {output}')
    else:
        output.write_text(data, encoding='utf-8', newline='\n')


if __name__ == '__main__':
    main()
