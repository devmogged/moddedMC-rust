"""Pack only the already-built, repository-authored host-block-properties fixture."""
import argparse
from pathlib import Path
import platform
import sys
from zipfile import ZIP_DEFLATED, ZipFile

LIMIT = 64 << 20


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("library", type=Path)
    parser.add_argument("out_dir", type=Path)
    args = parser.parse_args()
    system = {"linux": ("linux", "lib", "so"), "darwin": ("macos", "lib", "dylib"),
              "win32": ("windows", "", "dll")}.get(sys.platform)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64",
            "arm64": "aarch64"}.get(platform.machine().lower())
    if system is None or arch is None:
        parser.error("unsupported host platform")
    os_name, prefix, extension = system
    if (args.library.name != f"{prefix}host_block_properties_fixture.{extension}"
            or args.library.is_symlink() or not args.library.is_file()):
        parser.error("expected this repository-authored fixture's regular native library for the current host")
    with args.library.open("rb") as source:
        data = source.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        parser.error("empty or oversized fixture library")
    args.out_dir.mkdir(parents=True, exist_ok=True)
    output = args.out_dir / "abi_properties.mmc"
    with ZipFile(output, "x", ZIP_DEFLATED) as archive:
        archive.writestr("mod.json", '{"id":"abi_properties","version":"0.1.0","abi":1}')
        archive.writestr(f"{os_name}-{arch}.{extension}", data)
    print(output)


if __name__ == "__main__":
    main()
