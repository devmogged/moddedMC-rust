"""Verify the native fixture archive and the actual separately retrieved server ZIP."""
import argparse
import hashlib
import json
from pathlib import Path
from runpy import run_path
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
ID = "neutral_rig_scene"
PREFIX = f"assets/{ID}/moddedmc/mob_models/"
TEXTURE = f"{ID}:textures/entity/checker.png"
TEXTURE_MEMBER = f"assets/{ID}/textures/entity/checker.png"
LIVING = ("rigged", "plain")
ACTORS = ("marker", "legacy")
MAX_ASSET = 1 << 20
MAX_LIBRARY = 64 << 20


def pairs(rows):
    result = {}
    for key, value in rows:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def invalid_number(value):
    raise ValueError(f"nonfinite JSON number: {value}")


def decode(raw):
    return json.loads(raw, object_pairs_hook=pairs, parse_constant=invalid_number)


def read_exact(archive, name, *, optional=False, limit=MAX_ASSET):
    rows = [i for i in archive.infolist() if i.filename == name]
    if not rows and optional:
        return None
    if (len(rows) != 1 or rows[0].orig_filename != name or rows[0].is_dir()
            or not 0 < rows[0].file_size <= limit):
        raise ValueError(f"invalid or duplicate archive member: {name}")
    with archive.open(rows[0]) as source:
        data = source.read(limit + 1)
    if len(data) != rows[0].file_size:
        raise ValueError(f"wrong member size: {name}")
    return data


def verify(package, served, library, member):
    if not library.is_file() or library.is_symlink() or not 0 < library.stat().st_size <= MAX_LIBRARY:
        raise ValueError("expected a bounded regular compiled fixture library")
    native = library.read_bytes()
    living = decode((HERE / "living.json").read_bytes())
    plain = {key: value for key, value in living.items() if key not in {"cycles", "baby_bone_scales"}}
    actor = decode((HERE / "actor.json").read_bytes())
    expected = {"rigged": living, "plain": plain, "marker": actor, "legacy": actor}
    names = {"mod.json", member, TEXTURE_MEMBER} | {PREFIX + name + ".json" for name in expected}
    delivered = []
    with ZipFile(package) as source, ZipFile(served) as target:
        if set(source.namelist()) != names or len(source.namelist()) != len(names):
            raise ValueError("unexpected fixture archive members")
        if decode(read_exact(source, "mod.json")) != {"id": ID, "version": "0.1.0", "abi": 1}:
            raise ValueError("wrong fixture manifest")
        if read_exact(source, member, limit=MAX_LIBRARY) != native:
            raise ValueError("the packaged native library differs from the compiled fixture")
        texture = read_exact(source, TEXTURE_MEMBER)
        # Regenerate from the exact sibling fixture source, not from either archive.
        expected_texture = run_path(str(HERE / "pack.py"))["checker_png"]()
        if texture != expected_texture:
            raise ValueError("the packaged texture differs from the authored checker")
        if read_exact(target, TEXTURE_MEMBER) != texture:
            raise ValueError("the authored texture was not delivered byte-for-byte")
        for name, descriptor in expected.items():
            path = PREFIX + name + ".json"
            raw = read_exact(source, path)
            if decode(raw) != descriptor or descriptor["textures"] != [TEXTURE]:
                raise ValueError(f"changed authored descriptor: {name}")
            remote = read_exact(target, path, optional=name in ACTORS)
            if remote is not None:
                if remote != raw:
                    raise ValueError(f"changed delivered descriptor: {name}")
                delivered.append(name)
        actual_models = {path for path in target.namelist()
                         if path.startswith(PREFIX) and path.endswith(".json")}
        if actual_models != {PREFIX + name + ".json" for name in delivered}:
            raise ValueError("unexpected neutral model descriptor in the served pack")
        if living["materials"]["accent"] != {"texture": TEXTURE, "mode": "cutout", "parts": ["accent"]}:
            raise ValueError("the authored living accent control changed")
    return {
        "living_delivered": [name for name in LIVING if name in delivered],
        "actor_delivered": [name for name in ACTORS if name in delivered],
        "actor_missing": [name for name in ACTORS if name not in delivered],
        "texture_sha256": hashlib.sha256(texture).hexdigest(),
        "native_sha256": hashlib.sha256(native).hexdigest(),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("served", type=Path)
    parser.add_argument("library", type=Path)
    parser.add_argument("--member", default="linux-x86_64.so")
    args = parser.parse_args()
    result = verify(args.package, args.served, args.library, args.member)
    print(json.dumps(result, sort_keys=True))
    if result["actor_missing"]:
        print("Named actor descriptor delivery remains blocked; no nonliving visual pass is claimed.")


if __name__ == "__main__":
    main()
