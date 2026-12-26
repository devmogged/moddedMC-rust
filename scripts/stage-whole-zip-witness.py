"""Stage a deterministic catalog-ineligible resource pack without external assets."""

import argparse
import json
from pathlib import Path, PurePosixPath
from zipfile import BadZipFile, ZIP_DEFLATED, ZipFile

LANG = "assets/whole_zip_probe/lang"
TITLE = "advancements.whole_zip_probe.witness.title"
LIMIT = 8 * 1024 * 1024
LOCALES = 33


def stage(source: Path, output: Path) -> None:
    if source.resolve() == output.resolve() or source.stat().st_size > 32 * 1024 * 1024:
        raise ValueError("Use a small unstaged fixture and a new output path")
    with ZipFile(source) as native:
        entries = native.infolist()
        if len(entries) > 32 or sum(entry.file_size for entry in entries) > 32 * 1024 * 1024:
            raise ValueError("Unexpected fixture package size")
        names = set()
        for entry in entries:
            name = entry.filename
            if (
                "\\" in name
                or ":" in name
                or entry.is_dir()
                or PurePosixPath(name).is_absolute()
                or ".." in PurePosixPath(name).parts
                or name in names
            ):
                raise ValueError("Invalid or duplicate package member")
            names.add(name)
        if "mod.json" not in names or f"{LANG}/en_us.json" not in names:
            raise ValueError("Missing whole ZIP fixture metadata")
        if native.getinfo("mod.json").file_size > 4096:
            raise ValueError("Oversized fixture metadata")
        info = json.loads(native.read("mod.json"))
        if not isinstance(info, dict) or info.get("id") != "host-whole-zip-fixture":
            raise ValueError("Wrong fixture package identity")
        synthetic = [f"{LANG}/zz_test_{i:02d}.json" for i in range(LOCALES)]
        if names.intersection(synthetic):
            raise ValueError("Stage only the unstaged package")
        empty = json.dumps({TITLE: ""}, separators=(",", ":")).encode("ascii")
        payload = json.dumps({TITLE: "x" * (LIMIT - len(empty))}, separators=(",", ":")).encode("ascii")
        if len(payload) != LIMIT:
            raise ValueError("Unexpected synthetic language asset length")
        # Each resource is within the individual input cap, and the sum is 264 MiB,
        # above the 256 MiB hashed-catalog cap. English remains small and readable.
        with ZipFile(output, "x", compression=ZIP_DEFLATED, compresslevel=1) as staged:
            for entry in entries:
                staged.writestr(entry, native.read(entry))
            for name in synthetic:
                staged.writestr(name, payload)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        stage(args.source, args.output)
    except (OSError, ValueError, BadZipFile, KeyError, TypeError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
