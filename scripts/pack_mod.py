#!/usr/bin/env python3
"""Fast incremental .mmc mod packer (drop-in Python equivalent of scripts/pack-mod.ps1).

Eliminates PowerShell startup, redundant `cargo pkgid` / `cargo metadata` invocations,
and slow Deflate recompression of local dev/pack artifacts while producing a valid
`.mmc` archive (mod.json + <os>-<arch>.<ext> + data/** + assets/** + LICENSE.md).
"""

import argparse
import json
import os
import platform
import re
import subprocess
import sys
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ABI_RE = re.compile(r"ABI_VERSION:\s*u32\s*=\s*(\d+)")
DEP_RE = re.compile(r"^[a-z0-9_.-]+\Z")


def host_lib_spec() -> tuple[str, str, str]:
    sysname = sys.platform
    if sysname.startswith("linux"):
        os_name, prefix, ext = "linux", "lib", "so"
    elif sysname == "darwin":
        os_name, prefix, ext = "macos", "lib", "dylib"
    elif sysname in ("win32", "cygwin"):
        os_name, prefix, ext = "windows", "", "dll"
    else:
        raise ValueError(f"Unsupported OS: {sysname}")

    machine = platform.machine().lower()
    if machine in ("x86_64", "amd64"):
        arch = "x86_64"
    elif machine in ("aarch64", "arm64"):
        arch = "aarch64"
    else:
        raise ValueError(f"Unsupported architecture: {machine}")
    return os_name, f"{os_name}-{arch}.{ext}", f"{prefix}{{stem}}.{ext}"


def read_abi_version(root: Path) -> int:
    text = (root / "api" / "src" / "abi.rs").read_text(encoding="utf-8")
    m = ABI_RE.search(text)
    if not m:
        raise ValueError("Could not locate ABI_VERSION in api/src/abi.rs")
    return int(m.group(1))


def read_crate_version(crate_root: Path, root: Path) -> str:
    cargo_toml = crate_root / "Cargo.toml"
    data = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    pkg = data.get("package", {})
    version = pkg.get("version")
    if isinstance(version, str):
        return version
    if isinstance(version, dict) and version.get("workspace") is True:
        ws = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
        ws_ver = ws.get("workspace", {}).get("package", {}).get("version")
        if isinstance(ws_ver, str):
            return ws_ver
    raise ValueError(f"Could not determine package version from {cargo_toml}")


def resolve_dependencies(crate: str, explicit: list[str] | None, root: Path) -> list[str]:
    if explicit is not None:
        raw = [part.strip() for item in explicit for part in item.split(",") if part.strip()]
    else:
        dep_file = root / "scripts" / "mod-dependencies.json"
        if dep_file.is_file():
            mapping = json.loads(dep_file.read_text(encoding="utf-8"))
            raw = list(mapping.get(crate, ()))
        else:
            raw = []
    deps: list[str] = []
    seen: set[str] = set()
    for dep in raw:
        if not DEP_RE.match(dep) or dep == crate or dep in seen:
            raise ValueError(f"Invalid, self or duplicate dependency: {dep}")
        seen.add(dep)
        deps.append(dep)
    if len(deps) > 32:
        raise ValueError("Too many dependencies (maximum 32)")
    return deps


def resolve_target_dir(root: Path, manifest_path: Path | None) -> Path:
    env_dir = os.environ.get("CARGO_TARGET_DIR")
    if env_dir:
        return Path(env_dir).resolve()
    if manifest_path is not None:
        return (manifest_path.parent / "target").resolve()
    return (root / "target").resolve()


def profile_subdir(profile: str) -> str:
    return "debug" if profile == "dev" else profile


def collect_resource_files(crate_root: Path) -> list[tuple[Path, str]]:
    resources_root = crate_root / "resources"
    entries: list[tuple[Path, str]] = []
    for sub in ("data", "assets"):
        base = resources_root / sub
        if not base.is_dir():
            continue
        for dirpath, dirnames, filenames in os.walk(base):
            dirnames.sort()
            filenames.sort()
            for fname in filenames:
                full = Path(dirpath) / fname
                rel = full.relative_to(resources_root).as_posix()
                entries.append((full, rel))
    return entries


def pack_crate(
    *,
    crate: str,
    root: Path = ROOT,
    out_dir: Path | None = None,
    profile: str = "pack",
    dependencies: list[str] | None = None,
    features: list[str] | None = None,
    manifest_path: Path | None = None,
    no_build: bool = False,
    deflate: bool | None = None,
) -> Path:
    if manifest_path is not None:
        manifest_path = manifest_path.resolve()
        crate_root = manifest_path.parent
    else:
        crate_root = root / "mods" / crate

    if not (crate_root / "Cargo.toml").is_file():
        raise FileNotFoundError(f"Missing Cargo.toml at {crate_root}")

    if not no_build:
        cmd = ["cargo"]
        if manifest_path is not None:
            cmd.extend(["rustc", "--profile", profile, "-p", crate, "--manifest-path", str(manifest_path)])
            if features:
                cmd.extend(["--features", ",".join(features)])
            cmd.extend(["--lib", "--", f"-Cmetadata={manifest_path}"])
        else:
            cmd.extend(["build", "--profile", profile, "-p", crate])
            if features:
                cmd.extend(["--features", ",".join(features)])
        subprocess.run(cmd, cwd=root, check=True)

    target_dir = resolve_target_dir(root, manifest_path)
    _, entry_lib_name, file_pattern = host_lib_spec()
    stem = crate.replace("-", "_")
    lib_path = target_dir / profile_subdir(profile) / file_pattern.format(stem=stem)
    if not lib_path.is_file():
        raise FileNotFoundError(f"Built library not found: {lib_path}")

    version = read_crate_version(crate_root, root)
    abi = read_abi_version(root)
    deps = resolve_dependencies(crate, dependencies, root)

    metadata: dict[str, object] = {"id": crate, "version": version, "abi": abi}
    if deps:
        metadata["dependencies"] = deps
    metadata_bytes = json.dumps(metadata, separators=(",", ":")).encode("utf-8")

    dest_dir = (out_dir if out_dir is not None else root / "target" / "mods").resolve()
    dest_dir.mkdir(parents=True, exist_ok=True)
    out_path = dest_dir / f"{crate}.mmc"

    use_deflate = (profile == "release") if deflate is None else deflate
    compression = zipfile.ZIP_DEFLATED if use_deflate else zipfile.ZIP_STORED

    fd, tmp_name = tempfile.mkstemp(prefix=f".{crate}.", suffix=".mmc.tmp", dir=dest_dir)
    os.close(fd)
    tmp_path = Path(tmp_name)
    try:
        with zipfile.ZipFile(tmp_path, "w", compression=compression) as zf:
            zf.writestr("mod.json", metadata_bytes)
            zf.write(lib_path, entry_lib_name)
            for full, rel in collect_resource_files(crate_root):
                zf.write(full, rel)
            license_path = crate_root / "LICENSE.md"
            if license_path.is_file():
                zf.write(license_path, "LICENSE.md")
        os.replace(tmp_path, out_path)
    finally:
        if tmp_path.exists():
            tmp_path.unlink(missing_ok=True)
    return out_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("-c", "--crate", required=True, help="Mod crate name (e.g. refinedstorage)")
    parser.add_argument("-o", "--out-dir", type=Path, help="Output directory (default: target/mods)")
    parser.add_argument("--profile", default="pack", help="Cargo profile (default: pack; e.g. dev, pack, release)")
    parser.add_argument("--release", action="store_true", help="Shorthand for --profile release --deflate")
    parser.add_argument("--dependencies", action="append", help="Override runtime dependencies (comma-separated)")
    parser.add_argument("--features", action="append", help="Cargo features to enable")
    parser.add_argument("--manifest-path", type=Path, help="Optional isolated Cargo.toml path")
    parser.add_argument("--no-build", action="store_true", help="Skip cargo build and repack the existing library")
    parser.add_argument("--deflate", dest="deflate", action="store_true", default=None, help="Compress entries with Deflate")
    parser.add_argument("--store", dest="deflate", action="store_false", help="Store entries uncompressed for fastest local iteration")
    args = parser.parse_args(argv)

    profile = "release" if args.release else args.profile
    deflate = True if args.release else args.deflate
    out = pack_crate(
        crate=args.crate,
        out_dir=args.out_dir,
        profile=profile,
        dependencies=args.dependencies,
        features=args.features,
        manifest_path=args.manifest_path,
        no_build=args.no_build,
        deflate=deflate,
    )
    print(f"packed {out} ({out.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
