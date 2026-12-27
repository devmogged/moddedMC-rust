"""Verify the stock client's pinned 26.4.1 Loom files without starting Gradle."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from port_jar import safe_path

LOOM = Path("caches/fabric-loom")
# Mojang release 26.4.1 version metadata SHA-1: 2e78ccd27d8b41f8450ba452a9d47689ee544578.
# Loom names its asset index by the Minecraft version and Mojang asset-index ID.
CLIENT = ("26.4.1/minecraft-client.jar", 42629497, "c51ee711a01fe08367403248f57ab6be85b372ac")
INDEX = ("assets/indexes/26.4.1-36.json", 626816, "0ce67b61b37acccf33b9851b92095c2b8343f9a9")
DIST = Path("wrapper/dists/gradle-9.9.1-bin/3ls9ph24bttoftw55f7whsyo0")


def _objects(index):
    entries = json.loads(index)["objects"].values()
    objects = {entry["hash"]: entry["size"] for entry in entries}
    if not all(re.fullmatch("[0-9a-f]{40}", digest) for digest in objects):
        raise ValueError("invalid stock object digest")
    return objects


def _object_name(digest):
    return f"assets/objects/{digest[:2]}/{digest}"


def inspect(home, destination=None, *, export=None, restore=None):
    """Only the trusted index determines object paths. Never traverse a user's Gradle tree."""
    source = safe_path(home.absolute(), directory=True) / LOOM
    missing, changed = [], []

    def check(name, size, digest):
        path = safe_path(source / name)
        if not path.exists():
            missing.append(name)
            return
        if path.stat().st_size != size:
            changed.append(name)
            return
        with path.open("rb") as stream:
            data = stream.read(size + 1)
        if len(data) != size or hashlib.sha1(data).hexdigest() != digest:
            changed.append(name)
            return
        if destination:
            target = destination / LOOM / name
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(data)
        return data

    index = check(*INDEX)
    client = check(*CLIENT) is not None
    verified, expected = 0, None
    parts, needed = {}, set()
    if index is not None:
        objects = _objects(index)
        expected = len(objects)
        # Each part is raw bytes in digest order. Only the pinned index controls
        # which files can be read or written and exactly how many bytes per file.
        for digest, size in sorted(objects.items()):
            prefix = digest[:2]
            parts.setdefault(prefix, []).append((digest, size))
            name = _object_name(digest)
            data = check(name, size, digest)
            if data is None:
                needed.add(prefix)
            else:
                verified += 1
                if export is not None:
                    with (export / _part_name(prefix)).open("ab") as stream:
                        stream.write(data)
    if restore is not None:
        if not index or not client or changed:
            raise ValueError("restore requires the pinned index and client and cannot overwrite damaged files")
        return _restore(home, source, restore, parts, needed)
    return dict(client_verified=client, index_verified=index is not None,
                objects_verified=verified, objects_expected=expected,
                required_parts=sorted(needed),
                missing=len(missing), changed=len(changed), missing_sample=missing[:3], changed_sample=changed[:3])


def _part_name(prefix):
    return f"{INDEX[2]}-{prefix}.part"


_GIT_REPOSITORY_OVERRIDES = {
    "GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_QUARANTINE_PATH",
}


def _private_directory(path):
    """Require an actual checkout-local ignore rule, not transient/global exclusions."""
    # A worktree can be selected without an on-disk .git marker. Do not
    # classify such an ambient repository/index context as private storage.
    if any(key.upper() in _GIT_REPOSITORY_OVERRIDES and value for key, value in os.environ.items()):
        raise ValueError("ambient Git repository override; use the normal checkout context for private storage")
    for root in (path, *path.parents):
        marker = root / ".git"
        try:
            marker.lstat()
        except FileNotFoundError:
            continue
        # A normal linked worktree has a .git file. Reject a redirected
        # symlink or unusual marker instead of treating it as no checkout.
        if marker.is_symlink() or not (marker.is_dir() or marker.is_file()):
            raise ValueError("cannot verify private storage checkout marker")
        break
    else:
        return
    relative = path.relative_to(root)
    if relative == Path("."):
        raise ValueError("choose a parent under ignored storage or outside a checkout")
    # -C changes the working directory, not Git's inherited repository
    # or config. Bind both read-only commands to the discovered checkout.
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_OPTIONAL_LOCKS="0")
    # Require the checkout's .gitignore or info/exclude, not a global or
    # command-specific excludes file that may disappear before git add.
    git = ["git", "-C", str(root), "-c", f"core.excludesFile={os.devnull}"]
    top = subprocess.run([*git, "rev-parse", "--show-toplevel"], env=env,
                         text=True, encoding="utf-8", capture_output=True)
    if top.returncode:
        raise ValueError("cannot verify actual checkout for private storage")
    actual = Path(top.stdout.rstrip("\r\n"))
    if not actual.is_absolute() or actual.resolve(strict=True) != root.resolve(strict=True):
        raise ValueError("cannot verify actual checkout for private storage")
    ignored = subprocess.run([*git, "check-ignore", "-q", "--", relative.as_posix() + "/"], env=env)
    if ignored.returncode:
        raise ValueError("choose a parent under ignored storage or outside a checkout")


def _publish(path, data):
    # A concurrent restore must never overwrite an object or expose partial bytes.
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    safe_path(path)
    tmp = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    try:
        with tmp:
            tmp.write(data)
        os.link(tmp.name, path)
        return True
    except FileExistsError:
        return False
    finally:
        Path(tmp.name).unlink()


def _private_restore_targets(home, source, needed):
    _private_directory(home)
    # The home may be ignored by an outer checkout while a nested checkout
    # inside a needed object prefix ignores nothing. Check every actual
    # target ancestor below home before publishing any part. At most 256
    # prefixes plus the shared directories need metadata probes.
    directories = set()
    for prefix in needed:
        target = source / "assets/objects" / prefix
        directories.update(parent for parent in (target, *target.parents)
                           if parent != home and parent.is_relative_to(home))
    for directory in sorted(directories):
        try:
            (directory / ".git").lstat()
        except FileNotFoundError:
            continue
        raise ValueError("nested Git checkout in private stock restore destination")


def _restore(home, source, folder, parts, needed):
    folder = safe_path(folder.absolute(), directory=True)
    if not folder.is_dir():
        raise ValueError("missing private asset parts directory")
    _private_restore_targets(home.absolute(), source, needed)
    restored, invalid = 0, []
    for prefix in sorted(needed):
        part = safe_path(folder / _part_name(prefix))
        if not part.exists():
            continue
        if part.stat().st_size != sum(size for _, size in parts[prefix]):
            invalid.append(prefix)
            continue
        with part.open("rb") as stream:
            for digest, size in parts[prefix]:
                data = stream.read(size)
                if len(data) != size or hashlib.sha1(data).hexdigest() != digest:
                    invalid.append(prefix)
                    break
                path = safe_path(source / _object_name(digest))
                if not path.exists() and _publish(path, data):
                    restored += 1
    report = inspect(home)
    return dict(report, objects_restored=restored, invalid_parts=invalid)


def verify(home):
    report = inspect(home)
    if report["missing"] or report["changed"]:
        raise ValueError(f"stock game inputs incomplete ({report['missing']} missing, {report['changed']} changed). "
                         "Run mmc_port.py stock-inputs --gradle-home HOME before building.")
    return report


def verify_worker(home):
    if not home.is_absolute():
        raise ValueError("expected absolute offline Gradle home")
    if not wrapper_present(home):
        raise ValueError("stock wrapper is missing from the offline Gradle cache")
    return verify(home)


def stage(home, output, *, assets_only=False):
    """Publish only verified game files to a fresh private staging directory."""
    output = safe_path(output.absolute(), directory=True)
    if output.exists() or output.is_relative_to(home.resolve()):
        raise ValueError("choose a new private directory outside the source Gradle home")
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        target = Path(tmp)
        # A rule for the final directory alone leaves the temporary copy visible to git add.
        _private_directory(output)
        _private_directory(target)
        report = inspect(home, export=target) if assets_only else inspect(home, target)
        if report["missing"] or report["changed"]:
            raise ValueError("stock game inputs incomplete, no files published")
        if assets_only:
            report.update(parts_exported=len(list(target.iterdir())), index_sha1=INDEX[2])
        target.rename(output)
    return report


def wrapper_present(home):
    return all(safe_path(home / DIST / name).is_file() for name in (
        "gradle-9.9.1-bin.zip.ok", "gradle-9.9.1/lib/gradle-launcher-9.9.1.jar"))
