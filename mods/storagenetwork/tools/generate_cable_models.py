"""Flatten the released cable multipart models into the host's static model IDs.

The seven released texture families share the same connection arms. The SDK
accepts one model ID per block state, so generate one model per unique arm mask
instead of duplicating a model for every water/inventory selector.
"""
import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "resources/assets/storagenetwork/models"
DIRECTIONS = ("down", "up", "north", "south", "west", "east")
TEXTURES = ("item", "storage", "filter", "import", "importfilter", "export", "process")


def face_uv(face, low, high):
    x0, y0, z0 = low
    x1, y1, z1 = high
    # Vanilla cuboid UVs implement the released multipart uvlock rotations.
    return {
        "down": [x0, 16 - z1, x1, 16 - z0],
        "up": [x0, z0, x1, z1],
        "north": [16 - x1, 16 - y1, 16 - x0, 16 - y0],
        "south": [x0, 16 - y1, x1, 16 - y0],
        "west": [z0, 16 - y1, z1, 16 - y0],
        "east": [16 - z1, 16 - y1, 16 - z0, 16 - y0],
    }[face]


def model(texture, mask):
    elements = []
    # The released multipart uses one identical central cube for every absent
    # arm; only one copy is necessary. The base cable has a smaller cube.
    if mask != 63:
        parent = "cable_small" if texture == "item" else "cable_none"
        center = json.loads((ROOT / "parent" / (parent + ".json")).read_text(encoding="utf-8"))
        elements.extend(center["elements"])
    for index in range(6):
        if not mask & (1 << index):
            continue
        axis = (1, 1, 2, 2, 0, 0)[index]
        low, high = [6] * 3, [10] * 3
        if index % 2 == 0:
            low[axis], high[axis] = 0, 6
        else:
            low[axis], high[axis] = 10, 16
        # The released arm is open at both ends; omit the two axial faces.
        faces = {
            face: {"uv": face_uv(face, low, high), "texture": "#texture", "tintindex": 0}
            for i, face in enumerate(DIRECTIONS)
            if i // 2 != index // 2
        }
        elements.append({"from": low, "to": high, "faces": faces})
    return {
        "parent": "minecraft:block/block",
        "textures": {
            "particle": f"storagenetwork:block/cable_{texture}",
            "texture": f"storagenetwork:block/cable_{texture}",
        },
        "elements": elements,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    stale = []
    for texture in TEXTURES:
        kind = "cable" if texture == "item" else texture
        for mask in range(64):
            path = ROOT / "block" / f"native_{kind}_{mask}.json"
            expected = json.dumps(model(texture, mask), separators=(",", ":")) + "\n"
            if args.check:
                if not path.is_file() or path.read_text(encoding="utf-8") != expected:
                    stale.append(str(path))
            else:
                path.write_text(expected, encoding="utf-8", newline="\n")
    if stale:
        raise SystemExit("Stale cable models:\n" + "\n".join(stale))
    print("Verified 448 cable models" if args.check else "Generated 448 cable models")


if __name__ == "__main__":
    main()
