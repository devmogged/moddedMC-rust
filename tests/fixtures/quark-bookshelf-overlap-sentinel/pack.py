"""Package a prebuilt, exact, local presence-only test fixture. Never build or ship."""
from __future__ import annotations

import argparse
import hashlib
import json
import platform
import re
import stat
import sys
import zipfile
from pathlib import Path

PACKAGE_NAME = "quark-bookshelf-overlap.mmc"
FIXTURE_ID = "woodworks"


def ordinary_entry(metadata, *, directory: bool) -> bool:
    reparse = getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    return not reparse and kind(metadata.st_mode)


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def native_names() -> tuple[str, str]:
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(
        platform.machine().lower())
    if arch is None:
        raise ValueError("Unsupported presence fixture architecture")
    if sys.platform == "win32":
        return "quark_bookshelf_overlap_fixture.dll", f"windows-{arch}.dll"
    if sys.platform.startswith("linux"):
        return "libquark_bookshelf_overlap_fixture.so", f"linux-{arch}.so"
    raise ValueError("Presence fixture packaging supports the existing Windows/Linux platforms")


def native_abi(repo: Path) -> int:
    values = re.findall(r"\bABI_VERSION:\s*u32\s*=\s*([0-9]+);",
                        (repo / "api/src/abi.rs").read_text("utf-8"))
    if len(values) != 1:
        raise ValueError("Cannot identify the exact native ABI")
    return int(values[0])


def build(library: Path, package: Path, expected_sha: str, abi: int) -> str:
    """Only a fresh, specifically named test archive in an owned existing directory."""
    built_name, member = native_names()
    if library.name != built_name or not ordinary_entry(library.lstat(), directory=False):
        raise ValueError("Select the exact regular presence fixture library")
    if (package.name != PACKAGE_NAME
            or not ordinary_entry(package.parent.lstat(), directory=True)):
        raise ValueError("Select a fresh owned fixture output directory and exact package filename")
    if not re.fullmatch(r"[0-9a-fA-F]{64}", expected_sha) or digest(library) != expected_sha.lower():
        raise ValueError("Presence fixture library digest differs from independently recorded build")
    if abi != 1:
        raise ValueError("The authored presence fixture requires the verified ABI 1")
    manifest = {"id": FIXTURE_ID, "version": "0.1.0", "abi": abi}
    # 'x' refuses any existing output; never replace an existing package.
    with zipfile.ZipFile(package, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("mod.json", json.dumps(manifest, separators=(",", ":")))
        archive.write(library, member)
    with zipfile.ZipFile(package) as archive:
        if archive.namelist() != ["mod.json", member] or json.loads(archive.read("mod.json")) != manifest:
            raise ValueError("Unexpected synthetic manifest or archive member")
        with archive.open(member) as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected_sha.lower():
                raise ValueError("Packaged native member differs from the exact build")
    return digest(package)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("library", type=Path)
    parser.add_argument("package", type=Path)
    parser.add_argument("--library-sha256", required=True)
    args = parser.parse_args()
    try:
        sha = build(args.library, args.package, args.library_sha256,
                    native_abi(Path(__file__).resolve().parents[3]))
    except (OSError, ValueError) as error:
        parser.exit(1, f"Owned synthetic presence fixture refused: {error}\n")
    print(f"Presence-only {FIXTURE_ID}, not the external mod: {args.package}")
    print(f"Library SHA-256: {args.library_sha256.lower()}")
    print(f"Package SHA-256: {sha}")


if __name__ == "__main__":
    main()
