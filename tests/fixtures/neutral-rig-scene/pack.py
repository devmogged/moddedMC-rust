"""Pack one already-built neutral test fixture; its models reference stock textures, not image files."""
import argparse
import json
from pathlib import Path
import platform
import sys
from zipfile import ZIP_DEFLATED, ZipFile

HERE = Path(__file__).resolve().parent
STOCK = "minecraft:textures/entity/pig/pig_temperate.png"
ID = "neutral_rig_scene"


def native_names():
    system = {"linux": ("linux", "lib", "so"), "darwin": ("macos", "lib", "dylib"),
              "win32": ("windows", "", "dll")}.get(sys.platform)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64",
            "arm64": "aarch64"}.get(platform.machine().lower())
    if system is None or arch is None:
        raise ValueError("unsupported host platform")
    os_name, prefix, extension = system
    return f"{prefix}{ID}.{extension}", f"{os_name}-{arch}.{extension}"


def model(name):
    raw = json.loads((HERE / name).read_text(encoding="utf-8"))
    if raw["textures"] != [STOCK] or any(
        value["texture"] != STOCK for value in raw.get("materials", {}).values()
    ):
        raise ValueError("the neutral scene uses only its single stock entity texture reference")
    return raw


def pack(library, out_dir):
    native, member = native_names()
    if library.name != native or library.is_symlink() or not library.is_file():
        raise ValueError("expected this fixture's already-built regular native library for the current host")
    if library.stat().st_size == 0:
        raise ValueError("fixture library is empty")
    living = model("living.json")
    plain = {key: value for key, value in living.items() if key not in {"cycles", "baby_bone_scales"}}
    actor = model("actor.json")
    out_dir.mkdir(parents=True, exist_ok=True)
    output = out_dir / f"{ID}.mmc"
    with ZipFile(output, "x", ZIP_DEFLATED) as archive:
        archive.writestr("mod.json", json.dumps({"id": ID, "version": "0.1.0", "abi": 1},
                                                separators=(",", ":")))
        archive.write(library, member)
        for name, data in {"rigged": living, "plain": plain, "marker": actor, "legacy": actor}.items():
            archive.writestr(f"assets/{ID}/moddedmc/mob_models/{name}.json",
                             json.dumps(data, separators=(",", ":")))
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("library", type=Path)
    parser.add_argument("out_dir", type=Path)
    args = parser.parse_args()
    try:
        print(pack(args.library, args.out_dir))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
