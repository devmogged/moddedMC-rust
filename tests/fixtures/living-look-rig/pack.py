"""Pack the already built synthetic living rig; never read a game asset."""
import argparse
import binascii
import json
from pathlib import Path
import platform
import stat
import struct
import sys
import zlib
from zipfile import ZIP_DEFLATED, ZipFile

HERE = Path(__file__).resolve().parent
ID = "living_look_rig"
BASE = ID + ":textures/entity/checker.png"
MARK = ID + ":textures/entity/mark.png"
LIMIT = 64 << 20


def native_names():
    system = {"linux": ("linux", "lib", "so"), "darwin": ("macos", "lib", "dylib"),
              "win32": ("windows", "", "dll")}.get(sys.platform)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64",
            "arm64": "aarch64"}.get(platform.machine().lower())
    if system is None or arch is None:
        raise ValueError("unsupported host platform")
    os_name, prefix, extension = system
    return f"{prefix}{ID}.{extension}", f"{os_name}-{arch}.{extension}"


def png(mark=False):
    def chunk(kind, value):
        payload = kind + value
        return struct.pack(">I", len(value)) + payload + struct.pack(">I", binascii.crc32(payload))

    def pixel(x, y):
        alternate = (x // 8 + y // 8) % 2
        if mark:
            return bytes((250, 160, 30, 255)) if alternate else bytes((0, 0, 0, 0))
        return bytes((74, 108, 140, 255)) if alternate else bytes((224, 234, 245, 255))

    header = struct.pack(">IIBBBBB", 64, 32, 8, 6, 0, 0, 0)
    rows = b"".join(b"\x00" + b"".join(pixel(x, y) for x in range(64)) for y in range(32))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def definitions():
    model = json.loads((HERE / "rig.json").read_text(encoding="utf-8"))
    if (model["texture_size"] != [64, 32] or model["textures"] != [BASE, MARK]
            or model["overlay_textures"] != {"mark": MARK}
            or any(material["texture"] != BASE for material in model["materials"].values())):
        raise ValueError("only the two fixture-authored textures may be referenced")
    plain = {key: value for key, value in model.items()
             if key not in {"equipment_anchors", "look_transforms"}}
    return {"rigged": model, "plain": plain}


def pack(library, out_dir):
    native, member = native_names()
    info = library.lstat()
    if library.name != native or not stat.S_ISREG(info.st_mode):
        raise ValueError("expected the regular native library of this fixture")
    with library.open("rb") as stream:
        data = stream.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        raise ValueError("empty or oversized fixture library")
    models = definitions()
    out_dir.mkdir(parents=True)
    output = out_dir / f"{ID}.mmc"
    with ZipFile(output, "x", ZIP_DEFLATED) as archive:
        archive.writestr("mod.json", json.dumps({"id": ID, "version": "0.1.0", "abi": 1},
                                                separators=(",", ":")))
        archive.writestr(member, data)
        archive.writestr(f"assets/{ID}/textures/entity/checker.png", png())
        archive.writestr(f"assets/{ID}/textures/entity/mark.png", png(mark=True))
        for name, model in models.items():
            archive.writestr(f"assets/{ID}/moddedmc/mob_models/{name}.json",
                             json.dumps(model, separators=(",", ":")))
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("library", type=Path)
    parser.add_argument("out_dir", type=Path, help="new, previously absent owned mods directory")
    args = parser.parse_args()
    try:
        print(pack(args.library, args.out_dir))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
