"""Pack one built neutral test fixture with its own procedural checker texture."""
import argparse
import binascii
import json
from pathlib import Path
import platform
import struct
import sys
import zlib
from zipfile import ZIP_DEFLATED, ZipFile

HERE = Path(__file__).resolve().parent
ID = "neutral_rig_scene"
TEXTURE = f"{ID}:textures/entity/checker.png"
TEXTURE_MEMBER = f"assets/{ID}/textures/entity/checker.png"
TEXTURE_SIZE = (64, 32)
LIGHT = bytes((224, 232, 235, 255))
DARK = bytes((72, 94, 108, 255))


def native_names():
    system = {"linux": ("linux", "lib", "so"), "darwin": ("macos", "lib", "dylib"),
              "win32": ("windows", "", "dll")}.get(sys.platform)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64",
            "arm64": "aarch64"}.get(platform.machine().lower())
    if system is None or arch is None:
        raise ValueError("unsupported host platform")
    os_name, prefix, extension = system
    return f"{prefix}{ID}.{extension}", f"{os_name}-{arch}.{extension}"


def checker_png():
    """Authored opaque two-color 8x8 test tiles; no image input or external dependency."""
    def chunk(kind, value):
        payload = kind + value
        return struct.pack(">I", len(value)) + payload + struct.pack(">I", binascii.crc32(payload))

    width, height = TEXTURE_SIZE
    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    rows = b"".join(
        b"\x00" + b"".join(LIGHT if (x // 8 + y // 8) % 2 == 0 else DARK for x in range(width))
        for y in range(height)
    )
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def model(name):
    raw = json.loads((HERE / name).read_text(encoding="utf-8"))
    if raw["texture_size"] != list(TEXTURE_SIZE) or raw["textures"] != [TEXTURE] or any(
        value["texture"] != TEXTURE for value in raw.get("materials", {}).values()
    ):
        raise ValueError("the neutral scene uses only its authored checker texture at the declared size")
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
        archive.writestr(TEXTURE_MEMBER, checker_png())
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
