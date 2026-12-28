#!/usr/bin/env python3
"""Ensure engine/pumpkin/assets/datapack is populated and clamp submodule mtimes.

Git checkouts give engine/pumpkin files current wall-clock mtimes, and extracting
the vanilla datapack inside pumpkin-data/build.rs writes fresh mtimes too. Both
defeat Cargo's mtime-based fingerprinting across cached CI builds even when the
pumpkin submodule SHA is unchanged.

Preparing assets/datapack ahead of Cargo and clamping all engine/pumpkin file
and directory mtimes (bottom-up) to the submodule commit timestamp makes Cargo's
path-dependency fingerprints match across runs.
"""
from __future__ import annotations

import argparse
import io
import os
import shutil
import subprocess
import zipfile
from pathlib import Path


def _safe_extract_data(server_jar: Path, mc_version: str, datapack_dir: Path) -> None:
    inner_name = f"META-INF/versions/{mc_version}/server-{mc_version}.jar"
    with zipfile.ZipFile(server_jar, "r") as outer:
        inner_bytes = outer.read(inner_name)

    datapack_dir.mkdir(parents=True, exist_ok=True)
    root = datapack_dir.resolve()
    with zipfile.ZipFile(io.BytesIO(inner_bytes), "r") as inner:
        for info in inner.infolist():
            name = info.filename
            if not name.startswith("data/") or info.is_dir():
                continue
            target = (root / name).resolve()
            if root not in target.parents:
                raise ValueError(f"Refusing path outside datapack root: {name}")
            target.parent.mkdir(parents=True, exist_ok=True)
            with inner.open(info, "r") as src, open(target, "wb") as dst:
                shutil.copyfileobj(src, dst)


def _copy_conventional_tags(assets_dir: Path, datapack_dir: Path) -> None:
    src = assets_dir / "conventional_tags" / "data" / "c"
    dst = datapack_dir / "data" / "c"
    if src.is_dir() and not dst.is_dir():
        shutil.copytree(src, dst)


def ensure_datapack(pumpkin_dir: Path, server_jar: Path, mc_version: str) -> bool:
    assets_dir = pumpkin_dir / "assets"
    datapack_dir = assets_dir / "datapack"
    marker = datapack_dir / ".mmc-version"
    mc_data = datapack_dir / "data" / "minecraft"
    if marker.is_file() and marker.read_text(encoding="utf-8").strip() == mc_version and mc_data.is_dir():
        _copy_conventional_tags(assets_dir, datapack_dir)
        return False
    if datapack_dir.exists():
        shutil.rmtree(datapack_dir)
    _safe_extract_data(server_jar, mc_version, datapack_dir)
    _copy_conventional_tags(assets_dir, datapack_dir)
    marker.write_text(f"{mc_version}\n", encoding="utf-8")
    return True


def clamp_mtimes(pumpkin_dir: Path, timestamp: int) -> int:
    count = 0
    ts = (timestamp, timestamp)
    use_no_follow = os.utime in os.supports_follow_symlinks

    def _set(path: str) -> bool:
        try:
            if use_no_follow:
                os.utime(path, ts, follow_symlinks=False)
            elif not os.path.islink(path):
                os.utime(path, ts)
            else:
                return False
            return True
        except OSError:
            return False

    for dirpath, _dirnames, filenames in os.walk(pumpkin_dir, topdown=False):
        rel = os.path.relpath(dirpath, pumpkin_dir)
        parts = Path(rel).parts if rel != "." else ()
        if ".git" in parts:
            continue
        for name in filenames:
            if name == ".git":
                continue
            if _set(os.path.join(dirpath, name)):
                count += 1
        if rel != "." and _set(dirpath):
            count += 1
    return count


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pumpkin", required=True, type=Path)
    parser.add_argument("--server-jar", required=True, type=Path)
    parser.add_argument("--mc-version", required=True)
    args = parser.parse_args()

    extracted = ensure_datapack(args.pumpkin, args.server_jar, args.mc_version)
    ts_str = subprocess.check_output(
        ["git", "-C", str(args.pumpkin), "log", "-1", "--format=%ct"],
        text=True,
    ).strip()
    ts = int(ts_str)
    clamped = clamp_mtimes(args.pumpkin, ts)
    action = "extracted" if extracted else "cached"
    print(f"prep-pumpkin-datapack: datapack={action}, clamped {clamped} paths to mtime={ts}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
