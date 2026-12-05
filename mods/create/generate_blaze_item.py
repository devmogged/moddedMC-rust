"""Convert Create 6.0.10's shared Blaze inventory OBJ to vanilla geometry."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
from zipfile import ZipFile


HERE = Path(__file__).resolve().parent
CONVERTER = HERE.parent / "createaddition/generate_burner_cage.py"
PREFIX = "assets/create/models/block/blaze_burner/"
SOURCE = PREFIX + "item.obj"
MODEL = PREFIX + "block_with_blaze.json"
SOURCE_HASH = "f2950b64e11733c4facbde2a7415453c00927e0a559287a7eb312cabe6d447da"
OUTPUT = HERE / "resources" / MODEL


def model_from_jar(jar):
    convert_face = runpy.run_path(str(CONVERTER))["convert_face"]
    with ZipFile(jar) as archive:
        obj = archive.read(SOURCE)
        original = json.loads(archive.read(MODEL))
        materials = archive.read(PREFIX + "item.mtl").decode("utf-8")
    if hashlib.sha256(obj).hexdigest() != SOURCE_HASH:
        raise ValueError("Expected the exact Create 6.0.10 inventory OBJ")
    if not original["flip_v"]:
        raise ValueError("Unexpected released UV orientation")
    material = None
    textures = {}
    for line in materials.splitlines():
        words = line.split()
        if not words:
            continue
        if words[0] == "newmtl":
            material = words[1]
        elif words[0] == "map_Kd":
            textures[material] = words[1]
    if textures != {"m_0": "#0", "m_1": "#1"}:
        raise ValueError("Unexpected released materials")
    vertices, texcoords, elements = [], [], []
    for line in obj.decode("utf-8").splitlines():
        words = line.split()
        if not words:
            continue
        kind, *args = words
        if kind == "v":
            vertices.append(tuple(float(value) * 16 for value in args))
        elif kind == "vt":
            texcoords.append((float(args[0]) * 16, (1 - float(args[1])) * 16))
        elif kind == "usemtl":
            material = args[0]
        elif kind == "f":
            indices = [tuple(int(value) - 1 for value in pair.split("/")) for pair in args]
            if len(indices) != 4:
                raise ValueError("Expected a released quad")
            element = convert_face(
                [vertices[v] for v, _, _ in indices],
                [texcoords[t] for _, t, _ in indices],
            )
            for face in element["faces"].values():
                face["texture"] = textures[material]
            elements.append(element)
    if len(elements) != 92:
        raise ValueError(f"Expected 92 released quads, got {len(elements)}")
    return {
        "credit": "Vanilla planar-element conversion of Create 6.0.10 item.obj.",
        "parent": original["parent"],
        "textures": original["textures"],
        "display": original["display"],
        "elements": elements,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    model = model_from_jar(args.jar)
    data = json.dumps(model, indent=2) + "\n"
    if args.check:
        if OUTPUT.read_text(encoding="utf-8") != data:
            raise SystemExit("Generated shared inventory model differs")
    else:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        OUTPUT.write_text(data, encoding="utf-8")
    print(f'{len(model["elements"])} released inventory quads converted')


if __name__ == "__main__":
    main()
