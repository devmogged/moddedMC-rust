"""Convert the released Create 6.0.10 scrolling flame OBJ to display meshes."""
import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZipFile


SOURCE = 'assets/create/models/block/blaze_burner/blaze_flame.obj'
SOURCE_HASH = '002c953ad970f54518334a4be78da6a4edb38ae5f3c54e97f321b147dee511dc'
OUTPUT = Path(__file__).parent / 'resources/assets/createaddition/moddedmc/meshes/moddedmc/parts/liquid_burner'


def read_quads(obj):
    vertices, texcoords, quads = [], [], []
    for line in obj.splitlines():
        words = line.split()
        if not words:
            continue
        kind, *args = words
        if kind == 'v':
            vertices.append(tuple(float(v) - 0.5 for v in args))
        elif kind == 'vt':
            # The released scrolling texture is a repeated 2x2 sheet.
            texcoords.append((float(args[0]) / 2, (1 - float(args[1])) / 2))
        elif kind == 'f':
            indices = [tuple(int(v) - 1 for v in pair.split('/')) for pair in args]
            if len(indices) != 4:
                raise ValueError('Expected a released quad')
            quads.append([list(vertices[v] + texcoords[t]) for v, t, _ in indices])
    if len(quads) != 24:
        raise ValueError(f'Unexpected released flame face count: {len(quads)}')
    return quads


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('jar', type=Path)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    with ZipFile(args.jar) as archive:
        obj = archive.read(SOURCE)
    if hashlib.sha256(obj).hexdigest() != SOURCE_HASH:
        raise ValueError('Expected the exact Create 6.0.10 flame OBJ')
    quads = read_quads(obj.decode('utf-8'))
    if not args.check:
        OUTPUT.mkdir(parents=True, exist_ok=True)
    for ordinal, heat in enumerate(('fading', 'kindled', 'seething'), 2):
        speed = 1 / 32 + ordinal / 64
        texture = 'blaze_burner_flame_superheated_scroll' if ordinal == 4 else 'blaze_burner_flame_scroll'
        # Source uses fractional speed*time/2 on U and speed*time on V,
        # then halves both offsets. The sheet repeats each half exactly.
        descriptor = {'version': 1, 'layers': [{
            'texture': f'create:textures/block/{texture}.png',
            'full_bright': True, 'uv_scroll': [speed / 4, speed / 2],
            'quads': quads,
        }]}
        path = OUTPUT / f'flame_{heat}.json'
        data = json.dumps(descriptor, separators=(',', ':')) + '\n'
        if args.check:
            if path.read_text(encoding='utf-8') != data:
                raise SystemExit(f'Generated mesh differs: {path}')
        else:
            path.write_text(data, encoding='utf-8')
        print(f'{heat}: {len(quads)} released quads, U/V scroll {speed / 4}/{speed / 2}')


if __name__ == '__main__':
    main()
