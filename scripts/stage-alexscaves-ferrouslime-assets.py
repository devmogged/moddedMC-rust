"""Stage the Ferrouslime's local release art and native model definition.

The model enables client-local attracted particles and a fixed 0.5-block
shadow. The release particle definition uses the client's vanilla generic_0
sprite. Pass --base-pack to extend an existing local Alex's Caves asset ZIP,
then package with scripts/pack-mod.ps1 -Crate alexscaves -AssetPack <ZIP>.
The real-client acceptance scenario is tests/client/alexscaves-ferrouslime-effects.txt.
"""

import argparse
import hashlib
import json
import math
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

RELEASE_SHA256 = "131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0"
PREFIX = "assets/alexscaves/"
HEADS = 55
SPIKES = 8


def cube(uv, origin, size):
    return dict(uv=uv, origin=origin, size=size, inflate=0, mirror=False)


def part(name, cubes=(), faces=(), face_normal=None):
    result = dict(name=name, pivot=[0, 0, 0], rotation=[0, 0, 0],
                  cubes=list(cubes), faces=list(faces))
    if face_normal is not None:
        result["face_normal"] = face_normal
    return result


def model():
    # FerrouslimeModel in the pinned release: one head, rendered repeatedly.
    head_cubes = [
        cube([0, 0], [-3, -3, -3], [6, 6, 6]),
        cube([0, 12], [-3.5, 0, -3.5], [2, 2, 2]),
        cube([0, 12], [1.5, 0, -3.5], [2, 2, 2]),
        cube([0, 12], [-1, -3.5, -3.5], [2, 2, 2]),
    ]
    heads = [f"head_{i}" for i in range(1, HEADS + 1)]
    spikes = [f"spike_{i}" for i in range(1, SPIKES + 1)]
    # The release draws six independent textured faces for the gel shell.
    # Full normalized UVs are scaled by the current gel size on the client.
    a, b, c, d = [-1, -1, -1], [1, -1, -1], [1, 1, -1], [-1, 1, -1]
    e, f, g, h = [-1, -1, 1], [1, -1, 1], [1, 1, 1], [-1, 1, 1]
    faces = []
    # Release renderCubeFace emits this order and a downward lighting normal,
    # including on the sides. Model Y/Z are inverted relative to source space.
    for corners in [(d, c, b, a), (e, f, g, h), (f, b, c, g),
                    (h, d, a, e), (h, g, c, d), (a, b, f, e)]:
        faces.append([p + uv for p, uv in zip(corners, [[0, 1], [1, 1], [1, 0], [0, 0]], strict=True)])
    spike = [[0, 0, -2, 0, 0], [0, -2, 0, 1, 1], [0, 2, 0, 0, 1]]
    textures = [f"alexscaves:textures/entity/ferrouslime{suffix}.png" for suffix in ("", "_eyes", "_gel")]
    wave = dict(amplitude=[0.12, 0.12, -0.12], phase=[math.pi / 2, 1.4, 0],
                speed=3000, absolute_y=True)
    return {
        "version": 1, "coordinates": "citadel_model_pixels_radians",
        "texture_size": [32, 32], "textures": textures, "keyframes": {},
        # The 2.0.2 renderer never scales its shadow with the colony. The gel
        # UV sample is the exact merge-dependent slime size minus 0.2 blocks.
        "shadow_radius": 0.5,
        "ambient_particles": dict(particle="alexscaves:ferrouslime", size_part="gel",
                                  size_offset=0.2, spread_offset=1.5),
        "parts": [part(name, head_cubes) for name in heads]
                 + [part("gel", faces=faces, face_normal=[0, 1, 0])]
                 + [part(name, faces=[spike], face_normal=[0, 1, 0]) for name in spikes],
        "hidden": heads[1:] + spikes,
        "base_parts": heads,
        # shortcut: 512 extra rendered heads, raise or replace with a bounded
        # density representation once the extreme-colony visual policy is agreed.
        "scatter": dict(part="head_1", prefix="head_", first=HEADS + 1, limit=512,
                        frequency=[0.05, 0.1, 0.035], phase=[0, 2, math.pi / 2]),
        "materials": {
            "eyes": dict(mode="emissive", texture=textures[1], parts=heads),
            "gel": dict(mode="translucent", texture=textures[2], parts=["gel"], uv_scale_part="gel",
                        vertex_wave=wave),
            "spikes": dict(mode="translucent", texture=textures[2], parts=spikes, uv_scale_part="spike_1",
                           vertex_wave=wave),
        },
    }


def stage(release, output, base_pack=None):
    with release.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != RELEASE_SHA256:
            raise ValueError("Expected the original Alex's Caves 2.0.2 JAR")
    files = {}
    if base_pack is not None:
        with ZipFile(base_pack) as base:
            files.update((name, base.read(name)) for name in base.namelist() if not name.endswith("/"))
    definition = model()
    files[PREFIX + "moddedmc/mob_models/ferrouslime.json"] = json.dumps(definition)
    with ZipFile(release) as source:
        for texture in definition["textures"]:
            name = PREFIX + texture.split(":", 1)[1]
            files[name] = source.read(name)
        # The release definition references the vanilla generic_0 sprite,
        # which is still supplied by the 26.3 client. No sprite is redistributed.
        name = PREFIX + "particles/ferrouslime.json"
        files[name] = source.read(name)
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "x", compression=ZIP_DEFLATED) as pack:
        for name, data in sorted(files.items()):
            pack.writestr(name, data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    parser.add_argument("--base-pack", type=Path)
    args = parser.parse_args()
    stage(args.release_jar, args.local_asset_pack, args.base_pack)
