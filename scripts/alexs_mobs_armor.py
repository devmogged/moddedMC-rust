"""Stage Alex's Mobs 1.22.9 humanoid armor, headgear and boots."""

import hashlib
import json
import sys
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

ROOT = "assets/alexsmobs/"
ARMOR = {
    "crocodile": ("crocodile_chestplate", "humanoid",
                  "76ac13e4174453ef364d6162fc5347d21543c880"),
    "centipede": ("centipede_leggings", "humanoid_leggings",
                  "b6f6876d28b9acf72f11d5a5254983d7b58f72c4"),
    "emu": ("emu_leggings", "humanoid_leggings",
            "87027b9c73bd5d7b71839704927376d91eb98c2c"),
}


def blob_id(data):
    return hashlib.sha1(
        b"blob " + str(len(data)).encode() + b"\0" + data,
        usedforsecurity=False,
    ).hexdigest()


def add_armor(pack, headgear=()):
    names = pack.namelist()
    if len(names) != len(set(names)):
        raise ValueError("duplicate staged resource")
    pending = {
        ROOT + "moddedmc/local_equipment.json": json.dumps(sorted(set(ARMOR).union(headgear)))
    }
    if headgear:
        pending[ROOT + "moddedmc/local_client_assets.json"] = json.dumps({
            "equipment_overlays": True,
        })
    for material, (item, layer, digest) in ARMOR.items():
        path = ROOT + f"textures/armor/{item}.png"
        entry = pack.getinfo(path)
        if entry.file_size > 8 * 1024 * 1024:
            raise ValueError(f"oversized armor texture: {path}")
        data = pack.read(entry)
        if blob_id(data) != digest:
            raise ValueError(f"wrong 1.22.9 armor texture: {path}")
        pending[ROOT + f"equipment/{material}.json"] = json.dumps({
            "layers": {layer: [{"texture": f"alexsmobs:{material}"}]}
        })
        pending[ROOT + f"textures/entity/equipment/{layer}/{material}.png"] = data

    collisions = set(names).intersection(pending)
    if collisions:
        raise ValueError(f"equipment resource collision: {sorted(collisions)}")
    for path, data in pending.items():
        pack.writestr(path, data, compress_type=ZIP_DEFLATED)


if __name__ == "__main__":
    from alexs_mobs_headgear import stage_worn_meshes

    with ZipFile(sys.argv[1], "a") as pack, ZipFile(sys.argv[2]) as source:
        add_armor(pack, stage_worn_meshes(source, pack, Path(sys.argv[3])))
