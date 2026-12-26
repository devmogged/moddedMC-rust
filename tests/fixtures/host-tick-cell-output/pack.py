"""Pack this fixture's already-built native library for the current machine."""
import argparse
from pathlib import Path
import platform
import sys
from zipfile import ZIP_DEFLATED, ZipFile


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
    if args.library.name != f"{prefix}host_tick_cell_output_fixture.{extension}":
        parser.error("expected this fixture's native library for the current host")
    data = args.library.read_bytes()
    if not data:
        parser.error("the fixture library is empty")
    args.out_dir.mkdir(parents=True, exist_ok=True)
    output = args.out_dir / "abi_tick_cell_output.mmc"
    with ZipFile(output, "x", ZIP_DEFLATED) as archive:
        archive.writestr("mod.json", '{"id":"abi_tick_cell_output","version":"0.1.0","abi":1}')
        archive.writestr(f"{os_name}-{arch}.{extension}", data)
    print(output)


if __name__ == "__main__":
    main()
