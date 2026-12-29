"""Reproduce the pinned BUJA blockstate asset estimate (not runtime counts)."""
import argparse
import hashlib
import io
import json
import math
import os
import pathlib
import re
import tempfile
import urllib.request
import zipfile


def estimate(jar):
    blocks = total = 0
    with zipfile.ZipFile(jar) as archive:
        for name in archive.namelist():
            if not re.fullmatch(r"assets/[^/]+/blockstates/.+\.json", name):
                continue
            data = json.loads(archive.read(name))
            domains = {}

            def add(key, value):
                domains.setdefault(key, set()).update(str(value).lower().split("|"))

            def condition(value):
                if isinstance(value, list):
                    for child in value:
                        condition(child)
                elif isinstance(value, dict):
                    for key, child in value.items():
                        if key in ("OR", "AND"):
                            condition(child)
                        elif isinstance(child, (str, bool, int)):
                            add(key, child)

            for key in data.get("variants", {}):
                for pair in key.split(","):
                    if "=" in pair:
                        add(*pair.split("=", 1))
            for part in data.get("multipart", []):
                condition(part.get("when", {}))
            blocks += 1
            total += math.prod(map(len, domains.values()))
    return blocks, total


def cache_download(row, jar):
    request = urllib.request.Request(row["url"], headers={"User-Agent": "moddedMC-rust/state-id-audit"})
    with tempfile.TemporaryDirectory(dir=jar.parent, prefix=".state-id-") as work:
        candidate = pathlib.Path(work) / "download.jar"
        digest = hashlib.sha1()
        with urllib.request.urlopen(request, timeout=90) as response, candidate.open("xb") as output:
            for chunk in iter(lambda: response.read(1024 * 1024), b""):
                digest.update(chunk)
                output.write(chunk)
        if digest.hexdigest() != row["sha1"]:
            raise ValueError(f"Checksum mismatch: {jar}")
        # Link atomically without replacing an entry that another writer published.
        try:
            os.link(candidate, jar)
        except FileExistsError:
            pass  # The caller validates the existing entry, even if it is invalid.
        except OSError as error:
            raise OSError(f"Cannot publish verified cache entry without replacing: {jar}") from error


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=pathlib.Path, required=True)
    parser.add_argument("--download", action="store_true")
    args = parser.parse_args()
    root = pathlib.Path(__file__).resolve().parents[1]
    rows = json.loads((root / "docs/STATE-IDS-INVENTORY.json").read_text(encoding="utf-8"))
    args.cache.mkdir(parents=True, exist_ok=True)
    all_blocks = all_states = 0
    for row in rows:
        file_id = row["version_id"].removeprefix("CF ")
        jar = args.cache / f"{row['id']}-{file_id}.jar"
        if not jar.exists() and not jar.is_symlink():
            if not args.download:
                raise FileNotFoundError(jar)
            cache_download(row, jar)
        # Use one immutable snapshot for both verification and estimation;
        # reopening the pathname could parse a different cache entry.
        snapshot = jar.read_bytes()
        if hashlib.sha1(snapshot).hexdigest() != row["sha1"]:
            raise ValueError(f"Checksum mismatch: {jar}")
        with io.BytesIO(snapshot) as verified:
            blocks, states = estimate(verified)
        if (blocks, states) != (row["blocks"], row["estimate"]):
            raise ValueError(f"Estimate drift: {row['name']}: {(blocks, states)}")
        all_blocks += blocks
        all_states += states
        print(f"{row['name']}: {blocks} files, {states} combinations")
    print(f"Total: {all_blocks} blockstate files, {all_states} visible combinations")


if __name__ == "__main__":
    main()
