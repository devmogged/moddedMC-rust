#!/usr/bin/env python3
"""Helpers for sound Cargo cache reuse in CI."""

from __future__ import annotations

import argparse
import os
import stat
import subprocess
import time
from pathlib import Path

# Extensions to prune from target/debug/build before caching (bulky executables & PDBs).
PRUNE_EXTENSIONS = {".exe", ".pdb", ".dwp", ".dsym"}
KEEP_EXTENSIONS = {
    ".a",
    ".d",
    ".dll",
    ".dylib",
    ".h",
    ".inc",
    ".json",
    ".lib",
    ".o",
    ".obj",
    ".rlib",
    ".rmeta",
    ".rs",
    ".so",
    ".toml",
    ".txt",
    ".wasm",
}


def _walk_error(error: OSError) -> None:
    raise error


def _newest_cache_reference(targets: list[Path]) -> int | None:
    """Return newest restored file timestamp, without altering cached bytes or times."""
    newest = None
    for target in targets:
        try:
            info = target.lstat()
        except FileNotFoundError:
            continue
        if not stat.S_ISDIR(info.st_mode) or target.resolve() != target:
            raise ValueError(f"Expected a regular Cargo target directory: {target}")
        for dirname, dirs, files in os.walk(target, followlinks=False, onerror=_walk_error):
            # Do not traverse symlinks. Their timestamps can still be references.
            paths = [Path(dirname) / name for name in files]
            paths += [Path(dirname) / name for name in dirs
                      if (Path(dirname) / name).is_symlink()]
            for path in paths:
                info = path.lstat()
                if not (stat.S_ISREG(info.st_mode) or stat.S_ISLNK(info.st_mode)):
                    raise ValueError(f"Unexpected cached Cargo entry: {path}")
                newest = info.st_mtime_ns if newest is None else max(newest, info.st_mtime_ns)
    return newest


def _tracked_sources(root: Path) -> list[Path]:
    git = ["git", "-C", str(root)]
    toplevel = subprocess.check_output([*git, "rev-parse", "--show-toplevel"],
                                       text=True).rstrip("\r\n")
    if Path(toplevel).resolve() != root:
        raise ValueError(f"Expected a complete Git checkout root: {root}")
    output = subprocess.check_output([*git, "ls-files", "-s", "-z"])
    files = []
    for entry in output.split(b"\0"):
        if not entry:
            continue
        meta, sep, raw_path = entry.partition(b"\t")
        parts = meta.split()
        if not sep or len(parts) != 3 or parts[2] != b"0":
            raise ValueError("Expected stage-0 Git index entries")
        mode, _, _ = parts
        if mode in (b"160000", b"120000"):
            continue  # Explicit nested checkout roots are listed separately; never touch links.
        if mode not in (b"100644", b"100755"):
            raise ValueError("Unexpected tracked Git file mode")
        relative = Path(os.fsdecode(raw_path))
        if relative.anchor or ".." in relative.parts or not relative.parts:
            raise ValueError("Unexpected tracked Git path")
        path = root / relative
        if root not in path.parents or not stat.S_ISREG(path.lstat().st_mode):
            raise ValueError(f"Expected a tracked regular source file: {path}")
        files.append(path)
    return files


def refresh_local_mtimes(target_roots: list[Path], source_roots: list[Path],
                         generated_roots: list[Path]) -> None:
    """Make mutable checkout inputs newer than restored Cargo dep-info.

    Cargo's path-source freshness compares mtimes against the cached build
    reference, not against a previous source mtime. A content-derived timestamp
    in the past can therefore hide changed bytes. Do not bless an entire
    partially built workspace with a source-only cache manifest either.
    """
    start = time.perf_counter()
    targets = [path.absolute() for path in target_roots]
    newest = _newest_cache_reference(targets)
    scan_seconds = time.perf_counter() - start
    if newest is None:
        print(f"Cargo local freshness: no target file references ({scan_seconds:.3f}s scan)")
        return
    stamp = time.time_ns()
    if newest >= stamp:
        raise ValueError("Restored Cargo reference timestamp is not earlier than the current clock")

    roots = [path.absolute() for path in source_roots]
    files: set[Path] = set()
    dirs: set[Path] = set(roots)
    for root in roots:
        if root.resolve(strict=True) != root:
            raise ValueError(f"Expected a canonical checkout root: {root}")
        for path in _tracked_sources(root):
            files.add(path)
            parent = path.parent
            while parent != root:
                dirs.add(parent)
                parent = parent.parent
    for supplied in generated_roots:
        generated = supplied.absolute()
        if not any(root in generated.parents for root in roots):
            raise ValueError(f"Generated input is outside the selected Git roots: {generated}")
        try:
            info = generated.lstat()
        except FileNotFoundError:
            continue  # Nothing cached locally; the ordinary build can generate it.
        if not stat.S_ISDIR(info.st_mode) or generated.resolve(strict=True) != generated:
            raise ValueError(f"Expected a regular generated input directory: {generated}")
        for dirname, dirnames, filenames in os.walk(generated, followlinks=False, onerror=_walk_error):
            directory = Path(dirname)
            dirs.add(directory)
            for name in dirnames:
                if not stat.S_ISDIR((directory / name).lstat().st_mode):
                    raise ValueError(f"Unexpected generated input directory: {directory / name}")
            for name in filenames:
                path = directory / name
                if not stat.S_ISREG(path.lstat().st_mode):
                    raise ValueError(f"Unexpected generated input file: {path}")
                files.add(path)
        dirs.update(parent for parent in generated.parents if any(root in parent.parents for root in roots))

    # Validate source paths (including parents) before changing any timestamp.
    for path in dirs | files:
        if any(path == target or target in path.parents for target in targets):
            raise ValueError(f"Source path overlaps the cached Cargo target: {path}")
    # Every file parent is covered, and final file kind was checked with lstat.
    for directory in dirs:
        if directory.resolve(strict=True) != directory:
            raise ValueError(f"Refusing aliased local source directory: {directory}")

    def refresh(path: Path, directory: bool) -> bool:
        info = path.lstat()
        if not (stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode)):
            raise ValueError(f"Local source changed kind: {path}")
        if info.st_mtime_ns > newest:
            return False
        os.utime(path, ns=(info.st_atime_ns, stamp))
        if path.lstat().st_mtime_ns <= newest:
            raise ValueError(f"Local source mtime did not advance beyond the cached reference: {path}")
        return True

    touched = sum(refresh(path, False) for path in sorted(files))
    touched += sum(refresh(path, True) for path in sorted(dirs, key=lambda p: (-len(p.parts), p)))
    elapsed = time.perf_counter() - start
    print(f"Cargo local freshness: {len(files)} files, {len(dirs)} directories, "
          f"{touched} refreshed; {scan_seconds:.3f}s target scan, {elapsed:.3f}s total")


def prune_target(root: Path, max_bin_bytes: int) -> None:
    """Drop bulky test/app executables and PDBs before uploading the Cargo cache.

    Keeps `.rlib`, `.rmeta`, proc-macros, and build-script outputs for both
    dependencies and workspace crates so subsequent runs skip recompiling
    untouched crates.
    """
    if not root.is_dir():
        print(f"Target build dir {root} does not exist; skipping prune")
        return
    removed_files = 0
    removed_bytes = 0
    for dirpath, _, filenames in os.walk(root):
        for name in filenames:
            path = Path(dirpath) / name
            suffix = path.suffix.lower()
            try:
                size = path.stat().st_size
            except OSError:
                continue
            should_prune = suffix in PRUNE_EXTENSIONS
            if not should_prune and suffix not in KEEP_EXTENSIONS and size >= max_bin_bytes:
                if Path(dirpath).name == "out" and not name.startswith("build_script_"):
                    should_prune = True
            if should_prune:
                try:
                    path.unlink()
                    removed_files += 1
                    removed_bytes += size
                except OSError:
                    continue
    mb = removed_bytes / (1024 * 1024)
    print(f"Pruned {removed_files} bulky artifacts ({mb:.1f} MiB) from {root}")


def main() -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)
    refresh = sub.add_parser("refresh-local-mtimes")
    refresh.add_argument("--target-root", action="append", type=Path, required=True)
    refresh.add_argument("--source-root", action="append", type=Path, default=[])
    refresh.add_argument("--generated-root", action="append", type=Path, default=[])
    prune = sub.add_parser("prune-target")
    prune.add_argument("--root", default="target/debug/build")
    prune.add_argument("--max-bin-mb", type=int, default=4)
    args = parser.parse_args()
    if args.cmd == "refresh-local-mtimes":
        refresh_local_mtimes(args.target_root, args.source_root or [Path(".")], args.generated_root)
    elif args.cmd == "prune-target":
        prune_target(Path(args.root), args.max_bin_mb * 1024 * 1024)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
