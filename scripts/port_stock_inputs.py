"""Verify the stock client's pinned 26.4.1 Loom files without starting Gradle."""

import ctypes
import hashlib
import json
import os
import platform
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.parse
import urllib.request
import zipfile

try:
    import fcntl
except ImportError:
    import msvcrt
    fcntl = None

from port_jar import safe_path

LOOM = Path("caches/fabric-loom")
# Mojang release 26.4.1 version metadata SHA-1: 2e78ccd27d8b41f8450ba452a9d47689ee544578.
# Loom names its asset index by the Minecraft version and Mojang asset-index ID.
CLIENT = ("26.4.1/minecraft-client.jar", 42629497, "c51ee711a01fe08367403248f57ab6be85b372ac")
INDEX = ("assets/indexes/26.4.1-36.json", 626816, "0ce67b61b37acccf33b9851b92095c2b8343f9a9")
DIST = Path("wrapper/dists/gradle-9.9.1-bin/3ls9ph24bttoftw55f7whsyo0")
READY_MARKER = ".stock-ready.json"
_RECOVERY_LOCK = ".stock-recovery.lock"
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_DRIVE_ID_RE = re.compile(r"^[A-Za-z0-9_-]{10,128}$")
_MAX_ARCHIVE_MEMBERS = 65536
_MAX_ARCHIVE_BYTES = 4 << 30  # 4 GiB safety cap for extracted payload.
RUNTIME_MIRROR_MANIFEST = "stock-runtime-mirror-26.4.1.json"
RUNTIME_MIRROR_SHA256 = "63b0d2864f96c586761cd4fb7a48e82e6b90a76021757fb8bfbb8a8811d2565a"
RUNTIME_MIRROR_FILES = 197
RUNTIME_MIRROR_MANIFEST_BYTES = 46631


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
    safe_path(path)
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


def _private_restore_targets(home, source, needed, *, destinations=()):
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
    # Archive recovery also has direct client/index/object swaps. Bind each
    # exact destination to its actual safe parent before the first swap.
    for path in destinations:
        if not path.is_relative_to(home) or path == home:
            raise ValueError("stock install destination outside private home")
        safe_path(path)
        directories.update(parent for parent in path.parents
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


def read_runtime_mirror():
    """One reviewed 26.4.1 ordinary Linux runtime closure, not a plugin or game-input cache."""
    source = safe_path(Path(__file__).absolute().with_name(RUNTIME_MIRROR_MANIFEST))
    with source.open("rb") as stream:
        raw = stream.read(RUNTIME_MIRROR_MANIFEST_BYTES + 1)
    if len(raw) != RUNTIME_MIRROR_MANIFEST_BYTES or hashlib.sha256(raw).hexdigest() != RUNTIME_MIRROR_SHA256:
        raise ValueError("changed reviewed stock runtime mirror manifest")
    manifest = json.loads(raw)
    if (manifest["format"], manifest["minecraft"], manifest["platform"]) != (1, "26.4.1", "linux-amd64"):
        raise ValueError("unexpected stock runtime mirror manifest version")
    rows = manifest["files"]
    if len(rows) != RUNTIME_MIRROR_FILES or len({row["path"] for row in rows}) != len(rows):
        raise ValueError("unexpected stock runtime mirror closure")
    return manifest


def _cached_runtime_file(home, row):
    group, artifact, version, *_ = row["coord"].split(":")
    name = Path(row["path"]).name
    folder = safe_path(home / "caches/modules-2/files-2.1" / group / artifact / version,
                       directory=True)
    if not folder.is_dir():
        raise ValueError("missing reviewed stock runtime coordinate: " + row["coord"])
    matched = None
    present = set()
    matched_names = set()
    aliases = set()
    with os.scandir(folder) as entries:
        for index, entry in enumerate(entries):
            if index >= 128:
                raise ValueError("too many cache candidates for reviewed stock runtime coordinate")
            # Gradle cache SHA-1 directory names may omit leading zeroes.
            if not re.fullmatch(r"[0-9a-f]{1,40}", entry.name):
                continue
            candidate_dir = safe_path(folder / entry.name, directory=True)
            candidate = safe_path(candidate_dir / name)
            if not candidate.is_file():
                continue
            present.add(entry.name)
            if candidate.stat().st_size != row["bytes"]:
                continue
            # Read only the exact authorized file, bounded by its reviewed size.
            with os.fdopen(os.open(candidate, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
                info = os.fstat(stream.fileno())
                if not stat.S_ISREG(info.st_mode) or info.st_size != row["bytes"]:
                    continue
                data = stream.read(row["bytes"] + 1)
            if len(data) == row["bytes"] and hashlib.sha256(data).hexdigest() == row["sha256"]:
                if matched is None:
                    matched = data
                    digest = hashlib.sha1(data).hexdigest()
                    # Gradle's full SHA-1 and its leading-zero-trimmed cache key
                    # may both exist after provisioning. Only these exact alias
                    # names can represent the same reviewed bytes twice.
                    aliases = {digest, digest.lstrip("0") or "0"}
                elif data != matched:
                    raise ValueError("ambiguous reviewed stock runtime cache file: " + row["path"])
                matched_names.add(entry.name)
                if len(matched_names) > 1 and (len(aliases) != 2 or matched_names != aliases):
                    raise ValueError("ambiguous reviewed stock runtime cache file: " + row["path"])
    if matched is None:
        raise ValueError("missing or changed reviewed stock runtime cache file: " + row["path"])
    if (present & aliases) - matched_names:
        raise ValueError("missing or changed reviewed stock runtime cache alias: " + row["path"])
    return matched


def _publish_runtime_directory(source, output):
    # Only Linux x86_64 is supported. A normal rename can silently replace an
    # existing empty directory, so require atomic no-replace publication.
    libc = ctypes.CDLL(None, use_errno=True)
    rename = getattr(libc, "renameat2", None)
    if rename is None:
        raise ValueError("atomic no-replace runtime staging is unavailable")
    rename.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint)
    rename.restype = ctypes.c_int
    if rename(-100, os.fsencode(source), -100, os.fsencode(output), 1):
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def stage_runtime_mirror(home, output):
    """Stage only the reviewed runtime Maven artifacts/descriptors from an explicit local cache."""
    if not sys.platform.startswith("linux") or platform.machine() not in ("x86_64", "amd64"):
        raise ValueError("stock runtime mirror staging requires Linux x86_64")
    home = safe_path(home.absolute(), directory=True)
    output = safe_path(output.absolute(), directory=True)
    if not home.is_dir() or output.exists() or output.is_relative_to(home):
        raise ValueError("choose a new private runtime directory outside the source Gradle home")
    manifest = read_runtime_mirror()
    _private_directory(output)
    rows = manifest["files"]
    with tempfile.TemporaryDirectory(prefix=".stock-runtime-", dir=output.parent) as tmp:
        target = Path(tmp) / "repo"
        target.mkdir(mode=0o700)
        _private_directory(target)
        directories = {target}
        for row in rows:
            dest = safe_path(target / row["path"])
            if not dest.is_relative_to(target) or dest.suffix not in (".jar", ".pom", ".module"):
                raise ValueError("unexpected reviewed stock runtime file")
            dest.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            directories.update(parent for parent in dest.parents if parent.is_relative_to(target))
            data = _cached_runtime_file(home, row)
            with dest.open("xb") as stream:
                stream.write(data)
            dest.chmod(0o400)
        for directory in sorted(directories, key=lambda path: len(path.parts), reverse=True):
            directory.chmod(0o500)
        safe_path(output, directory=True)
        _publish_runtime_directory(target, output)
    return dict(missing=0, changed=0, runtime_files=len(rows),
                runtime_bytes=sum(row["bytes"] for row in rows),
                runtime_mirror_sha256=RUNTIME_MIRROR_SHA256,
                minecraft=manifest["minecraft"], platform=manifest["platform"],
                generated_runtime_artifact=manifest["generated"])


def wrapper_present(home):
    return all(safe_path(home / DIST / name).is_file() for name in (
        "gradle-9.9.1-bin.zip.ok", "gradle-9.9.1/lib/gradle-launcher-9.9.1.jar"))


def _try_lock_fd(fd):
    if fcntl is not None:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    else:
        os.lseek(fd, 0, os.SEEK_SET)
        try:
            msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
        except PermissionError as exc:
            raise BlockingIOError from exc


def _acquire_recovery_lock(lock_path, timeout_s=300.0):
    safe_path(lock_path)
    lock_path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    safe_path(lock_path)
    fd = os.open(lock_path, os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0), 0o600)
    deadline = time.monotonic() + timeout_s
    while True:
        try:
            _try_lock_fd(fd)
            return fd
        except BlockingIOError as exc:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                os.close(fd)
                raise TimeoutError("stock asset recovery lock timed out") from exc
            time.sleep(min(0.1, remaining))


def _file_sha256(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _write_ready_marker(home, report):
    marker = safe_path(home / READY_MARKER)
    payload = {
        "schema": 1,
        "client_sha1": CLIENT[2],
        "index_sha1": INDEX[2],
        "objects_verified": report["objects_verified"],
        "objects_expected": report["objects_expected"],
        "wrapper_present": wrapper_present(home),
        "verified_at": round(time.time(), 3),
    }
    raw = (json.dumps(payload, sort_keys=True, indent=2) + "\n").encode("utf-8")
    tmp = tempfile.NamedTemporaryFile(dir=home, prefix=".stock-ready.", delete=False)
    try:
        with tmp:
            tmp.write(raw)
            tmp.flush()
            os.fsync(tmp.fileno())
        os.replace(tmp.name, marker)
    finally:
        Path(tmp.name).unlink(missing_ok=True)
    return payload


def _read_ready_marker(home):
    marker = home / READY_MARKER
    if not marker.is_file() or marker.is_symlink():
        return None
    try:
        data = json.loads(marker.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if (isinstance(data, dict) and data.get("schema") == 1
            and data.get("client_sha1") == CLIENT[2]
            and data.get("index_sha1") == INDEX[2]):
        return data
    return None


def _is_verified_file(path, size, digest):
    if not path.is_file() or path.is_symlink():
        return False
    if path.stat().st_size != size:
        return False
    with path.open("rb") as stream:
        data = stream.read(size + 1)
    return len(data) == size and hashlib.sha1(data).hexdigest() == digest


def _atomic_install_bytes(data, dst):
    safe_path(dst)
    dst.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    safe_path(dst)
    tmp = tempfile.NamedTemporaryFile(dir=dst.parent, prefix=".stock-install.", delete=False)
    try:
        with tmp:
            tmp.write(data)
            tmp.flush()
            os.fsync(tmp.fileno())
        os.replace(tmp.name, dst)
    finally:
        Path(tmp.name).unlink(missing_ok=True)


def _validate_archive_member(rel_path):
    norm = rel_path.replace("\\", "/")
    if not norm or norm.startswith("/") or ":" in norm:
        raise ValueError(f"unsafe archive member path: {rel_path}")
    parts = [p for p in norm.split("/") if p not in ("", ".")]
    if not parts or any(p == ".." for p in parts):
        raise ValueError(f"archive member escapes staging directory: {rel_path}")
    # A nested checkout would make an otherwise ignored staging tree a new
    # Git context. No pinned game file or split part needs a Git marker.
    if any(p.rstrip(" .").casefold() == ".git" for p in parts):
        raise ValueError("stock archive contains a Git checkout marker")
    return Path(*parts)


def _safe_extract_archive(archive_path, staging_dir):
    """Safely extract a verified tar/tar.gz/zip archive into a private staging directory."""
    archive_path = safe_path(Path(archive_path).absolute())
    staging_dir = safe_path(Path(staging_dir).absolute(), directory=True)
    total_bytes = 0
    count = 0

    if zipfile.is_zipfile(archive_path):
        with zipfile.ZipFile(archive_path, "r") as zf:
            for info in zf.infolist():
                if info.is_dir():
                    continue
                # Reject Unix symlinks stored in zip external attributes.
                unix_mode = (info.external_attr >> 16) & 0o170000
                if unix_mode == 0o120000:
                    raise ValueError(f"archive contains symlink member: {info.filename}")
                rel = _validate_archive_member(info.filename)
                count += 1
                total_bytes += info.file_size
                if count > _MAX_ARCHIVE_MEMBERS or total_bytes > _MAX_ARCHIVE_BYTES:
                    raise ValueError("stock archive exceeds safe member or byte bounds")
                dest = staging_dir / rel
                dest.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
                with zf.open(info, "r") as src, dest.open("wb") as dst:
                    shutil.copyfileobj(src, dst)
        return count

    if tarfile.is_tarfile(archive_path):
        with tarfile.open(archive_path, "r:*") as tf:
            for member in tf.getmembers():
                if member.isdir():
                    continue
                if not member.isfile():
                    raise ValueError(f"archive contains non-regular member: {member.name}")
                rel = _validate_archive_member(member.name)
                count += 1
                total_bytes += member.size
                if count > _MAX_ARCHIVE_MEMBERS or total_bytes > _MAX_ARCHIVE_BYTES:
                    raise ValueError("stock archive exceeds safe member or byte bounds")
                dest = staging_dir / rel
                dest.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
                extracted = tf.extractfile(member)
                if extracted is None:
                    raise ValueError(f"could not read archive member: {member.name}")
                with extracted, dest.open("wb") as dst:
                    shutil.copyfileobj(extracted, dst)
        return count

    raise ValueError("unsupported stock archive format (expected .tar, .tar.gz/.tgz, or .zip)")


def _download_archive(dest, *, drive_id=None, url=None, timeout_s=600.0):
    """Download a pinned stock archive to `dest` without hardcoding credentials or private names."""
    if drive_id:
        if not _DRIVE_ID_RE.fullmatch(drive_id):
            raise ValueError("invalid Google Drive file ID format")
        if gdown := shutil.which("gdown"):
            res = subprocess.run(
                [gdown, "--id", drive_id, "-O", str(dest), "--quiet"],
                capture_output=True, text=True, timeout=timeout_s,
            )
            if res.returncode == 0 and dest.is_file() and dest.stat().st_size > 0:
                return "gdown"
        download_url = f"https://drive.usercontent.google.com/download?id={drive_id}&export=download&confirm=t"
        source_kind = "drive-http"
    elif url:
        parsed = urllib.parse.urlparse(url)
        if parsed.scheme not in ("https", "http", "file"):
            raise ValueError("unsupported stock archive URL scheme")
        download_url = url
        source_kind = "url"
    else:
        raise ValueError("no remote stock archive source configured")

    if curl := shutil.which("curl"):
        res = subprocess.run(
            [curl, "-fsSL", "--retry", "3", "--connect-timeout", "15", "-o", str(dest), download_url],
            capture_output=True, text=True, timeout=timeout_s,
        )
        if res.returncode != 0:
            raise RuntimeError(f"stock archive download failed (curl exit {res.returncode})")
        return source_kind

    with urllib.request.urlopen(download_url, timeout=min(60.0, timeout_s)) as resp, dest.open("wb") as out:
        shutil.copyfileobj(resp, out)
    return source_kind


def _atomic_install_file(src, dst):
    safe_path(dst)
    dst.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    safe_path(dst)
    tmp = tempfile.NamedTemporaryFile(dir=dst.parent, prefix=".stock-install.", delete=False)
    try:
        with src.open("rb") as inp, tmp:
            shutil.copyfileobj(inp, tmp)
            tmp.flush()
            os.fsync(tmp.fileno())
        os.replace(tmp.name, dst)
    finally:
        Path(tmp.name).unlink(missing_ok=True)


def _locate_loom_root(staging_dir):
    """Locate the extracted Loom root whether nested at top-level or under caches/fabric-loom."""
    candidates = [
        staging_dir / LOOM,
        staging_dir / "fabric-loom",
        staging_dir,
    ]
    for child in sorted(staging_dir.iterdir()):
        if child.is_dir():
            candidates.append(child / LOOM)
            candidates.append(child / "fabric-loom")
            candidates.append(child)
    for cand in candidates:
        if (cand / INDEX[0]).is_file() or (cand / CLIENT[0]).is_file():
            return cand
    return None


def _locate_parts_root(staging_dir):
    pattern = f"{INDEX[2]}-"
    for cand in (staging_dir, *(c for c in sorted(staging_dir.iterdir()) if c.is_dir())):
        if any(p.is_file() and p.name.startswith(pattern) and p.name.endswith(".part") for p in cand.iterdir()):
            return cand
    return None


def _plan_verified_parts(home, parts_dir, index_bytes, *, staged_destinations=(),
                         repair_corrupted=True):
    """Plan verified missing/damaged objects against the prospective pinned index."""
    source = home / LOOM
    folder = safe_path(Path(parts_dir).absolute(), directory=True)
    if not folder.is_dir():
        return []
    objects = _objects(index_bytes)
    staged = set(staged_destinations)
    parts, pending = {}, {}
    for digest, size in sorted(objects.items()):
        if type(size) is not int or not 0 <= size <= _MAX_ARCHIVE_BYTES:
            raise ValueError("invalid stock object size")
        prefix = digest[:2]
        parts.setdefault(prefix, []).append((digest, size))
        dst = safe_path(source / _object_name(digest))
        if dst in staged:
            continue
        if not dst.exists():
            pending[digest] = (dst, False)
        elif repair_corrupted and not _is_verified_file(dst, size, digest):
            pending[digest] = (dst, True)
    needed = set(digest[:2] for digest in pending)
    if not needed:
        return []
    if len(pending) > _MAX_ARCHIVE_MEMBERS:
        raise ValueError("stock parts exceed safe member bound")

    # Check all bytes in every available needed part before publication,
    # including entries already present or scheduled as direct swaps.
    verified_payloads = []
    candidate_bytes = 0
    for prefix in sorted(needed):
        part = safe_path(folder / _part_name(prefix))
        if not part.is_file():
            continue
        expected = sum(size for _, size in parts[prefix])
        candidate_bytes += expected
        if candidate_bytes > _MAX_ARCHIVE_BYTES:
            raise ValueError("stock parts exceed safe byte bound")
        if part.stat().st_size != expected:
            raise ValueError(f"stock asset part size mismatch: {part.name}")
        with part.open("rb") as stream:
            for digest, size in parts[prefix]:
                data = stream.read(size)
                if len(data) != size or hashlib.sha1(data).hexdigest() != digest:
                    raise ValueError(f"stock asset part SHA-1 mismatch: {part.name}")
                if digest in pending:
                    dst, was_corrupted = pending[digest]
                    verified_payloads.append((dst, data, was_corrupted))
    return verified_payloads


def _install_verified_parts(payloads):
    for dst, data, _ in payloads:
        _atomic_install_bytes(data, dst)
    return len(payloads), sum(was_corrupted for _, _, was_corrupted in payloads)


def _verify_and_install_parts(home, parts_dir, *, repair_corrupted=True):
    """Verify every needed part completely before atomically replacing its objects."""
    home = safe_path(home.absolute(), directory=True)
    source = home / LOOM
    index_path = safe_path(source / INDEX[0])
    client_path = safe_path(source / CLIENT[0])
    if not (_is_verified_file(index_path, INDEX[1], INDEX[2]) and _is_verified_file(client_path, CLIENT[1], CLIENT[2])):
        return 0, 0
    payloads = _plan_verified_parts(home, parts_dir, index_path.read_bytes(),
                                    repair_corrupted=repair_corrupted)
    if payloads:
        _private_restore_targets(home, source, (), destinations=(dst for dst, _, _ in payloads))
    return _install_verified_parts(payloads)


def _install_from_staging(home, staging_dir, *, repair_corrupted=True):
    """Admit only pinned game files and parts, not executable Gradle distributions."""
    home = safe_path(home.absolute(), directory=True)
    source = home / LOOM

    parts_root = _locate_parts_root(staging_dir)
    loom_root = _locate_loom_root(staging_dir)
    if loom_root is None and parts_root is None:
        raise ValueError("extracted archive did not contain pinned Minecraft 26.4.1 Loom files or asset parts")

    # Pass 1: independently verify the prospective index/client and all
    # supplied pinned files before touching home. The wrapper and dependencies
    # are provisioned separately; an archive hash or marker is not a Gradle
    # distribution verification, so no archive wrapper bytes are installed.
    staged_swaps = []  # (src_path, dst_path, was_corrupted)
    index_path = safe_path(source / INDEX[0])
    client_path = safe_path(source / CLIENT[0])
    index_bytes = (index_path.read_bytes()
                   if _is_verified_file(index_path, INDEX[1], INDEX[2]) else None)
    client_ready = _is_verified_file(client_path, CLIENT[1], CLIENT[2])
    if loom_root is not None:
        for name, size, digest in (INDEX, CLIENT):
            cand = loom_root / name
            if not cand.is_file():
                continue
            if not _is_verified_file(cand, size, digest):
                raise ValueError(f"archive file failed pinned SHA-1 check: {name}")
            dst = safe_path(source / name)
            existing_valid = index_bytes is not None if name == INDEX[0] else client_ready
            install = not dst.exists() or (repair_corrupted and not existing_valid)
            if install:
                staged_swaps.append((cand, dst, dst.exists()))
                if name == INDEX[0]:
                    index_bytes = cand.read_bytes()
                else:
                    client_ready = True

        if index_bytes is not None:
            for digest, size in sorted(_objects(index_bytes).items()):
                rel = _object_name(digest)
                cand = loom_root / rel
                if not cand.is_file():
                    continue
                if not _is_verified_file(cand, size, digest):
                    raise ValueError(f"archive object failed pinned SHA-1 check: {rel}")
                dst = safe_path(source / rel)
                if not dst.exists():
                    staged_swaps.append((cand, dst, False))
                elif repair_corrupted and not _is_verified_file(dst, size, digest):
                    staged_swaps.append((cand, dst, True))

    # Parts in this same archive must be checked against prospective pinned
    # inputs before any direct file is installed. Missing parts may still be
    # supplied later. Already planned direct files need no second installation.
    payloads = []
    if parts_root is not None:
        if index_bytes is None or not client_ready:
            raise ValueError("archive parts require the prospective pinned index and client")
        payloads = _plan_verified_parts(home, parts_root, index_bytes,
                                       staged_destinations=(dst for _, dst, _ in staged_swaps),
                                       repair_corrupted=repair_corrupted)

    destinations = [dst for _, dst, _ in staged_swaps]
    destinations.extend(dst for dst, _, _ in payloads)
    if destinations:
        _private_restore_targets(home, source, (), destinations=destinations)

    # Pass 2: admission is complete for all supplied candidate writes. Atomic
    # per-file publication preserves prior bytes until their replacement is ready.
    for src_file, dst_file, _ in staged_swaps:
        _atomic_install_file(src_file, dst_file)
    p_inst, p_rep = _install_verified_parts(payloads)
    return len(staged_swaps) + p_inst, sum(was_corrupted for _, _, was_corrupted in staged_swaps) + p_rep


DEFAULT_MODAL_STOCK_VOLUME = "mmc-stock-assets"
DEFAULT_MODAL_STOCK_REMOTE_PATH = "stock-26.4.1-parts.tar"
_MODAL_NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
_MODAL_REMOTE_PATH_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._/-]{0,127}$")


def _modal_cli_env(profile=None):
    env = dict(os.environ)
    if profile:
        if not _MODAL_NAME_RE.fullmatch(profile):
            raise ValueError("invalid Modal profile name")
        env["MODAL_PROFILE"] = profile
    return env


def _modal_cli_cmd():
    exe = shutil.which("modal")
    if exe:
        return [exe]
    return [sys.executable, "-B", "-m", "modal"]


def _download_from_modal_volume(dest, *, volume, remote_path=DEFAULT_MODAL_STOCK_REMOTE_PATH,
                                profile=None, timeout_s=600.0):
    """Pull pinned stock-assets archive from a private Modal Volume without Google Drive or OAuth."""
    if not _MODAL_NAME_RE.fullmatch(volume):
        raise ValueError("invalid Modal volume name")
    if not _MODAL_REMOTE_PATH_RE.fullmatch(remote_path) or ".." in remote_path.split("/"):
        raise ValueError("invalid Modal remote path")
    env = _modal_cli_env(profile)
    dest = Path(dest)
    dest.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    cmd = [*_modal_cli_cmd(), "volume", "get", "--force", volume, remote_path, str(dest)]
    res = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=timeout_s)
    if res.returncode != 0:
        raise RuntimeError(f"modal volume get failed (exit {res.returncode}): {(res.stderr or res.stdout)[:300]}")
    if not dest.is_file() or dest.stat().st_size == 0:
        raise RuntimeError("modal volume get produced an empty or missing file")
    return "modal_volume"


def _fetch_modal_volume_sha256(tmp_dir, *, volume, remote_path=DEFAULT_MODAL_STOCK_REMOTE_PATH,
                               profile=None, timeout_s=60.0):
    """Fetch optional companion `<remote_path>.sha256` file from the private Modal Volume."""
    sha_dest = Path(tmp_dir) / "remote.sha256"
    cmd = [*_modal_cli_cmd(), "volume", "get", "--force", volume, f"{remote_path}.sha256", str(sha_dest)]
    res = subprocess.run(cmd, env=_modal_cli_env(profile), capture_output=True, text=True, timeout=timeout_s)
    if res.returncode != 0 or not sha_dest.is_file():
        return None
    token = sha_dest.read_text(encoding="utf-8").strip().split()[0].lower()
    return token if _SHA256_RE.fullmatch(token) else None


def backup_to_modal_volume(
    home,
    *,
    volume=DEFAULT_MODAL_STOCK_VOLUME,
    profile=None,
    remote_path=DEFAULT_MODAL_STOCK_REMOTE_PATH,
    timeout_s=600.0,
):
    """Verify local stock inputs, stage only pinned game files into a deterministic tar, and upload to Modal Volume."""
    if not _MODAL_NAME_RE.fullmatch(volume):
        raise ValueError("invalid Modal volume name")
    if not _MODAL_REMOTE_PATH_RE.fullmatch(remote_path) or ".." in remote_path.split("/"):
        raise ValueError("invalid Modal remote path")

    home = safe_path(Path(home).absolute(), directory=True)
    _private_directory(home)
    report = inspect(home)
    if report["missing"] or report["changed"]:
        raise ValueError(
            f"refusing Modal Volume backup of incomplete stock inputs (missing={report['missing']}, changed={report['changed']})"
        )

    env = _modal_cli_env(profile)
    # Ensure private volume exists before uploading.
    subprocess.run([*_modal_cli_cmd(), "volume", "create", volume], env=env, capture_output=True, text=True, timeout=60.0)

    with tempfile.TemporaryDirectory(prefix="mmc-stock-modal-bak-") as tmp:
        tmp_path = Path(tmp)
        os.chmod(tmp_path, 0o700)
        staged_dir = tmp_path / "staged"
        stage(home, staged_dir)
        tar_path = tmp_path / "stock-parts.tar"
        with tarfile.open(tar_path, "w") as tf:
            for item in sorted(staged_dir.rglob("*")):
                if item.is_file() and not item.is_symlink():
                    tf.add(item, arcname=item.relative_to(staged_dir).as_posix(), recursive=False)
        digest = _file_sha256(tar_path)
        sha_path = tmp_path / "stock-parts.tar.sha256"
        sha_path.write_text(f"{digest}  {Path(remote_path).name}\n", encoding="utf-8")

        for local_f, rem_p in ((tar_path, remote_path), (sha_path, f"{remote_path}.sha256")):
            res = subprocess.run(
                [*_modal_cli_cmd(), "volume", "put", "--force", volume, str(local_f), rem_p],
                env=env, capture_output=True, text=True, timeout=timeout_s,
            )
            if res.returncode != 0:
                raise RuntimeError(f"modal volume put failed (exit {res.returncode}): {(res.stderr or res.stdout)[:300]}")
        size_bytes = tar_path.stat().st_size

    return dict(
        report,
        status="backed_up",
        volume=volume,
        profile=profile,
        remote_path=remote_path,
        archive_bytes=size_bytes,
        archive_sha256=digest,
        wrapper_present=wrapper_present(home),
    )


def auto_recover(
    home,
    *,
    archive_path=None,
    drive_id=None,
    url=None,
    expected_sha256=None,
    parts_dir=None,
    modal_volume=None,
    modal_profile=None,
    modal_remote_path=DEFAULT_MODAL_STOCK_REMOTE_PATH,
    repair_corrupted=True,
    lock_dir=None,
    timeout_s=600.0,
):
    """Idempotently verify or auto-recover pinned stock assets with SHA-256 verification and atomic swap.

    Never deletes or quarantines existing cached files before confirming a verified replacement
    archive/parts source is staged and passes checksum checks. Safe across concurrent workers
    and Colab VM resets; never commits or exposes credentials or private archive names.
    """
    home = safe_path(Path(home).absolute(), directory=True)
    _private_directory(home)
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    _private_directory(home)

    # Fast path: check existing verified state without taking the cross-process recovery lock.
    pre = inspect(home)
    if pre["missing"] == 0 and pre["changed"] == 0:
        if _read_ready_marker(home) is None:
            _write_ready_marker(home, pre)
        return dict(pre, status="ready", already_ready=True, recovered=False,
                    wrapper_present=wrapper_present(home))

    # Updated workers lock the actual private home by default; older
    # workers using the sibling-parent lock are not coordinated by it.
    # An explicit shared lock directory must independently be private.
    lock_root = safe_path(Path(lock_dir).absolute(), directory=True) if lock_dir else home
    _private_directory(lock_root)
    lock_fd = _acquire_recovery_lock(lock_root / _RECOVERY_LOCK, timeout_s=min(300.0, timeout_s))
    try:
        # Re-check under the lock in case a sibling worker just completed recovery.
        current = inspect(home)
        if current["missing"] == 0 and current["changed"] == 0:
            _write_ready_marker(home, current)
            return dict(current, status="ready", already_ready=True, recovered=False,
                        wrapper_present=wrapper_present(home))

        source_used = None
        installed = 0
        repaired = 0

        # 1. Local pre-split parts directory (verifies parts completely before atomic swap).
        if parts_dir is not None:
            pdir = Path(parts_dir)
            if pdir.is_dir():
                p_inst, p_rep = _verify_and_install_parts(home, pdir, repair_corrupted=repair_corrupted)
                if p_inst:
                    installed += p_inst
                    repaired += p_rep
                    source_used = "parts"

        # 2. Local or remote verified archive (stage + verify SHA-256 + verify contents BEFORE any swap).
        after_parts = inspect(home)
        if after_parts["missing"] or after_parts["changed"]:
            if expected_sha256 is not None:
                expected_sha256 = expected_sha256.strip().lower()
                if not _SHA256_RE.fullmatch(expected_sha256):
                    raise ValueError("expected_sha256 must be a 64-character lowercase hex SHA-256 digest")

            if archive_path is not None:
                arch = safe_path(Path(archive_path).absolute())
                if not arch.is_file():
                    raise FileNotFoundError("configured stock assets archive is missing")
                if expected_sha256 is not None and _file_sha256(arch) != expected_sha256:
                    raise ValueError("stock assets archive SHA-256 checksum mismatch")
                source_used = "archive"
                with tempfile.TemporaryDirectory(dir=home, prefix=".stock-stage-") as tmp:
                    staging = Path(tmp)
                    _private_directory(staging)
                    _safe_extract_archive(arch, staging)
                    a_inst, a_rep = _install_from_staging(home, staging, repair_corrupted=repair_corrupted)
                    installed += a_inst
                    repaired += a_rep
            elif modal_volume:
                with tempfile.TemporaryDirectory(dir=home, prefix=".stock-modal-") as tmp:
                    tmp_path = Path(tmp)
                    _private_directory(tmp_path)
                    downloaded = tmp_path / "stock-assets.tar"
                    source_used = _download_from_modal_volume(
                        downloaded,
                        volume=modal_volume,
                        remote_path=modal_remote_path or DEFAULT_MODAL_STOCK_REMOTE_PATH,
                        profile=modal_profile,
                        timeout_s=timeout_s,
                    )
                    pin_sha = expected_sha256 or _fetch_modal_volume_sha256(
                        tmp_path,
                        volume=modal_volume,
                        remote_path=modal_remote_path or DEFAULT_MODAL_STOCK_REMOTE_PATH,
                        profile=modal_profile,
                    )
                    if pin_sha is not None:
                        actual_sha = _file_sha256(downloaded)
                        if actual_sha != pin_sha:
                            raise ValueError(
                                f"Modal Volume stock archive SHA-256 mismatch (expected {pin_sha[:12]}..., "
                                f"got {actual_sha[:12]}...)"
                            )
                    staging = tmp_path / "stage"
                    staging.mkdir(mode=0o700)
                    _safe_extract_archive(downloaded, staging)
                    a_inst, a_rep = _install_from_staging(home, staging, repair_corrupted=repair_corrupted)
                    installed += a_inst
                    repaired += a_rep
            elif drive_id or url:
                if not expected_sha256:
                    raise ValueError("remote stock archive recovery requires a pinned SHA-256 checksum")
                with tempfile.TemporaryDirectory(dir=home, prefix=".stock-dl-") as tmp:
                    tmp_path = Path(tmp)
                    _private_directory(tmp_path)
                    downloaded = tmp_path / "stock-assets.archive"
                    source_used = _download_archive(downloaded, drive_id=drive_id, url=url, timeout_s=timeout_s)
                    actual_sha = _file_sha256(downloaded)
                    if actual_sha != expected_sha256:
                        raise ValueError(
                            f"downloaded stock assets archive SHA-256 mismatch (expected {expected_sha256[:12]}..., "
                            f"got {actual_sha[:12]}...)"
                        )
                    staging = tmp_path / "stage"
                    staging.mkdir(mode=0o700)
                    _safe_extract_archive(downloaded, staging)
                    a_inst, a_rep = _install_from_staging(home, staging, repair_corrupted=repair_corrupted)
                    installed += a_inst
                    repaired += a_rep

        final = inspect(home)
        if final["missing"] == 0 and final["changed"] == 0:
            _write_ready_marker(home, final)
            status = "ready"
        else:
            status = "incomplete"
        return dict(
            final,
            status=status,
            already_ready=False,
            recovered=(status == "ready"),
            source=source_used,
            installed=installed,
            repaired=repaired,
            quarantined=repaired,
            wrapper_present=wrapper_present(home),
        )
    finally:
        os.close(lock_fd)


def has_auto_recovery_config(env=None):
    src = os.environ if env is None else env
    return any(
        src.get(var, "").strip()
        for var in (
            "MMC_STOCK_ASSETS_ARCHIVE",
            "MMC_STOCK_MODAL_VOLUME",
            "MMC_STOCK_ASSETS_DRIVE_ID",
            "MMC_STOCK_ASSETS_URL",
            "MMC_STOCK_ASSETS_PARTS_DIR",
        )
    )


def auto_recover_from_env(home, env=None):
    """Run auto_recover() using environment-configured archive/Modal/parts pins without leaking values."""
    src = os.environ if env is None else env
    return auto_recover(
        home,
        archive_path=src.get("MMC_STOCK_ASSETS_ARCHIVE", "").strip() or None,
        modal_volume=src.get("MMC_STOCK_MODAL_VOLUME", "").strip() or None,
        modal_profile=src.get("MMC_STOCK_MODAL_PROFILE", "").strip() or None,
        modal_remote_path=src.get("MMC_STOCK_MODAL_REMOTE_PATH", "").strip() or DEFAULT_MODAL_STOCK_REMOTE_PATH,
        drive_id=src.get("MMC_STOCK_ASSETS_DRIVE_ID", "").strip() or None,
        url=src.get("MMC_STOCK_ASSETS_URL", "").strip() or None,
        expected_sha256=src.get("MMC_STOCK_ASSETS_SHA256", "").strip() or None,
        parts_dir=src.get("MMC_STOCK_ASSETS_PARTS_DIR", "").strip() or None,
    )

