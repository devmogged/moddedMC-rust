#!/usr/bin/env python3
"""Ensure engine/pumpkin/assets/datapack is populated before Cargo.

Do not backdate local source or generated assets. After restoring a Cargo cache,
CI refreshes local inputs against its actual build references using
ci-cache-helper.py, including this generated directory.
"""
from __future__ import annotations

import argparse
import io
import shutil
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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pumpkin", required=True, type=Path)
    parser.add_argument("--server-jar", required=True, type=Path)
    parser.add_argument("--mc-version", required=True)
    args = parser.parse_args()

    extracted = ensure_datapack(args.pumpkin, args.server_jar, args.mc_version)
    action = "extracted" if extracted else "cached"
    print(f"prep-pumpkin-datapack: datapack={action}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
