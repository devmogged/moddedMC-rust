"""Verify the stock client's pinned 26.4.1 Loom files without starting Gradle."""

import hashlib
import io
import json
import os
import platform
from pathlib import Path, PurePosixPath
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
    if profile:
        if not _MODAL_NAME_RE.fullmatch(profile):
            raise ValueError("invalid Modal profile name")
        # Explicit profile selection must not be silently displaced by the
        # SDK/CLI environment overlays. Refuse by key name before copying
        # the environment; never read or expose a conflicting token value.
        for key in ("MODAL_TOKEN_ID", "MODAL_TOKEN_SECRET", "MODAL_SERVER_URL", "MODAL_ENVIRONMENT"):
            if key in os.environ:
                raise ValueError("clear ambient " + key + " before explicit Stock asset recovery")
    env = dict(os.environ)
    if profile:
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



# Independent, immutable Linux code inputs. Exact original archives, executable
# code, version metadata and the previously verified PF-EMI JAR/POM pair only;
# never a Gradle home, game assets, executable cache, or proof of a working runtime.
STOCK_CODE_INPUTS = {
    "jdk": ("OpenJDK25U-jdk_x64_linux_hotspot_25.0.5_8.tar.gz",
            "stock-26.4.1-code-OpenJDK25U-jdk_x64_linux_hotspot_25.0.5_8.tar.gz",
            141341188, "68982529869257d0ee6b824ec5aa270ff8b118bb438670da0b97ebdab178d7fb"),
    "gradle": ("gradle-9.9.1-bin.zip", "stock-26.4.1-code-gradle-9.9.1-bin.zip",
               134921139, "d8a18a7a841dd5df825d35a685fad6f2d7f12ac0c280e57b67c27b4a520ba228"),
    "pwsh": ("powershell-7.4.6-linux-x64.tar.gz", "stock-26.4.1-code-powershell-7.4.6-linux-x64.tar.gz",
             71645796, "6f6015203c47806c5cc444c19d8ed019695e610fbd948154264bf9ca8e157561"),
    "pf-emi": ("stock-26.4.1-pf-emi-GMv7pih4-inputs.tar", "stock-26.4.1-pf-emi-GMv7pih4-inputs.tar",
               1198080, "8bdc8aa7b4e662df0295e34e66f7c48de6c441488120e680247017a9e572eb3e"),
    "minecraft-server": ("server.jar", "stock-26.4.1-server-20079a47.jar",
                         64187408, "ca9ff6a1b27e603d4abb3660eb00884019675471f8cfe99a4f4659d2c79ffa96"),
    "minecraft-version-info": ("mojang_minecraft_info.json", "stock-26.4.1-version-info-2e78ccd2.json",
                               47944, "357e97fcea9159ae972397c8dcc6936b54725a203f9058f92cff145f87b4fcf2"),
    "rustup": ("rustup-init-x86_64-linux-gnu", "stock-26.4.1-code-rustup-init-x86_64-linux-gnu",
               21372136, "dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13"),
}


def _code_input_pin(key):
    try:
        return STOCK_CODE_INPUTS[key]
    except (KeyError, TypeError):
        raise ValueError("unknown pinned Stock code input") from None


def _code_input_private_root(root):
    root = safe_path(Path(root).absolute(), directory=True)
    _private_directory(root)
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    root = safe_path(root, directory=True)
    _private_directory(root)
    if os.name == "posix":
        info = root.stat()
        if info.st_uid != os.geteuid() or info.st_mode & 0o077:
            raise ValueError("Stock code input directory must be owned and private (0700)")
    return root


def _code_input_open(path, size):
    import stat
    path = safe_path(path)
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
    fd = os.open(path, flags)
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or st.st_size != size:
            raise ValueError("Stock code input is missing, linked or wrong size")
        return os.fdopen(fd, "rb")
    except BaseException:
        os.close(fd)
        raise


def _code_input_verified(path, size, digest):
    h = hashlib.sha256()
    count = 0
    with _code_input_open(path, size) as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            count += len(chunk)
            if count > size:
                raise ValueError("Stock code input exceeds exact byte pin")
            h.update(chunk)
    if count != size or h.hexdigest() != digest:
        raise ValueError("Stock code input SHA-256 mismatch")


def _code_input_write_verified(chunks, path, size, digest):
    h = hashlib.sha256()
    count = 0
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0)
    with os.fdopen(os.open(safe_path(path), flags, 0o600), "wb") as out:
        for chunk in chunks:
            count += len(chunk)
            if count > size:
                raise ValueError("Stock code input exceeds exact byte pin")
            out.write(chunk)
            h.update(chunk)
    if count != size or h.hexdigest() != digest:
        raise ValueError("Stock code input remote readback or staged copy mismatch")
    _code_input_verified(path, size, digest)


def _code_input_remote_read(volume, remote, path, size, digest):
    _code_input_write_verified(volume.read_file("/" + remote), path, size, digest)


def _code_input_exchange(volume, not_found, root, key, backup):
    """Use only the exact named pair after a hydrated identity check."""
    local_name, remote, size, digest = _code_input_pin(key)
    root = _code_input_private_root(root)
    local = safe_path(root / local_name)
    local_present = local.exists()
    if backup or local_present:
        _code_input_verified(local, size, digest)
        if not backup:
            return {"input": key, "status": "verified_local", "bytes": size, "sha256": digest}
    side = (digest + "  " + remote + "\n").encode("ascii")
    side_digest = hashlib.sha256(side).hexdigest()
    names = (remote, remote + ".sha256")
    present = []
    for name in names:
        try:
            volume.listdir("/" + name, recursive=False)
            present.append(True)
        except not_found:
            present.append(False)
    if present[0] != present[1]:
        raise ValueError("partial Stock code input backup exists; refusing overwrite or restore")
    if not backup and not present[0]:
        return {"input": key, "status": "not_backed_up"}
    with tempfile.TemporaryDirectory(prefix=".stock-code-input-", dir=root) as tmp:
        stage = _code_input_private_root(Path(tmp))
        if backup and not present[0]:
            # Never hand the SDK the mutable original after checking it.
            # Publish only the isolated, exact byte copy from this stage.
            publish = stage / "publish"
            with _code_input_open(local, size) as stream:
                _code_input_write_verified(iter(lambda: stream.read(1 << 20), b""),
                                           publish, size, digest)
            side_file = stage / "publish.sha256"
            _code_input_write_verified((side,), side_file, len(side), side_digest)
            # Only an existing, explicitly selected volume. Never create it,
            # force-overwrite its files, or enumerate unrelated remote paths.
            with volume.batch_upload(force=False) as batch:
                batch.put_file(str(publish), "/" + names[0])
                batch.put_file(str(side_file), "/" + names[1])
        downloaded = stage / "verified"
        _code_input_remote_read(volume, names[0], downloaded, size, digest)
        side_downloaded = stage / "verified.sha256"
        _code_input_remote_read(volume, names[1], side_downloaded, len(side), side_digest)
        if side_downloaded.read_bytes() != side:
            raise ValueError("Stock code input sidecar does not name the exact archive")
        if not backup:
            _code_input_private_root(root)
            safe_path(local)
            # No partial destination or replacement of another worker's file.
            try:
                os.link(downloaded, local)
            except FileExistsError:
                _code_input_verified(local, size, digest)
    _code_input_verified(local, size, digest)
    return {"input": key, "status": "backed_up" if backup else "restored",
            "bytes": size, "sha256": digest, "remote_full_readback": True,
            "published": backup and not present[0]}


def _stock_modal_volume(volume_name, workspace):
    import importlib.metadata
    import modal
    from modal.exception import NotFoundError
    if importlib.metadata.version("modal") != "1.7.1":
        raise ValueError("Stock code recovery requires reviewed Modal SDK 1.7.1")
    client = modal.Client.from_env()
    actual = modal.Workspace.from_context(client=client)
    actual.hydrate()
    if actual.name != workspace:
        raise ValueError("Stock code input workspace identity not verified")
    volume = modal.Volume.from_name(volume_name, create_if_missing=False, client=client)
    volume.hydrate(client=client)
    return volume, NotFoundError


def _code_input_modal_child(root, keys, volume_name, workspace, backup):
    root = _code_input_private_root(root)
    volume, NotFoundError = _stock_modal_volume(volume_name, workspace)
    rows = []
    # Complete each item separately. A kernel interruption can leave earlier
    # verified pairs available on the private volume for the next reset.
    for key in keys:
        rows.append(_code_input_exchange(volume, NotFoundError, root, key, backup))
    return {"identity_verified": True, "inputs": rows, "runtime_ready": False}


def _stock_modal_env(profile):
    if not isinstance(profile, str) or not _MODAL_NAME_RE.fullmatch(profile):
        raise ValueError("explicit Modal profile required")
    # A token/server/environment override could select a different context
    # from the reviewed explicit profile. Do not read or log any such value.
    for key in ("MODAL_TOKEN_ID", "MODAL_TOKEN_SECRET", "MODAL_SERVER_URL", "MODAL_ENVIRONMENT"):
        if key in os.environ:
            raise ValueError("clear ambient " + key + " before explicit Stock code input recovery")
    allowed = {"HOME", "PATH", "LANG", "LC_ALL", "TMPDIR", "TMP", "TEMP", "SSL_CERT_FILE",
               "SSL_CERT_DIR", "SYSTEMROOT", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "MODAL_CONFIG_PATH"}
    env = {key: val for key, val in os.environ.items() if key in allowed}
    env["MODAL_PROFILE"] = profile
    return env


def stock_code_inputs(root, keys, *, volume, profile, workspace, backup=False, timeout_s=1200.0):
    """Explicitly restore/backup independently pinned code inputs only."""
    keys = list(keys)
    if not keys or len(set(keys)) != len(keys):
        raise ValueError("select each pinned Stock code input explicitly once")
    for key in keys:
        _code_input_pin(key)
    if not all(isinstance(x, str) and _MODAL_NAME_RE.fullmatch(x) for x in (volume, profile, workspace)):
        raise ValueError("explicit Modal volume, profile and expected workspace required")
    env = _stock_modal_env(profile)
    root = _code_input_private_root(root)
    # Hydrate and transfer in the SAME isolated SDK process. A prior identity
    # observation from a different environment/CLI is not authorization.
    program = (
        "import json, sys\n"
        "sys.path.insert(0, sys.argv[1])\n"
        "from port_stock_inputs import _code_input_modal_child\n"
        "try:\n"
        "    report = _code_input_modal_child(*json.loads(sys.argv[2]))\n"
        "except Exception:\n"
        "    raise SystemExit(3) from None\n"
        "print(json.dumps(report, sort_keys=True))\n"
    )
    args = [str(root), keys, volume, workspace, bool(backup)]
    try:
        run = subprocess.run([sys.executable, "-I", "-B", "-c", program,
                              str(Path(__file__).resolve().parent), json.dumps(args)],
                             env=env, capture_output=True, timeout=timeout_s)
    except (OSError, subprocess.SubprocessError):
        raise RuntimeError("Stock code input transfer did not complete; no readiness claim") from None
    if run.returncode or len(run.stdout) > 16384:
        raise RuntimeError("Stock code input transfer refused or failed; check explicit identity and exact named pair")
    try:
        report = json.loads(run.stdout)
        rows = report["inputs"]
        if (report["identity_verified"] is not True or report["runtime_ready"] is not False or
                not isinstance(rows, list) or [row["input"] for row in rows] != keys):
            raise ValueError
        allowed_status = {"backed_up"} if backup else {"verified_local", "restored", "not_backed_up"}
        for row in rows:
            _, _, size, digest = _code_input_pin(row["input"])
            if row["status"] not in allowed_status:
                raise ValueError
            if row["status"] != "not_backed_up" and (row["bytes"], row["sha256"]) != (size, digest):
                raise ValueError
            if row["status"] in ("backed_up", "restored") and row["remote_full_readback"] is not True:
                raise ValueError
    except (KeyError, TypeError, ValueError):
        raise RuntimeError("invalid Stock code input transfer receipt") from None
    return report


# The Gradle dependency cache (files plus resolution metadata, not the user
# home) is portable between identical Gradle installations. This is a
# separate Linux 26.4.1 code cache, never part of the game asset archive.
RUNTIME_ARCHIVE_NAME = "stock-26.4.1-runtime-gradle-9.9.1.tar"
_RUNTIME_CONTEXT = {"schema": 1, "minecraft": "26.4.1", "gradle": "9.9.1",
                    "jdk": "25.0.5+8", "platform": "linux-x86_64"}
_RUNTIME_MANIFEST = "manifest.json"
_RUNTIME_RESTORED_MANIFEST = "mmc-stock-runtime-manifest.json"
_RUNTIME_MANIFEST_LIMIT = 2 << 20
_RUNTIME_PREFIX = "mmc-pf-emi-repo/"
_RUNTIME_COMPONENT = r"[A-Za-z0-9][A-Za-z0-9_.+()-]{0,159}"
_RUNTIME_FILE = re.compile(
    rf"caches/modules-2/files-2\.1/{_RUNTIME_COMPONENT}/{_RUNTIME_COMPONENT}/{_RUNTIME_COMPONENT}/"
    rf"([0-9a-f]{{1,40}})/{_RUNTIME_COMPONENT}\.(?:jar|pom|module)"
)
_RUNTIME_DESCRIPTOR = re.compile(
    rf"caches/modules-2/metadata-2\.107/descriptors/{_RUNTIME_COMPONENT}/{_RUNTIME_COMPONENT}/"
    rf"{_RUNTIME_COMPONENT}/[0-9a-f]{{32}}/descriptor\.bin"
)
_RUNTIME_INDEXES = {
    f"caches/modules-2/metadata-2.107/{name}.bin" for name in
    ("module-artifact", "module-metadata", "resource-at-url")
}
_RUNTIME_PF_EMI = {
    _RUNTIME_PREFIX + "maven/modrinth/pf-emi/GMv7pih4/pf-emi-GMv7pih4.jar":
        (1185688, "9063d11443b11ac63a06640729b49090ee291973fd42f9499636827264ba99a2"),
    _RUNTIME_PREFIX + "maven/modrinth/pf-emi/GMv7pih4/pf-emi-GMv7pih4.pom":
        (482, "b52499442e628b7912d607303a0646da1040509e1aee07cc02a61150b554606b"),
}
# Exact observed non-asset Loom metadata and original server input. The
# official version JSON and server additionally have release SHA-1 pins;
# the asset archive already owns the client. Rebuild derived merged code.
# The explicit original metadata selector bypasses the mutable Mojang
# global manifest and uses the immutable URL's Java hash cache leaf.
_RUNTIME_LOOM = {
    "caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json":
        (47944, "357e97fcea9159ae972397c8dcc6936b54725a203f9058f92cff145f87b4fcf2",
         "2e78ccd27d8b41f8450ba452a9d47689ee544578"),
    "caches/fabric-loom/26.4.1/minecraft-server.jar":
        (64187408, "ca9ff6a1b27e603d4abb3660eb00884019675471f8cfe99a4f4659d2c79ffa96",
         "20079a472e74225dc17f924ae69eb7710b372f58"),
    # Loom FabricApiVersions.getPom uses a separate direct Maven cache;
    # the independently observed first ordinary run had exactly this POM,
    # byte-identical to the existing Gradle content-addressed artifact.
    "caches/fabric-loom/fabric-api/fabric-api-0.170.0+26.4.1.pom":
        (11202, "97c0a06f1de97d08eb189630dcee04d20a8dbfd2ca41786286ceba67982965ba",
         "6b44f4161139125d7972db71dd6ab9f49cdf6bda"),
}
_RUNTIME_MODAL_PATH = re.compile(r"stock-26\.4\.1-runtime-gradle-9\.9\.1(?:-[0-9a-f]{12,64})?\.tar")


def _runtime_private_home(home):
    if sys.platform != "linux" or platform.machine() not in ("x86_64", "amd64"):
        raise ValueError("runtime cache requires Linux x86-64")
    home = safe_path(Path(home).absolute(), directory=True)
    account = Path.home().resolve()
    personal = account / ".gradle"
    if home == account or home.is_relative_to(personal) or personal.is_relative_to(home):
        raise ValueError("runtime cache requires an isolated project Gradle home, not a personal home")
    _private_directory(home)
    if home.exists():
        info = home.stat()
        if info.st_uid != os.geteuid() or info.st_mode & 0o077:
            raise ValueError("runtime cache requires an owned private project directory")
    if any((home / name).exists() or (home / name).is_symlink()
           for name in ("gradle.properties", "init.gradle", "init.gradle.kts", "init.d")):
        raise ValueError("runtime cache requires a clean project-owned Gradle home")
    if any((home / name).exists() or (home / name).is_symlink() for name in
           ("caches/fabric-loom/mojang_versions_manifest.json",
            "caches/fabric-loom/26.4.1/mojang_minecraft_info.json")):
        raise ValueError("original runtime cache requires a fresh home without mutable Minecraft version metadata")
    return home


def _runtime_plain_file(path):
    path = safe_path(path)
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise ValueError("runtime archive input must be an exclusive regular file")
    return info


def _runtime_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate runtime manifest key")
        result[key] = value
    return result


def _runtime_manifest(raw):
    if not 0 < len(raw) <= _RUNTIME_MANIFEST_LIMIT:
        raise ValueError("runtime manifest exceeds its byte bound")
    data = json.loads(raw, object_pairs_hook=_runtime_pairs)
    if (not isinstance(data, dict) or set(data) != set(_RUNTIME_CONTEXT) | {"files"} or
            any(type(data.get(key)) is not type(value) or data[key] != value
                for key, value in _RUNTIME_CONTEXT.items())):
        raise ValueError("runtime manifest requires exact Minecraft, Gradle, JDK and Linux context")
    files = data["files"]
    if not isinstance(files, list) or not 0 < len(files) < _MAX_ARCHIVE_MEMBERS:
        raise ValueError("invalid runtime archive member count")
    rows, seen, total = {}, set(), 0
    for row in files:
        if not isinstance(row, dict) or set(row) != {"path", "size", "sha256"}:
            raise ValueError("invalid runtime manifest row")
        name, size, digest = row["path"], row["size"], row["sha256"]
        if (not isinstance(name, str) or len(name) > 512 or
                type(size) is not int or size <= 0 or
                not isinstance(digest, str) or not _SHA256_RE.fullmatch(digest)):
            raise ValueError("invalid runtime manifest file pin")
        # Restrict exact shapes, not arbitrary descendants or extensions.
        artifact = _RUNTIME_FILE.fullmatch(name)
        if not (artifact or _RUNTIME_DESCRIPTOR.fullmatch(name) or name in _RUNTIME_INDEXES or
                name in _RUNTIME_PF_EMI or name in _RUNTIME_LOOM):
            raise ValueError("runtime manifest contains an unsupported cache path")
        if name.casefold() in seen or (rows and name <= next(reversed(rows))):
            raise ValueError("duplicate or unordered runtime manifest path")
        seen.add(name.casefold())
        if name in _RUNTIME_PF_EMI and (size, digest) != _RUNTIME_PF_EMI[name]:
            raise ValueError("changed exact PF-EMI archive pin")
        if name in _RUNTIME_LOOM and (size, digest) != _RUNTIME_LOOM[name][:2]:
            raise ValueError("changed exact Loom release input pin")
        total += size
        if total > _MAX_ARCHIVE_BYTES:
            raise ValueError("runtime archive exceeds its byte bound")
        rows[name] = (size, digest)
    if (not set(_RUNTIME_PF_EMI) <= rows.keys() or not set(_RUNTIME_LOOM) <= rows.keys() or
            not _RUNTIME_INDEXES <= rows.keys() or
            not any(_RUNTIME_FILE.fullmatch(name) for name in rows) or
            not any(_RUNTIME_DESCRIPTOR.fullmatch(name) for name in rows)):
        raise ValueError("runtime manifest lacks required code, metadata or exact local inputs")
    return rows


def _runtime_check_stream(reader, writer, name, pin):
    size, digest = pin
    sha256, sha1 = hashlib.sha256(), hashlib.sha1()
    remaining = size
    while remaining:
        chunk = reader.read(min(remaining, 1 << 20))
        if not chunk:
            raise ValueError("truncated runtime archive member")
        writer.write(chunk)
        sha256.update(chunk)
        sha1.update(chunk)
        remaining -= len(chunk)
    if reader.read(1) or sha256.hexdigest() != digest:
        raise ValueError("changed runtime archive member")
    artifact = _RUNTIME_FILE.fullmatch(name)
    if artifact and artifact[1] not in (sha1.hexdigest(), sha1.hexdigest().lstrip("0") or "0"):
        raise ValueError("runtime artifact does not match its Gradle content address")
    if name in _RUNTIME_LOOM:
        official_sha1 = _RUNTIME_LOOM[name][2]
        if official_sha1 is not None and sha1.hexdigest() != official_sha1:
            raise ValueError("changed exact Loom release input")


def _runtime_ustar_member(raw, member):
    # The only accepted writer is standard USTAR. Tarfile also reads GNU and
    # historical headers, so verify the actual header and alignment bytes.
    raw.seek(member.offset + 257)
    if raw.read(8) != b"ustar\0" + b"00":
        raise ValueError("runtime archive member is not standard USTAR")
    raw.seek(member.offset_data + member.size)
    padding = (-member.size) % 512
    if raw.read(padding) != b"\0" * padding:
        raise ValueError("runtime archive member has nonzero or truncated alignment padding")


def _runtime_unpack(archive, stage, expected_sha256, expected_manifest_sha256):
    info = _runtime_plain_file(archive)
    # Plain tar only; no decompression, extraction filters, links or paths
    # derived from the archive. The first member is the bounded manifest.
    if (info.st_size <= 0 or info.st_size > _MAX_ARCHIVE_BYTES + (64 << 20) or
            _file_sha256(archive) != expected_sha256):
        raise ValueError("runtime archive SHA-256 or size mismatch")
    with tarfile.open(archive, "r:") as tf, archive.open("rb") as headers:
        first = tf.next()
        if (first is None or first.name != _RUNTIME_MANIFEST or first.type != tarfile.REGTYPE or
                first.offset != 0 or first.offset_data != 512 or first.pax_headers or
                not 0 < first.size <= _RUNTIME_MANIFEST_LIMIT):
            raise ValueError("runtime archive requires a first regular manifest")
        _runtime_ustar_member(headers, first)
        with tf.extractfile(first) as inp:
            raw_manifest = inp.read(_RUNTIME_MANIFEST_LIMIT + 1)
        if (len(raw_manifest) != first.size or
                hashlib.sha256(raw_manifest).hexdigest() != expected_manifest_sha256):
            raise ValueError("runtime manifest does not match the separate reviewed pin")
        rows = _runtime_manifest(raw_manifest)
        offset = first.offset_data + ((first.size + 511) // 512) * 512
        for name, pin in rows.items():
            member = tf.next()
            if (member is None or member.name != name or member.type != tarfile.REGTYPE or
                    member.offset != offset or member.offset_data != offset + 512 or member.pax_headers or
                    member.size != pin[0]):
                raise ValueError("runtime archive member does not match the exact manifest")
            _runtime_ustar_member(headers, member)
            dest = stage / name
            dest.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
            with tf.extractfile(member) as inp, os.fdopen(os.open(safe_path(dest), flags, 0o600), "wb") as out:
                _runtime_check_stream(inp, out, name, pin)
            offset = member.offset_data + ((member.size + 511) // 512) * 512
        if tf.next() is not None:
            raise ValueError("unexpected extra runtime archive member")
    # tarfile stops at the end marker. Require only the standard zero
    # end blocks/padding, not an appended second archive or hidden payload.
    if info.st_size - offset < 1024:
        raise ValueError("runtime archive lacks complete tar end blocks")
    with archive.open("rb") as tail:
        tail.seek(offset)
        if any(chunk.strip(b"\0") for chunk in iter(lambda: tail.read(1 << 20), b"")):
            raise ValueError("unexpected runtime archive trailing data")
    return rows, raw_manifest


def _runtime_existing_matches(path, pin):
    info = _runtime_plain_file(path)
    return info.st_size == pin[0] and _file_sha256(path) == pin[1]


def _runtime_check_tree(root, expected, *, source=False, omit_transients=False):
    # Examine only the two closed cache subtrees, never the personal home
    # or asset cache. A backup excludes Gradle's documented transient files.
    safe_path(root, directory=True)
    if not root.exists():
        if source:
            raise ValueError("reviewed runtime cache subtree is missing")
        return
    directories = {parent.as_posix() for name in expected for parent in Path(name).parents}
    seen, entries = set(), 0
    pending = [root]
    while pending:
        directory = pending.pop()
        with os.scandir(directory) as children:
            for entry in children:
                child = Path(entry.path)
                entries += 1
                if entries > _MAX_ARCHIVE_MEMBERS * 6:
                    raise ValueError("runtime cache exceeds its directory entry bound")
                relative = child.relative_to(root).as_posix()
                info = entry.stat(follow_symlinks=False)
                if stat.S_ISDIR(info.st_mode):
                    if relative not in directories:
                        raise ValueError("unexpected runtime cache directory")
                    pending.append(child)
                elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
                    if omit_transients and (child.name.endswith(".lock") or child.name == "gc.properties"):
                        continue
                    if relative not in expected:
                        raise ValueError("unexpected runtime cache file")
                    seen.add(relative)
                else:
                    raise ValueError("runtime cache contains a link or non-regular entry")
    if source and seen != expected:
        raise ValueError("reviewed runtime cache files are missing")


def _runtime_tree_rows(rows, prefix):
    return {name.removeprefix(prefix) for name in rows if name.startswith(prefix)}


def _runtime_install(home, stage, rows):
    targets = {name: home / name for name in rows}
    _private_restore_targets(home, home / LOOM, (), destinations=targets.values())
    _runtime_check_tree(home / "caches/modules-2",
                        _runtime_tree_rows(rows, "caches/modules-2/"))
    _runtime_check_tree(home / _RUNTIME_PREFIX, _runtime_tree_rows(rows, _RUNTIME_PREFIX))
    # Verify all existing targets before publishing the first new file.
    # There may be an interrupted earlier restore of the same exact archive;
    # no different bytes are repaired or overwritten.
    for name, target in targets.items():
        if target.exists() and not _runtime_existing_matches(target, rows[name]):
            raise ValueError("runtime cache conflicts with an existing file; choose a new private home")
    installed = 0
    for name, target in targets.items():
        target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        safe_path(target)
        try:
            os.link(stage / name, target)
            (stage / name).unlink()
            installed += 1
        except FileExistsError:
            if not _runtime_existing_matches(target, rows[name]):
                raise ValueError("runtime cache changed during restore; choose a new private home")
    return installed


def _runtime_modal_request(volume, profile, remote_path, workspace):
    if (not isinstance(volume, str) or not _MODAL_NAME_RE.fullmatch(volume) or
            not isinstance(profile, str) or not _MODAL_NAME_RE.fullmatch(profile) or
            not isinstance(remote_path, str) or not _RUNTIME_MODAL_PATH.fullmatch(remote_path) or
            not isinstance(workspace, str) or not _MODAL_NAME_RE.fullmatch(workspace)):
        raise ValueError("runtime archive requires explicit Modal volume, profile, workspace and separate runtime path")
    _stock_modal_env(profile)


def _runtime_archive_size(size):
    if type(size) is not int or not 0 < size <= _MAX_ARCHIVE_BYTES + (64 << 20):
        raise ValueError("exact bounded runtime archive byte count required")
    return size


def _runtime_ready_pin(size, digest):
    if type(size) is not int or not 0 < size <= 64 << 10:
        raise ValueError("exact bounded runtime READY receipt byte count required")
    if not isinstance(digest, str) or not _SHA256_RE.fullmatch(digest):
        raise ValueError("separate exact runtime READY receipt SHA-256 required")


def _runtime_ready_receipt(ready, volume_id, remote_path, size, digest, manifest_sha256):
    side = (digest + "  " + remote_path + "\n").encode("ascii")
    if (not isinstance(ready, dict) or type(ready.get("schema")) is not int or ready["schema"] != 1
            or ready.get("status") != "VERIFIED_PORTABLE_OFFLINE_STOCK_RUNTIME_READY"
            or ready.get("runtime_ready") is not True or ready.get("canonical_full_remote_readback") is not True
            or ready.get("force") is not False or ready.get("stock_gameplay_qualified") is not False
            or ready.get("private_volume_id") != volume_id or not isinstance(volume_id, str) or not volume_id.startswith("vo-")
            or ready.get("canonical_archive") != remote_path or ready.get("archive_bytes") != size
            or ready.get("archive_sha256") != digest or ready.get("manifest_sha256") != manifest_sha256
            or ready.get("sidecar_bytes") != len(side) or ready.get("sidecar_sha256") != hashlib.sha256(side).hexdigest()
            or any(ready.get(key) != _RUNTIME_CONTEXT[key] for key in ("minecraft", "gradle", "jdk", "platform"))
            or manifest_sha256 != _RUNTIME_PROOF_MANIFEST_SHA or ready.get("manifest_rows") != _RUNTIME_PROOF_CACHE_ROWS
            or ready.get("manifest_bytes") != _RUNTIME_PROOF_MANIFEST_BYTES or ready.get("manifest_content_bytes") != _RUNTIME_PROOF_CACHE_BYTES
            or ready.get("direct_upstream_rows_exact") != _RUNTIME_PROOF_UPSTREAM_ROWS
            or ready.get("companion_sha256") != _RUNTIME_PROOF_COMPANION[1] or ready.get("actual_assets_verified_per_home") != 5404
            or ready.get("original_asset_index_sha1") != INDEX[2]
            or ready.get("original_version_info_sha256") != _RUNTIME_LOOM["caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"][1]
            or ready.get("source_head") != _RUNTIME_PROOF_SOURCE_HEAD
            or ready.get("source_manifest_sha256") != _RUNTIME_PROOF_SOURCE_MANIFEST_SHA
            or ready.get("a6_terminal_sha256") != _RUNTIME_PROOF_TERMINAL_SHA
            or ready.get("a6_external_readback_sha256") != _RUNTIME_PROOF_EXTERNAL_SHA):
        raise ValueError("runtime READY receipt does not bind the exact canonical verified archive and source proof")
    rule = ready.get("generated_dependency_rule")
    if (not isinstance(rule, dict) or rule.get("name") != _RUNTIME_PROOF_GENERATED
            or rule.get("raw_bytes") != _RUNTIME_PROOF_GENERATED_SIZE
            or rule.get("canonical_member_manifest_sha256") != _RUNTIME_PROOF_MEMBERS["manifest_sha256"]
            or rule.get("canonical_member_manifest_bytes") != _RUNTIME_PROOF_MEMBERS["manifest_bytes"]
            or rule.get("members") != _RUNTIME_PROOF_MEMBERS["members"] or rule.get("files") != _RUNTIME_PROOF_MEMBERS["file_members"]
            or rule.get("expanded_bytes") != _RUNTIME_PROOF_MEMBERS["expanded_bytes"]
            or rule.get("actual_raw_sha256") != list(_RUNTIME_PROOF_RAW_GENERATED)
            or rule.get("historical_a5_raw_equivalence_claimed") is not False):
        raise ValueError("runtime READY receipt generated dependency proof mismatch")
    homes = ready.get("two_actual_home_proofs")
    if (not isinstance(homes, list) or len(homes) != 2 or any(not isinstance(home, dict) for home in homes)
            or {home.get("home") for home in homes} != {"fresh-1", "fresh-2"}
            or any(home.get("assets_verified") != 5404 or home.get("upstream_exact_count") != _RUNTIME_PROOF_UPSTREAM_ROWS
                   or home.get("companion_exact") is not True or home.get("testkit_classes") != _RUNTIME_PROOF_TESTKIT
                   or home.get("manifest") != {"bytes": _RUNTIME_PROOF_MEMBERS["manifest_bytes"], "sha256": _RUNTIME_PROOF_MEMBERS["manifest_sha256"]}
                   or home.get("members") != _RUNTIME_PROOF_MEMBERS["members"]
                   or home.get("file_members") != _RUNTIME_PROOF_MEMBERS["file_members"]
                   or home.get("expanded_bytes") != _RUNTIME_PROOF_MEMBERS["expanded_bytes"]
                   or home.get("raw_generated_sha256") != _RUNTIME_PROOF_RAW_GENERATED[0 if home["home"] == "fresh-1" else 1]
                   for home in homes)):
        raise ValueError("runtime READY receipt lacks both independently verified home proofs")


def _runtime_modal_archive_child(destination, volume_name, workspace, remote_path, size, digest,
                                 manifest_sha256, ready_size, ready_digest):
    # Identity, selected volume, exact pair and actual stream live in this one
    # isolated reviewed SDK process, not a different CLI/ambient environment.
    destination = safe_path(Path(destination).absolute())
    _code_input_private_root(destination.parent)
    volume, NotFoundError = _stock_modal_volume(volume_name, workspace)
    present = []
    for remote in (remote_path, remote_path + ".sha256", remote_path + ".ready.json"):
        try:
            volume.listdir("/" + remote, recursive=False)
            present.append(True)
        except NotFoundError:
            present.append(False)
    if not all(present[:2]):
        raise ValueError("exact runtime archive and sidecar must both exist")
    if not present[2]:
        raise ValueError("exact canonical runtime READY receipt must exist")
    _runtime_ready_pin(ready_size, ready_digest)
    ready_path = destination.with_name("runtime.ready.json")
    _code_input_remote_read(volume, remote_path + ".ready.json", ready_path, ready_size, ready_digest)
    ready = json.loads(ready_path.read_bytes(), object_pairs_hook=_runtime_pairs)
    _runtime_ready_receipt(ready, volume.object_id, remote_path, size, digest, manifest_sha256)
    _code_input_remote_read(volume, remote_path, destination, size, digest)
    side = (digest + "  " + remote_path + "\n").encode("ascii")
    side_path = destination.with_suffix(".sha256")
    _code_input_remote_read(volume, remote_path + ".sha256", side_path,
                            len(side), hashlib.sha256(side).hexdigest())
    if side_path.read_bytes() != side:
        raise ValueError("exact runtime archive sidecar mismatch")
    return {"identity_verified": True, "bytes": size, "sha256": digest,
            "manifest_sha256": manifest_sha256, "ready_receipt_sha256": ready_digest, "ready_receipt_verified": True}


def _download_runtime_modal_archive(destination, *, volume, profile, workspace, remote_path,
                                    size, digest, manifest_sha256, ready_size, ready_digest, timeout_s):
    env = _stock_modal_env(profile)
    program = (
        "import json, sys\n"
        "sys.path.insert(0, sys.argv[1])\n"
        "from port_stock_inputs import _runtime_modal_archive_child\n"
        "try:\n"
        "    report = _runtime_modal_archive_child(*json.loads(sys.argv[2]))\n"
        "except Exception:\n"
        "    raise SystemExit(3) from None\n"
        "print(json.dumps(report, sort_keys=True))\n"
    )
    args = [str(destination), volume, workspace, remote_path, size, digest, manifest_sha256, ready_size, ready_digest]
    expected = {"identity_verified": True, "bytes": size, "sha256": digest,
                "manifest_sha256": manifest_sha256, "ready_receipt_sha256": ready_digest, "ready_receipt_verified": True}
    try:
        result = subprocess.run([sys.executable, "-I", "-B", "-c", program,
                                 str(Path(__file__).resolve().parent), json.dumps(args)],
                                env=env, capture_output=True, timeout=timeout_s)
        if result.returncode or len(result.stdout) > 4096:
            raise ValueError
        got = json.loads(result.stdout)
        if got != expected:
            raise ValueError
        _code_input_verified(destination, size, digest)
        return got
    except (OSError, ValueError, subprocess.SubprocessError):
        raise RuntimeError("runtime archive transfer refused; verify explicit identity and exact named pair") from None


def _runtime_pin(expected_sha256):
    if not isinstance(expected_sha256, str) or not _SHA256_RE.fullmatch(expected_sha256):
        raise ValueError("a separate exact runtime archive SHA-256 pin is required")
    return expected_sha256


def _runtime_manifest_pin(expected_sha256):
    if not isinstance(expected_sha256, str) or not _SHA256_RE.fullmatch(expected_sha256):
        raise ValueError("a separate exact reviewed runtime manifest SHA-256 is required")
    return expected_sha256


def restore_runtime_archive(home, *, expected_sha256, expected_manifest_sha256, expected_bytes=None,
                            archive_path=None, modal_volume=None, modal_profile=None, modal_remote_path=None,
                            modal_workspace=None, expected_ready_bytes=None, expected_ready_sha256=None, timeout_s=600.0):
    """Restore only a reviewed portable code cache before starting any Gradle writer."""
    expected_sha256 = _runtime_pin(expected_sha256)
    expected_manifest_sha256 = _runtime_manifest_pin(expected_manifest_sha256)
    remote = any(value is not None for value in (modal_volume, modal_profile, modal_remote_path, modal_workspace))
    if (archive_path is not None) == remote:
        raise ValueError("choose exactly one private local or explicit Modal runtime archive")
    if remote:
        if expected_manifest_sha256 != _RUNTIME_PROOF_MANIFEST_SHA:
            raise ValueError("remote runtime recovery requires the independently verified original manifest")
        _runtime_modal_request(modal_volume, modal_profile, modal_remote_path, modal_workspace)
        _runtime_archive_size(expected_bytes)
        _runtime_ready_pin(expected_ready_bytes, expected_ready_sha256)
    else:
        if expected_ready_bytes is not None or expected_ready_sha256 is not None:
            raise ValueError("remote READY receipt pins require a separate Modal runtime archive")
        if expected_bytes is not None:
            _runtime_archive_size(expected_bytes)
    home = _runtime_private_home(home)
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    _runtime_private_home(home)
    lock_fd = _acquire_recovery_lock(home / _RECOVERY_LOCK, timeout_s=min(300.0, timeout_s))
    try:
        with tempfile.TemporaryDirectory(dir=home, prefix=".stock-runtime-") as tmp:
            stage = Path(tmp) / "stage"
            stage.mkdir(mode=0o700)
            _private_directory(stage)
            remote_receipt = None
            if remote:
                archive = Path(tmp) / "runtime.tar"
                remote_receipt = _download_runtime_modal_archive(archive, volume=modal_volume, profile=modal_profile,
                                                workspace=modal_workspace, remote_path=modal_remote_path,
                                                size=expected_bytes, digest=expected_sha256, manifest_sha256=expected_manifest_sha256,
                                                ready_size=expected_ready_bytes, ready_digest=expected_ready_sha256, timeout_s=timeout_s)
                if remote_receipt != {"identity_verified": True, "bytes": expected_bytes, "sha256": expected_sha256,
                                      "manifest_sha256": expected_manifest_sha256, "ready_receipt_sha256": expected_ready_sha256,
                                      "ready_receipt_verified": True}:
                    raise ValueError("exact hydrated runtime archive readback receipt missing")
            else:
                original = safe_path(Path(archive_path).absolute())
                _private_directory(original.parent)
                info = _runtime_plain_file(original)
                _runtime_archive_size(info.st_size)
                if expected_bytes is not None and info.st_size != expected_bytes:
                    raise ValueError("runtime archive byte count mismatch")
                archive = Path(tmp) / "runtime.tar"
                with original.open("rb") as inp, archive.open("xb") as out:
                    _runtime_check_stream(inp, out, "", (info.st_size, expected_sha256))
            rows, raw_manifest = _runtime_unpack(archive, stage, expected_sha256, expected_manifest_sha256)
            manifest_target = safe_path(home / _RUNTIME_RESTORED_MANIFEST)
            manifest_pin = (len(raw_manifest), expected_manifest_sha256)
            if (manifest_target.exists() or manifest_target.is_symlink()) and not _runtime_existing_matches(manifest_target, manifest_pin):
                raise ValueError("existing runtime manifest conflicts; choose a new private home")
            staged_manifest = Path(tmp) / "reviewed-manifest.json"
            with os.fdopen(os.open(staged_manifest, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as stream:
                stream.write(raw_manifest)
                stream.flush()
                os.fsync(stream.fileno())
            installed = _runtime_install(home, stage, rows)
            try:
                os.link(staged_manifest, manifest_target)
            except FileExistsError:
                if not _runtime_existing_matches(manifest_target, manifest_pin):
                    raise ValueError("runtime manifest changed during restore; choose a new private home")
            return {"status": "restored", "archive_sha256": expected_sha256,
                    "manifest_sha256": expected_manifest_sha256, "manifest_path": str(manifest_target),
                    "remote_identity_verified": remote_receipt is not None,
                    "remote_named_pair_readback_verified": remote_receipt is not None,
                    "remote_ready_receipt_sha256": expected_ready_sha256 if remote_receipt is not None else None,
                    "remote_ready_receipt_verified": remote_receipt is not None,
                    "files_verified": len(rows), "bytes_verified": sum(size for size, _ in rows.values()),
                    "files_installed": installed, "pf_emi_mirror": str(home / _RUNTIME_PREFIX),
                    "original_minecraft_metadata_path": str(home / "caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"),
                    "original_minecraft_metadata_sha256": rows["caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"][1],
                    "offline_verified": False}
    finally:
        os.close(lock_fd)

def stage_runtime_archive(home, pf_emi_mirror, manifest, manifest_sha256, output):
    """Create one local, non-overwriting tar from an explicitly reviewed code inventory.

    The caller owns the fresh project cache and must stop its Gradle writers
    before taking the inventory or copying it. No network or provider writes.
    """
    home = _runtime_private_home(home)
    mirror = _runtime_private_home(pf_emi_mirror)
    manifest = safe_path(Path(manifest).absolute())
    _private_directory(manifest.parent)
    output = safe_path(Path(output).absolute())
    _private_directory(output.parent)
    if (output.exists() or not _RUNTIME_MODAL_PATH.fullmatch(output.name) or
            output.is_relative_to(home) or output.is_relative_to(mirror)):
        raise ValueError("choose a new separate private runtime tar")
    if not isinstance(manifest_sha256, str) or not _SHA256_RE.fullmatch(manifest_sha256):
        raise ValueError("a separate exact reviewed runtime manifest SHA-256 is required")
    info = _runtime_plain_file(manifest)
    if not 0 < info.st_size <= _RUNTIME_MANIFEST_LIMIT:
        raise ValueError("runtime manifest exceeds its byte bound")
    with manifest.open("rb") as stream:
        raw = stream.read(_RUNTIME_MANIFEST_LIMIT + 1)
    if hashlib.sha256(raw).hexdigest() != manifest_sha256:
        raise ValueError("changed reviewed runtime manifest")
    rows = _runtime_manifest(raw)
    _runtime_check_tree(home / "caches/modules-2",
                        _runtime_tree_rows(rows, "caches/modules-2/"), source=True, omit_transients=True)
    _runtime_check_tree(mirror, _runtime_tree_rows(rows, _RUNTIME_PREFIX), source=True)
    sources = {name: mirror / name.removeprefix(_RUNTIME_PREFIX) if name.startswith(_RUNTIME_PREFIX)
               else home / name for name in rows}
    _private_restore_targets(home, home / LOOM, (),
                             destinations=(path for name, path in sources.items()
                                           if not name.startswith(_RUNTIME_PREFIX)))
    # Standard USTAR with only ordinary file headers and zero tail blocks.
    # Copy one reviewed member at a time to a private temporary file, verify
    # the consumed bytes and never put unreviewed source data into the tar.
    tmp = tempfile.NamedTemporaryFile(dir=output.parent, prefix=".stock-runtime-bak-", delete=False)
    try:
        with tmp:
            with tarfile.open(fileobj=tmp, mode="w", format=tarfile.USTAR_FORMAT) as tf:
                first = tarfile.TarInfo(_RUNTIME_MANIFEST)
                first.size, first.mode = len(raw), 0o600
                tf.addfile(first, io.BytesIO(raw))
                for name, pin in rows.items():
                    src = sources[name]
                    if _runtime_plain_file(src).st_size != pin[0]:
                        raise ValueError("changed reviewed runtime source size")
                    with src.open("rb") as inp, tempfile.TemporaryFile(dir=output.parent) as member:
                        _runtime_check_stream(inp, member, name, pin)
                        member.seek(0)
                        tarinfo = tarfile.TarInfo(name)
                        tarinfo.size, tarinfo.mode = pin[0], 0o600
                        tf.addfile(tarinfo, member)
            tmp.flush()
            os.fsync(tmp.fileno())
        archive = Path(tmp.name)
        digest = _file_sha256(archive)
        size = archive.stat().st_size
        os.link(archive, output)
        return {"status": "staged", "archive_sha256": digest, "archive_bytes": size,
                "manifest_sha256": manifest_sha256, "files_verified": len(rows),
                "bytes_verified": sum(size for size, _ in rows.values()), "offline_verified": False}
    finally:
        Path(tmp.name).unlink(missing_ok=True)


# The independently measured original 26.4.1 portable closure. Two clean
# offline homes on the pinned JDK/Gradle produced identical 83 upstream
#/runtime rows, Companion bytes and exact testkit class/source fingerprints.
# Only the processed Minecraft dependency's ZIP envelope differed. Its
# complete path/type/size/content-SHA manifest was byte-identical in both.
# Do not use this narrow content proof for another archive or dependency.
_RUNTIME_PROOF_SOURCE_HEAD = "64b71812d36afdd496e606cc62dc49664c997591"
_RUNTIME_PROOF_COMPANION_TREE = "829841b418b3c911263675b4a0a02eee1218a6c9"
_RUNTIME_PROOF_TESTKIT_TREE = "165132059f0796adfaece45e58cd807493ee40e9"
_RUNTIME_PROOF_SOURCE_MANIFEST_SHA = "8ebf327b5816ffbee68a72126fbf8ca1e8eaa4f8bde86cc803fdbde2eccdbe62"
_RUNTIME_PROOF_TERMINAL_SHA = "966de9f7998b9ea5b325b3415887fe4c18ef90189468dbd56a4a001b35dfd58e"
_RUNTIME_PROOF_EXTERNAL_SHA = "001c35f9c1b1f763214f7128019543916bb33cb94aedab256b08fb01639fb0dd"
_RUNTIME_PROOF_RAW_GENERATED = ("88ecf06771951fdf328b0e95d08772f4ec83d0a47bd6157c05ab00747f3bf4b9",
                                "28ef510dc562bfaf913e3848d23523571c05f1d1130ecd518b1ed4defcfa8f33")
_RUNTIME_PROOF_MANIFEST_SHA = "54a8cef6931b9893926bdcc04872cbbb34ceef0184d0aa07297efacf862c86cc"
_RUNTIME_PROOF_MANIFEST_BYTES = 137120
_RUNTIME_PROOF_CACHE_ROWS = 572
_RUNTIME_PROOF_CACHE_BYTES = 181564392
_RUNTIME_PROOF_UPSTREAM_ROWS = 83
_RUNTIME_PROOF_UPSTREAM_SHA = "5286558da0d2e44c5ef08be22ed12256f24cc093e027dbfe7d81ef92e0519617"
_RUNTIME_PROOF_GENERATED = "minecraft-merged-17175fa3e9-26.4.1.jar"
_RUNTIME_PROOF_GENERATED_PATH = (
    "client-testkit/.gradle/loom-cache/minecraftMaven/net/minecraft/"
    "minecraft-merged-17175fa3e9/26.4.1/" + _RUNTIME_PROOF_GENERATED
)
_RUNTIME_PROOF_GENERATED_SIZE = 38987019
_RUNTIME_PROOF_MEMBERS = {
    "manifest_sha256": "2c7eef56d90d14a2ad1f39536f32825412ed496cba30df7ffc489e07b6a0dde8",
    "manifest_bytes": 6033385, "members": 35197, "file_members": 33835,
    "expanded_bytes": 78770682,
}
_RUNTIME_PROOF_COMPANION_NAME = "moddedmc-companion-0.1.0.jar"
_RUNTIME_PROOF_COMPANION = (2508717, "8293b0b26387c5f4ee51b0de8a69e846e1735fc7faa79595db63f2e4b029f70e")
_RUNTIME_PROOF_TESTKIT = {
    "source_files": 67, "source_sha256": "b3e976f9f95e1fd5253db777f30360b5c531e9008e1ed6268bef5f7fb8e2f71e",
    "class_files": 93, "classes_sha256": "7162d28c97ba350fb4a5c9755ecad50cbbf8a3a5576bf7d6e691ed2e5d1b08ae",
    "receipt_sha256": "ad464021d6d918e84cc5a644445d29a79997e782140d81fc0f7074e96ba74434",
}
_RUNTIME_PROOF_CONTROLS = {
    "client-testkit/build.gradle": (14711, "9b69d65c79a81309e0d9477a383a7b99d3ec63edb6b5f34bb6ef57219a1f813f"),
    "companion/build.gradle": (5801, "57f76ece91774cd350ecb49afa7ee9607db21c7c4a058140d8d9862eddfddf41"),
    "companion/settings.gradle": (16869, "676e8220caaa8fe9a02c55b5980d27a6355266df0897ccab2a675bdc9451e08b"),
    "scripts/client-companion-artifact.ps1": (30120, "315256219014a433ab6d7408a915b632e09e7a8ad4dae250bf2ca124968975af"),
    "scripts/client.ps1": (28784, "d50d3cd464840cbb5730fd4da8c4bb20c6654765be935e0eafdd0daca6a5a09f"),
    "scripts/prepare-stock-companion.ps1": (1178, "922374abe0e0b00a84412b516cd28d11bb5c10bbbd29c97d794b2e9b456da958"),
    "client-testkit/settings.gradle": (10221, "db10aad586ec3d147c69aaffca3459a53521ac776c6d441d627d0d311648313c"),
    "client-testkit/gradle.properties": (168, "12301cfef38960b36cc6bc63d6e3283e9b307ba5eb8f97d5a8aafd98cb064430"),
    "companion/gradle.properties": (191, "3531c9df9c7108acae3fa6ec716afb3e0baa662e9c23da9b0f1c30451e6c48a3"),
    "companion/gradle/wrapper/gradle-wrapper.properties": (369, "ed4cb2b8698ad3cc3d902cd563effeea9429b7f1708a631a044802a90dc17689"),
    "companion/gradle/wrapper/gradle-wrapper.jar": (49154, "621008afc4f5d59357fcf06ffa644dd5aade5e091bdc363742710445f73cdaf8"),
}
_RUNTIME_ARTIFACT_LINE = re.compile(r"stock-runtime-artifact ([0-9a-f]{64}) ([1-9][0-9]*) ([A-Za-z0-9_.+()-]+\.jar)")
_RUNTIME_ARTIFACT_TERMINAL = re.compile(r"Verified offline stock runtime artifacts: ([0-9]+); exact Linux native classifiers: ([0-9]+)")


def _runtime_pinned_file(path, size, digest):
    if (_runtime_plain_file(path).st_size != size or _file_sha256(path) != digest):
        raise ValueError("changed exact runtime proof file")
    return path


def _runtime_generated_members(path, size, raw_sha256):
    """Compare content, not ZIP ordering/times, for the one reviewed derivative."""
    _runtime_pinned_file(path, size, raw_sha256)
    entries, file_paths, total = {}, set(), 0
    with zipfile.ZipFile(path, "r") as jar:
        infos = jar.infolist()
        if not 0 < len(infos) <= 100000:
            raise ValueError("generated dependency archive member bound")
        for info in infos:
            name = info.filename
            if (info.orig_filename != name or not name or len(name) > 1024 or "\\" in name
                    or any(ord(ch) < 32 or ord(ch) == 127 for ch in name)):
                raise ValueError("invalid generated archive member name")
            directory = info.is_dir()
            canonical = name[:-1] if directory else name
            if (not canonical or canonical.startswith("/") or ":" in canonical
                    or any(part in ("", ".", "..") for part in canonical.split("/"))):
                raise ValueError("unsafe generated archive member path")
            if canonical in entries:
                raise ValueError("duplicate generated archive member")
            file_type = stat.S_IFMT(info.external_attr >> 16) if info.create_system == 3 else 0
            expected_type = stat.S_IFDIR if directory else stat.S_IFREG
            if (file_type not in (0, expected_type) or info.flag_bits & 1
                    or info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                    or not 0 <= info.file_size <= 128 << 20):
                raise ValueError("unsupported generated archive member type/size")
            total += info.file_size
            if total > 512 << 20 or (directory and info.file_size):
                raise ValueError("generated archive expanded byte bound or nonempty directory")
            digest, count = hashlib.sha256(), 0
            with jar.open(info, "r") as stream:
                for data in iter(lambda: stream.read(1 << 20), b""):
                    count += len(data)
                    if count > info.file_size:
                        raise ValueError("generated member exceeds declared expanded size")
                    digest.update(data)
            if count != info.file_size:
                raise ValueError("generated member expanded size changed")
            if not directory:
                file_paths.add(canonical)
            entries[canonical] = {"path": canonical, "type": "directory" if directory else "file",
                                  "size": count, "sha256": digest.hexdigest()}
    for name in entries:
        parent = PurePosixPath(name).parent
        if any(p.as_posix() in file_paths for p in (parent, *parent.parents)):
            raise ValueError("generated archive path conflicts with regular member")
    _runtime_pinned_file(path, size, raw_sha256)
    raw = json.dumps([entries[name] for name in sorted(entries)], sort_keys=True,
                     separators=(",", ":"), ensure_ascii=True).encode()
    if len(raw) > 32 << 20:
        raise ValueError("generated member manifest byte bound")
    return {"manifest_sha256": hashlib.sha256(raw).hexdigest(), "manifest_bytes": len(raw),
            "members": len(entries), "file_members": len(file_paths), "expanded_bytes": total}


def _runtime_artifact_rows(log, count):
    log = safe_path(Path(log).absolute())
    _private_directory(log.parent)
    info = _runtime_plain_file(log)
    if not 0 < info.st_size <= 1 << 20:
        raise ValueError("bounded actual offline runtime log required")
    raw = log.read_bytes()
    if len(raw) != info.st_size:
        raise ValueError("changed actual offline runtime log")
    rows, terminals, marks, success = {}, [], [], 0
    for line in raw.decode("utf-8", "strict").splitlines():
        if line.startswith("stock-runtime-artifact "):
            match = _RUNTIME_ARTIFACT_LINE.fullmatch(line)
            if not match or match[3] in rows:
                raise ValueError("invalid or duplicate actual runtime artifact row")
            rows[match[3]] = (match[1], int(match[2]), match[3])
        elif line.startswith("Verified offline stock runtime artifacts:"):
            match = _RUNTIME_ARTIFACT_TERMINAL.fullmatch(line)
            if not match:
                raise ValueError("invalid actual offline runtime artifact terminal")
            terminals.append((int(match[1]), int(match[2])))
        elif line.startswith("[stock-runtime] original-minecraft-metadata-sha256="):
            marks.append(line)
        elif line.startswith("BUILD SUCCESSFUL in "):
            success += 1
        elif line.startswith("BUILD FAILED"):
            raise ValueError("failed actual offline runtime artifact task")
    expected_marker = "[stock-runtime] original-minecraft-metadata-sha256=" + _RUNTIME_LOOM[
        "caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"][1]
    if (len(rows) != count or terminals != [(count, 0)] or success != 1
            or not marks or any(line != expected_marker for line in marks)):
        raise ValueError("actual offline runtime artifact/metadata terminal mismatch")
    return rows, hashlib.sha256(raw).hexdigest()


def _runtime_testkit_fingerprint(kit, root, suffix):
    root = safe_path(root, directory=True)
    digest = hashlib.sha256()
    count = 0
    for path in sorted(root.rglob("*" + suffix), key=lambda p: p.as_posix()):
        _runtime_plain_file(path)
        digest.update(path.relative_to(kit).as_posix().encode("utf-8") + b"\0")
        digest.update(bytes.fromhex(_file_sha256(path)))
        count += 1
    if not count:
        raise ValueError("empty actual testkit source/class fingerprint")
    return digest.hexdigest(), count


def verify_restored_runtime(home, root, standalone_log, linked_log, *, manifest_sha256, source_head):
    """Verify actual ordinary artifact receipts from the independently proven original closure.

    This does not start Gradle, publish an archive, certify a boot/gameplay,
    or establish that an arbitrary supplied text log came from a live task.
    Keep the existing ordinary helper/task success and strict boot receipts.
    """
    if _runtime_manifest_pin(manifest_sha256) != _RUNTIME_PROOF_MANIFEST_SHA:
        raise ValueError("this generated-member proof is only for the independently verified runtime manifest")
    home = _runtime_private_home(home)
    root = safe_path(Path(root).absolute(), directory=True)
    if not isinstance(source_head, str) or not re.fullmatch(r"[0-9a-f]{40}", source_head):
        raise ValueError("exact checked out Stock source revision required")
    import port_delta
    head = port_delta._public_git(root, "rev-parse", "--verify", "HEAD")
    top = port_delta._public_git(root, "rev-parse", "--show-toplevel")
    companion_tree = port_delta._public_git(root, "rev-parse", "--verify", "HEAD:companion")
    testkit_tree = port_delta._public_git(root, "rev-parse", "--verify", "HEAD:client-testkit")
    dirty = port_delta._public_git(root, "status", "--porcelain=v1", "--untracked-files=all", "--",
                                  "companion", "client-testkit", *sorted(_RUNTIME_PROOF_CONTROLS))
    if (head.returncode or head.stderr or head.stdout != (source_head + "\n").encode("ascii")
            or top.returncode or top.stderr or top.stdout != (str(root) + "\n").encode("utf-8")
            or companion_tree.returncode or companion_tree.stderr or companion_tree.stdout != (_RUNTIME_PROOF_COMPANION_TREE + "\n").encode("ascii")
            or testkit_tree.returncode or testkit_tree.stderr or testkit_tree.stdout != (_RUNTIME_PROOF_TESTKIT_TREE + "\n").encode("ascii")
            or dirty.returncode or dirty.stderr or dirty.stdout):
        raise ValueError("changed or noncanonical Stock source checkout / original independently proved client trees")
    for path, pin in _RUNTIME_PROOF_CONTROLS.items():
        _runtime_pinned_file(root / path, *pin)

    report = verify_worker(home)
    if (not report["client_verified"] or not report["index_verified"]
            or report["objects_verified"] != 5404 or report["objects_expected"] != 5404):
        raise ValueError("original complete Stock asset closure changed")
    manifest = _runtime_pinned_file(home / _RUNTIME_RESTORED_MANIFEST,
                                    _RUNTIME_PROOF_MANIFEST_BYTES, manifest_sha256)
    raw_manifest = manifest.read_bytes()
    if hashlib.sha256(raw_manifest).hexdigest() != manifest_sha256:
        raise ValueError("changed restored runtime manifest")
    pins = _runtime_manifest(raw_manifest)
    if len(pins) != _RUNTIME_PROOF_CACHE_ROWS or sum(size for size, _ in pins.values()) != _RUNTIME_PROOF_CACHE_BYTES:
        raise ValueError("changed reviewed portable runtime inventory")
    for name, pin in _RUNTIME_LOOM.items():
        _runtime_pinned_file(home / name, *pin[:2])
    for name, pin in _RUNTIME_PF_EMI.items():
        _runtime_pinned_file(home / name, *pin)
    a, a_sha = _runtime_artifact_rows(standalone_log, _RUNTIME_PROOF_UPSTREAM_ROWS + 1)
    b, b_sha = _runtime_artifact_rows(linked_log, _RUNTIME_PROOF_UPSTREAM_ROWS + 2)
    companion_row = (_RUNTIME_PROOF_COMPANION[1], _RUNTIME_PROOF_COMPANION[0], _RUNTIME_PROOF_COMPANION_NAME)
    if (set(b) - set(a) != {_RUNTIME_PROOF_COMPANION_NAME} or any(b.get(name) != row for name, row in a.items())
            or b[_RUNTIME_PROOF_COMPANION_NAME] != companion_row):
        raise ValueError("linked runtime is not exact standalone plus the pinned Companion")
    generated = a.pop(_RUNTIME_PROOF_GENERATED, None)
    if not generated or generated[1] != _RUNTIME_PROOF_GENERATED_SIZE:
        raise ValueError("unexpected generated runtime dependency")
    upstream = sorted(a.values())
    if hashlib.sha256(json.dumps(upstream, separators=(",", ":"), ensure_ascii=True).encode()).hexdigest() != _RUNTIME_PROOF_UPSTREAM_SHA:
        raise ValueError("externally pinned runtime artifact rows changed")
    for digest, size, name in upstream:
        matches = [path for path, pin in pins.items() if _RUNTIME_FILE.fullmatch(path) and
                   Path(path).name == name and pin == (size, digest)]
        if len(matches) != 1:
            raise ValueError("runtime artifact not uniquely pinned by reviewed cache manifest")
        path = home / matches[0]
        if _runtime_plain_file(path).st_size != size:
            raise ValueError("changed actual runtime artifact size")
        with path.open("rb") as reader, open(os.devnull, "wb") as sink:
            _runtime_check_stream(reader, sink, matches[0], (size, digest))
    target = root / _RUNTIME_PROOF_GENERATED_PATH
    content = _runtime_generated_members(target, generated[1], generated[0])
    if content != _RUNTIME_PROOF_MEMBERS:
        raise ValueError("changed generated runtime dependency member contents")
    companion = _runtime_pinned_file(root / "companion/build/libs" / _RUNTIME_PROOF_COMPANION_NAME,
                                     *_RUNTIME_PROOF_COMPANION)
    receipt_path = companion.with_name(companion.name + ".freshness.json")
    if not 0 < _runtime_plain_file(receipt_path).st_size <= 4096:
        raise ValueError("bounded actual Companion receipt required")
    receipt = json.loads(receipt_path.read_bytes(), object_pairs_hook=_runtime_pairs)
    if (set(receipt) != {"schema", "input_sha256", "jar_sha256", "id", "version", "minecraft"}
            or receipt["schema"] != 1 or receipt["jar_sha256"] != companion_row[0]
            or receipt["id"] != "moddedmc-companion" or receipt["version"] != "0.1.0" or receipt["minecraft"] != "26.4.1"
            or not isinstance(receipt["input_sha256"], str) or not _SHA256_RE.fullmatch(receipt["input_sha256"])):
        raise ValueError("actual Companion freshness receipt mismatch")
    kit = root / "client-testkit"
    source_sha, source_count = _runtime_testkit_fingerprint(kit, kit / "src/main/java", ".java")
    class_sha, class_count = _runtime_testkit_fingerprint(kit, kit / "build/classes/java/main", ".class")
    class_receipt = (source_sha + ":" + class_sha).encode("ascii")
    _runtime_pinned_file(kit / "build/testkit-classes.sha256", 129, hashlib.sha256(class_receipt).hexdigest())
    testkit = {"source_sha256": source_sha, "source_files": source_count, "classes_sha256": class_sha,
               "class_files": class_count, "receipt_sha256": hashlib.sha256(class_receipt).hexdigest()}
    if testkit != _RUNTIME_PROOF_TESTKIT:
        raise ValueError("changed actual testkit source/classes or verified #5160 receipt")
    report.update({"status": "runtime_artifacts_verified", "wrapper_present": True, "offline_verified": False,
                   "runtime_ready": False, "source_head": source_head, "manifest_sha256": manifest_sha256, "upstream_rows": len(upstream),
                   "upstream_rows_sha256": _RUNTIME_PROOF_UPSTREAM_SHA, "generated_raw_sha256": generated[0],
                   "generated_member_proof": content, "companion_sha256": companion_row[0],
                   "standalone_log_sha256": a_sha, "linked_log_sha256": b_sha, "testkit_classes": testkit,
                   "next": "Retain the actual ordinary offline task/Companion success and strict Stock boot receipts; no gameplay is proved here."})
    return report


# Exact observed ordinary 26.4.1 upstream code-only classpath order from
# both actual independent A6 homes and the first real R8 strict Stock pass.
# Derive paths and raw pins from the reviewed pinned cache manifest instead
# of duplicating its 572 rows or accepting arbitrary local library files.
_RUNTIME_NARRATOR_ORDER_SHA = "9c0124b74e342b54b321748ba198005b6dc34878022e5e1dfb337e1667dede6c"
_RUNTIME_NARRATOR_JAR_NAMES = (
    "fabric-loader-0.20.1.jar",
    "fabric-client-gametest-api-v1-6.0.27+d014d2f6ed.jar",
    "fabric-lifecycle-events-v1-4.1.16+d014d2f6ed.jar",
    "asm-9.10.1.jar",
    "asm-analysis-9.10.1.jar",
    "asm-commons-9.10.1.jar",
    "asm-tree-9.10.1.jar",
    "asm-util-9.10.1.jar",
    "sponge-mixin-0.17.5+mixin.0.8.7.jar",
    "mixinextras-fabric-0.5.5.jar",
    "dev-launch-injector-0.2.1+build.8.jar",
    "fabric-log4j-util-1.0.2.jar",
    "lz4-java-1.12.1-mojang.jar",
    "azure-json-1.4.0.jar",
    "oshi-common-7.7.2.jar",
    "oshi-core-ffm-7.7.2.jar",
    "gson-2.15.0.jar",
    "failureaccess-1.0.3.jar",
    "guava-33.8.0-jre.jar",
    "icu4j-78.3.jar",
    "msal4j-1.24.1.jar",
    "authlib-13.0.85.jar",
    "blocklist-1.0.10.jar",
    "brigadier-1.3.11.jar",
    "datafixerupper-11.0.22.jar",
    "jtracy-1.14.42.jar",
    "jtracy-1.14.42-natives-linux.jar",
    "logging-1.7.12.jar",
    "patchy-2.2.10.jar",
    "text2speech-1.19.12.jar",
    "commons-codec-1.23.0.jar",
    "commons-io-2.22.0.jar",
    "netty-buffer-4.2.19.Final.jar",
    "netty-codec-base-4.2.19.Final.jar",
    "netty-codec-compression-4.2.19.Final.jar",
    "netty-codec-http-4.2.19.Final.jar",
    "netty-common-4.2.19.Final.jar",
    "netty-handler-4.2.19.Final.jar",
    "netty-resolver-4.2.19.Final.jar",
    "netty-transport-classes-epoll-4.2.19.Final.jar",
    "netty-transport-classes-kqueue-4.2.19.Final.jar",
    "netty-transport-native-epoll-4.2.19.Final-linux-aarch_64.jar",
    "netty-transport-native-epoll-4.2.19.Final-linux-x86_64.jar",
    "netty-transport-native-unix-common-4.2.19.Final.jar",
    "netty-transport-4.2.19.Final.jar",
    "fastutil-8.5.19.jar",
    "jna-platform-5.19.1-mojang.jar",
    "jna-5.19.1-mojang.jar",
    "jopt-simple-5.0.4.jar",
    "commons-compress-1.28.0.jar",
    "commons-lang3-3.22.0.jar",
    "log4j-api-2.26.0.jar",
    "log4j-core-2.26.0.jar",
    "log4j-slf4j2-impl-2.26.0.jar",
    "jorbis-0.0.17.jar",
    "joml-1.10.9.jar",
    "jspecify-1.0.1.jar",
    "lwjgl-freetype-3.4.3-mojang-2.15.0.jar",
    "lwjgl-freetype-3.4.3-mojang-2.15.0-natives-linux.jar",
    "lwjgl-jemalloc-3.4.3-mojang.jar",
    "lwjgl-jemalloc-3.4.3-mojang-natives-linux.jar",
    "lwjgl-openal-3.4.3-mojang.jar",
    "lwjgl-openal-3.4.3-mojang-natives-linux.jar",
    "lwjgl-opengl-3.4.3-mojang.jar",
    "lwjgl-opengl-3.4.3-mojang-natives-linux.jar",
    "lwjgl-sdl-3.4.3-mojang.jar",
    "lwjgl-sdl-3.4.3-mojang-natives-linux.jar",
    "lwjgl-shaderc-3.4.3-mojang.jar",
    "lwjgl-shaderc-3.4.3-mojang-natives-linux.jar",
    "lwjgl-spvc-3.4.3-mojang.jar",
    "lwjgl-spvc-3.4.3-mojang-natives-linux.jar",
    "lwjgl-stb-3.4.3-mojang.jar",
    "lwjgl-stb-3.4.3-mojang-natives-linux.jar",
    "lwjgl-vma-3.4.3-mojang.jar",
    "lwjgl-vma-3.4.3-mojang-natives-linux.jar",
    "lwjgl-vulkan-3.4.3-mojang.jar",
    "lwjgl-3.4.3-mojang.jar",
    "lwjgl-3.4.3-mojang-natives-linux.jar",
    "slf4j-api-2.0.20.jar",
    "netty-transport-native-kqueue-4.2.19.Final-osx-x86_64.jar",
    "netty-transport-native-kqueue-4.2.19.Final-osx-aarch_64.jar",
    "fabric-networking-api-v1-6.4.11+d014d2f6ed.jar",
    "fabric-api-base-2.2.0+d014d2f6ed.jar",
)


def _runtime_narrator_code_rows(pins):
    names = _RUNTIME_NARRATOR_JAR_NAMES
    if len(names) != _RUNTIME_PROOF_UPSTREAM_ROWS or len(set(names)) != len(names):
        raise ValueError("exact ordinary Narrator upstream dependency order required")
    by_name = {}
    for path, pin in pins.items():
        if _RUNTIME_FILE.fullmatch(path) and path.endswith(".jar"):
            by_name.setdefault(PurePosixPath(path).name, []).append((path, pin))
    rows = []
    for name in names:
        found = by_name.get(name, [])
        if len(found) != 1:
            raise ValueError("ordinary Narrator code dependency is not uniquely reviewed")
        path, (size, digest) = found[0]
        rows.append((path, size, digest))
    ordered = [(digest, size, PurePosixPath(path).name) for path, size, digest in rows]
    digest = lambda x: hashlib.sha256(json.dumps(x, separators=(",",":"), ensure_ascii=True).encode()).hexdigest()
    if digest(ordered) != _RUNTIME_NARRATOR_ORDER_SHA or digest(sorted(ordered)) != _RUNTIME_PROOF_UPSTREAM_SHA:
        raise ValueError("exact ordinary Narrator upstream artifact pins changed")
    return rows, ordered


def _runtime_narrator_classpath(home):
    """Exact actual code-only dependency files, not a game asset or generated client JAR."""
    home = _runtime_private_home(home)
    manifest = _runtime_pinned_file(home / _RUNTIME_RESTORED_MANIFEST,
                                    _RUNTIME_PROOF_MANIFEST_BYTES, _RUNTIME_PROOF_MANIFEST_SHA)
    raw = manifest.read_bytes()
    if hashlib.sha256(raw).hexdigest() != _RUNTIME_PROOF_MANIFEST_SHA:
        raise ValueError("changed restored runtime manifest")
    pins = _runtime_manifest(raw)
    if len(pins) != _RUNTIME_PROOF_CACHE_ROWS or sum(size for size, _ in pins.values()) != _RUNTIME_PROOF_CACHE_BYTES:
        raise ValueError("changed reviewed portable runtime inventory")
    rows, ordered = _runtime_narrator_code_rows(pins)
    paths = []; entry_count = 0
    for relative, size, digest in rows:
        path = _runtime_pinned_file(home / relative, size, digest)
        with zipfile.ZipFile(path, "r") as archive:
            names = archive.namelist()
            entry_count += len(names)
            if (not 0 < len(names) <= 100000 or entry_count > 500000 or len(names) != len(set(names))
                    or any(PurePosixPath(name).suffix.lower() in
                           {".ogg", ".wav", ".mp3", ".flac", ".mid", ".midi", ".opus", ".aac", ".m4a", ".aiff", ".aif"} for name in names)):
                raise ValueError("exact ordinary Narrator code-only archive required")
        _runtime_pinned_file(path, size, digest)
        paths.append(path)
    return paths, {"ordinary_code_classpath_rows": ordered, "ordinary_code_classpath_sha256": _RUNTIME_NARRATOR_ORDER_SHA,
                   "exact_code_jars": len(paths)}

# Exact thirteen Debian signed libflite1 2.2-5 runtime files independently
# verified on the successful R8 strict Stock environment. No private image IDs.
_RUNTIME_FLITE_SIGNED_FILES = {
    "libflite.so.2.2": (247808, "35bec492db716f26ad12de26e1fe6bfd2519972a9f735d7205f732edd72a101d", "88f6bce83ab441d56ee1098114d7ed5c", "libflite.so.1"),
    "libflite_cmu_grapheme_lang.so.2.2": (30792, "8c23e8d963eae346e03bcc445a04f58967e352570b81679ca8bac7146d8b84cb", "c161b1b8aa9984c703eb53fda9b9e082", "libflite_cmu_grapheme_lang.so.1"),
    "libflite_cmu_grapheme_lex.so.2.2": (2234440, "e105bc9dde788dcc7d6396b6466a502020d0b9deaa1569555a19b3c8a0a0e37d", "cd99745dafcba18b44f225f35f46281d", "libflite_cmu_grapheme_lex.so.1"),
    "libflite_cmu_indic_lang.so.2.2": (157768, "9517e1d2d7d0339912c6d3780c504714900542fa87a3d3102584d2d8169b4114", "da0f93056bd5d1d0c36d62eacad2f362", "libflite_cmu_indic_lang.so.1"),
    "libflite_cmu_indic_lex.so.2.2": (51272, "fc64f1fa3e0b5f40eb28b7424f00998e03728541e94db3c890cae04e6f2b273a", "ff97c2d20e86f01cd0f4a396219079b6", "libflite_cmu_indic_lex.so.1"),
    "libflite_cmu_time_awb.so.2.2": (4921656, "a757fe800ddbbccb84ce56ad5b693fdb022563e52574ab36c558ce6687cf1e33", "bc33f4c17309c4d944d17fcb254673cb", "libflite_cmu_time_awb.so.1"),
    "libflite_cmu_us_awb.so.2.2": (4151280, "d6d4d9c247d33abc016328df805faf91e64cfddf7895552fd06e9267bf7bd583", "b5ecdbdf2ae8829588b3e4362bb3abb7", "libflite_cmu_us_awb.so.1"),
    "libflite_cmu_us_kal.so.2.2": (1460248, "3b7e07ab650adba6c9c38a056e865e34b357a98af1103e278e3fedb53e5e38c8", "b0f60aaaaf8c3e9ecd88bd74cb349c76", "libflite_cmu_us_kal.so.1"),
    "libflite_cmu_us_kal16.so.2.2": (4032536, "e4e439812daa2f2c3094b096895629eca787fbde0f3a8f030e05ddc5b2a9316e", "4f4b274727e3f2e02ac17bc752967997", "libflite_cmu_us_kal16.so.1"),
    "libflite_cmu_us_rms.so.2.2": (4823024, "cde623e852070bf3a34aa43dee7951fb6c24538bde0642cae586cd7b77807e19", "9e4f31b35d27b4fe9e0400f3f16d7cd0", "libflite_cmu_us_rms.so.1"),
    "libflite_cmu_us_slt.so.2.2": (4159472, "eade61da04628c79737acdd7924e656bfce0b4ede63d593ea1b936897c131334", "680c55a4f44a7159fca38575f3964a77", "libflite_cmu_us_slt.so.1"),
    "libflite_cmulex.so.2.2": (612424, "c956f8c4e2076152dd1b761444947787d9a46f7dd69b46b6cae9004a78854ce0", "eac0e587cffdc929017f5effdda145ec", "libflite_cmulex.so.1"),
    "libflite_usenglish.so.2.2": (174152, "045dbfd35918b4a597d85823832dbfbfdf5fda13414ae8a4c73d6d4170bad20f", "0c210d304136ecdb818cffe076e9e071", "libflite_usenglish.so.1"),
}

# Ubuntu 24.04 (noble/universe) amd64 libflite1 2.2-6build3, independently
# verified against the signed Ubuntu archive index and exact .deb
# SHA256 367f1d0da5cd38759a0515eafc27aa133b2d7bf99308cac34831df0212e96b75.
# All thirteen versioned installed code libraries and their aliases matched
# the archive; dpkg -V was empty. No speech playback or JNA gate relaxation.
_RUNTIME_FLITE_UBUNTU_NOBLE_SIGNED_FILES = {
    "libflite.so.2.2": (231592, "d456d49a5e39689cf2012df85fb8e5c37c7c85f2de9df061fee0450231c348da", "ad0100a7a754bc878557f7c84daee1fa", "libflite.so.1"),
    "libflite_cmu_grapheme_lang.so.2.2": (30952, "ecf6d36106cffff3a503ad4c97688070d9cd438bb9d8751f5d5aa8717e327e49", "ada48d8a7354f175f8701b24cf3bec00", "libflite_cmu_grapheme_lang.so.1"),
    "libflite_cmu_grapheme_lex.so.2.2": (2234600, "50b0f5bf2d09823e1285105a3015d45de322e42e73f00feb2387e0c9d6a45699", "e143bfedede845b9210ec76287741919", "libflite_cmu_grapheme_lex.so.1"),
    "libflite_cmu_indic_lang.so.2.2": (157928, "1957c3a65fbe2a8adfa8715703c0bd965d1f3c2c6c51a014b33b1bfb746018e6", "18a06b988ca9068f4f80b3388379ce59", "libflite_cmu_indic_lang.so.1"),
    "libflite_cmu_indic_lex.so.2.2": (51432, "da4c7b6f8529983ac32b4d71675904871dd1997af441abc3fe0ca9e3d56224f8", "ac04e79028c211c1068750c017746738", "libflite_cmu_indic_lex.so.1"),
    "libflite_cmu_time_awb.so.2.2": (4917720, "41576da986d4ff0ef5e9d35e1f45ffe162b8c9ee376efbc71db40c3fb565d8b8", "56cbb7426667c52627246393acd6a079", "libflite_cmu_time_awb.so.1"),
    "libflite_cmu_us_awb.so.2.2": (4147336, "507a9d48ef3fc3162e682932e0dd85e415c0a65ee879f1bb7a126101cc3a6155", "721c36c48709cdc632e837679bb2bb7f", "libflite_cmu_us_awb.so.1"),
    "libflite_cmu_us_kal.so.2.2": (1460400, "38bfa0eadb0a2e5af6f6947b16b9bf7ed8118d9c6eee308c23e92cba05956761", "758e457a0b068028d7285523b872db85", "libflite_cmu_us_kal.so.1"),
    "libflite_cmu_us_kal16.so.2.2": (4032688, "275478a93c9b3b739a3457c4b75ae2ab643ac4fcd3915e56865ca2168369ec88", "7f53e3efd1ecb288634e8f12b4889a97", "libflite_cmu_us_kal16.so.1"),
    "libflite_cmu_us_rms.so.2.2": (4819080, "f78b65b0955caf40131f2228133268b53b0bdc6a5aeada22b29599561c69bbaa", "5f3452f99c5140240a003339917a9af9", "libflite_cmu_us_rms.so.1"),
    "libflite_cmu_us_slt.so.2.2": (4155528, "03ccfdbdd4df4135e0a825f9810fce1fe051cc739c36ccc75a9947a114cdd55f", "9a99f94cafe4e357e5461c3d8fd23bbf", "libflite_cmu_us_slt.so.1"),
    "libflite_cmulex.so.2.2": (612584, "1be5a03bdad437aa7d4cc35aa2861c34df75a3a10ad855334829a42ce9c93015", "fad08b6bbc0f17623acf0880cbd0ca13", "libflite_cmulex.so.1"),
    "libflite_usenglish.so.2.2": (170216, "eb6047508420953bb913dc289f4da0eab8c19ef2ea20c4a59b01ab263dcf3737", "3344b132f2aa3b760459dbce64828d35", "libflite_usenglish.so.1"),
}


def _runtime_flite_ubuntu_noble_release(raw: bytes) -> bool:
    """Accept only the three exact Ubuntu Noble identity fields."""
    import shlex

    if not 0 < len(raw) <= 65536 or b"\0" in raw:
        return False
    selected = {}
    try:
        for line in raw.decode("utf-8").splitlines():
            key, sep, value = line.partition("=")
            if key not in {"ID", "VERSION_ID", "VERSION_CODENAME"}:
                continue
            if not sep or key in selected:
                return False
            parts = shlex.split(value)
            if len(parts) != 1:
                return False
            selected[key] = parts[0]
    except (ValueError, UnicodeError):
        return False
    return selected == {"ID": "ubuntu", "VERSION_ID": "24.04", "VERSION_CODENAME": "noble"}


def _runtime_flite_is_ubuntu_noble() -> bool:
    path = Path("/etc/os-release")
    try:
        entry = path.lstat()
        if (entry.st_uid != 0
                or not (stat.S_ISLNK(entry.st_mode) or stat.S_ISREG(entry.st_mode))):
            return False
        real = path.resolve(strict=True)
        if real not in (path, Path("/usr/lib/os-release")):
            return False
        before = real.lstat()
        if (not stat.S_ISREG(before.st_mode) or before.st_uid != 0 or before.st_mode & 0o022
                or not 0 < before.st_size <= 65536):
            return False
        with real.open("rb") as stream:
            raw = stream.read(65537)
        after = real.lstat()
        keys = ("st_dev", "st_ino", "st_size", "st_mtime_ns", "st_mode", "st_uid")
        if (len(raw) != before.st_size or any(getattr(before, k) != getattr(after, k) for k in keys)
                or path.resolve(strict=True) != real):
            return False
        return _runtime_flite_ubuntu_noble_release(raw)
    except (OSError, RuntimeError):
        return False


def _runtime_flite_fingerprint(out: bytes, err: bytes):
    """Use only independently verified complete package-specific fingerprints."""
    if err:
        return None
    if out == b"2.2-5\tinstalled\n":
        return ("2.2-5", _RUNTIME_FLITE_SIGNED_FILES,
                ("/usr/share/doc/libflite1/changelog.Debian.gz", "/usr/share/lintian/overrides/libflite1"),
                "6117693559750ebf7400625b937b24063daed6dd57977d053bb26d011ba100a6",
                "9e35b2e03a939048a8dd9362c2297d5b65b462892e61af6d7dea5e522e1444a4")
    if out == b"2.2-6build3\tinstalled\n" and _runtime_flite_is_ubuntu_noble():
        return ("2.2-6build3", _RUNTIME_FLITE_UBUNTU_NOBLE_SIGNED_FILES, (),
                "f127f9ef13383c48b56193a3e698dbc3f805bf5d1c21ad8f1adaf824e3a7024f",
                "9e35b2e03a939048a8dd9362c2297d5b65b462892e61af6d7dea5e522e1444a4")
    return None


def _runtime_verify_exact_flite(run,require,sha_bytes,record,phase):
    """Independently retain actual system filter and signed runtime custody facts."""
    import fnmatch
    phase("flite-dpkg-version")
    out,err=run("flite-dpkg-version",["dpkg-query","-W","-f=${Version}\\t${db:Status-Status}\\n","libflite1:amd64"])
    fingerprint=_runtime_flite_fingerprint(out,err)
    require(fingerprint is not None,"exact signed Flite installed version")
    version,signed_files,missing_paths,md5_control_pin,filelist_pin=fingerprint
    actual_names = list(signed_files)
    expected_missing=b"".join(b"missing     "+p.encode("ascii")+b"\n" for p in missing_paths)
    runtime_base="/usr/lib/x86_64-linux-gnu/"
    runtime_files={runtime_base+n for n in actual_names}
    sonames={runtime_base+n.removesuffix(".2.2")+".1" for n in actual_names}
    phase("flite-dpkg-verify")
    out,err=run("flite-dpkg-verify",["dpkg","-V","libflite1:amd64"])
    verification_exact=not err and out in (b"",expected_missing)
    omitted=list(missing_paths) if out==expected_missing and not err else []
    # Actual retained Docker config uses the narrower lintian/overrides
    # pattern, not the previously guessed lintian/* expression. Record
    # the explanation independently; exact runtime bytes are the authority.
    phase("flite-system-config-facts")
    config=Path("/etc/dpkg/dpkg.cfg");frags=Path("/etc/dpkg/dpkg.cfg.d")
    rules=[];configs=[];issues=[];paths=[config]
    try:
        ds=frags.lstat()
        if stat.S_ISDIR(ds.st_mode) and ds.st_uid==0 and not(ds.st_mode&0o022) and frags.resolve(strict=True)==frags:
            fragments=sorted((p for p in frags.iterdir() if re.fullmatch(r"[0-9a-zA-Z_-]+",p.name)),key=lambda p:p.name)
            if len(fragments)<=63:paths.extend(fragments)
            else:issues.append("fragment-count")
        else:issues.append("fragment-directory-custody")
    except OSError:issues.append("fragment-directory-unavailable")
    for path in paths:
        item={"name":str(path)}
        try:
            st=path.lstat()
            item.update(mode=oct(stat.S_IMODE(st.st_mode)),uid=st.st_uid,links=st.st_nlink,bytes=st.st_size)
            if not(stat.S_ISREG(st.st_mode) and st.st_uid==0 and not(st.st_mode&0o022)
                   and path.resolve(strict=True)==path and 0<=st.st_size<=65536):
                issues.append("config-file-custody");configs.append(item);continue
            raw=path.read_bytes()
            if len(raw)!=st.st_size:
                issues.append("config-file-size");configs.append(item);continue
            item.update(sha256=sha_bytes(raw),path_filters=0,unparsed_path_filters=0)
            # No unrelated config contents or arbitrary malformed lines are emitted.
            for line in raw.decode("ascii").splitlines():
                line=line.strip()
                if not line.startswith(("path-exclude","path-include")):continue
                item["path_filters"]+=1
                q=re.fullmatch(r"path-(exclude|include)(?:=|[ \t]+)(/[A-Za-z0-9_./+*?\[\]!-]+)",line)
                if q is None:
                    item["unparsed_path_filters"]+=1;issues.append("unparsed-path-filter");continue
                action,pattern=q.groups();rules.append((action,pattern,str(path)))
        except (OSError,UnicodeError):issues.append("config-file-unavailable-or-nonascii")
        configs.append(item)
    matched=[]
    for target,explicit in zip(missing_paths,("/usr/share/doc/*","/usr/share/lintian/overrides/*")):
        hits=[row for row in rules if fnmatch.fnmatchcase(target,row[1])]
        matched.append({"path":target,"observed_omitted":target in omitted,
                        "matching_filters":[{"action":r[0],"pattern":r[1],"config":r[2]} for r in hits],
                        "documented_exclusion_explained":bool(hits) and hits[-1][0]=="exclude" and any(r[:2]==("exclude",explicit) for r in hits)})
    runtime_exclusions=[{"action":action,"pattern":pattern,"config":cfg}
        for action,pattern,cfg in rules if action=="exclude" and any(fnmatch.fnmatchcase(p,pattern) for p in runtime_files|sonames)]
    config_facts={"system_configs":configs,"inspection_issues":sorted(set(issues)),
        "nonruntime_omissions":matched,"dpkg_verify_exact":verification_exact,
        "runtime_path_exclusions":runtime_exclusions,"runtime_filter_inspection_complete":not issues}
    record("flite-config-facts",config_facts)

    phase("flite-dpkg-md5sums")
    out,err=run("flite-dpkg-md5sums",["dpkg-query","--control-show","libflite1:amd64","md5sums"])
    require(not err and 0<len(out)<=65536,"actual installed Flite checksum metadata")
    checks={}
    for line in out.decode("ascii").splitlines():
        m=re.fullmatch(r"([0-9a-f]{32})  (\S+)",line)
        require(m is not None,"canonical installed Flite checksum row")
        pin,rel=m.groups()
        require(rel not in checks and not rel.startswith("/") and all(x not in ("",".","..") for x in rel.split("/")),
                "canonical unique package checksum path")
        checks[rel]=pin
    require({"/"+p for p in checks if p.startswith(runtime_base[1:]+"libflite")}==runtime_files,
            "all thirteen exact signed Flite runtime checksum rows")
    md5_control_sha=sha_bytes(out)
    phase("flite-dpkg-filelist")
    out,err=run("flite-dpkg-filelist",["dpkg-query","-L","libflite1:amd64"])
    require(not err and 0<len(out)<=65536,"actual installed Flite file list")
    listed={p for p in out.decode("ascii").splitlines() if p.startswith(runtime_base+"libflite")}
    require(listed==runtime_files|sonames,"exact installed thirteen versioned files and aliases")
    filelist_sha=sha_bytes(out);evidence=[];observations=[]
    phase("flite-all-thirteen-runtime-files")
    for name in actual_names:
        p=Path(runtime_base+name);alias=Path(runtime_base+name.removesuffix(".2.2")+".1")
        item={"name":name,"alias":alias.name,"file_custody":False,"checksum_exact":False,"alias_exact":False}
        try:
            st=p.lstat()
            item.update(bytes=st.st_size,uid=st.st_uid,links=st.st_nlink,mode=oct(stat.S_IMODE(st.st_mode)))
            item["file_custody"]=stat.S_ISREG(st.st_mode) and st.st_uid==0 and st.st_nlink==1 and not(st.st_mode&0o022) and p.resolve(strict=True)==p
            if item["file_custody"]:
                h=hashlib.md5(usedforsecurity=False);raw_sha=hashlib.sha256();count=0
                with p.open("rb") as f:
                    for chunk in iter(lambda:f.read(1<<20),b""):
                        h.update(chunk);raw_sha.update(chunk);count+=len(chunk)
                item.update(sha256=raw_sha.hexdigest(),signed_md5=h.hexdigest(),expected_md5=checks[str(p)[1:]])
                after=p.lstat()
                item["checksum_exact"]=count==st.st_size and h.hexdigest()==checks[str(p)[1:]] and after.st_ino==st.st_ino and after.st_mtime_ns==st.st_mtime_ns
        except OSError:item["file_unavailable"]=True
        try:
            a=alias.lstat()
            item["alias_exact"]=stat.S_ISLNK(a.st_mode) and a.st_uid==0 and alias.resolve(strict=True)==p
        except OSError:item["alias_unavailable"]=True
        expected=signed_files[name]
        item["known_signed_bytes_exact"]=(item.get("bytes"),item.get("sha256"),item.get("signed_md5"),item["alias"])==expected
        observations.append(item)
        if all(item[k] for k in ("file_custody","checksum_exact","alias_exact","known_signed_bytes_exact")):
            evidence.append({k:item[k] for k in ("name","bytes","sha256","signed_md5","alias")})
    record("flite-runtime-facts",{"expected_files":13,"verified_files":len(evidence),"observations":observations,
        "installed_md5sums_sha256":md5_control_sha,"installed_filelist_sha256":filelist_sha})
    require(len(evidence)==13,"all thirteen actual signed runtime files and aliases exact")
    require(md5_control_sha==md5_control_pin and filelist_sha==filelist_pin,
            "exact observed signed Flite package control evidence")
    require(verification_exact,"no unknown signed Flite file mismatch")
    require(not runtime_exclusions,"no actual dpkg runtime path exclusion")
    main=next(x for x in evidence if x["name"]=="libflite.so.2.2")
    return {"version":version,"real_name":main["name"],"bytes":main["bytes"],"sha256":main["sha256"],
            "verified_runtime_files":evidence,"nonruntime_omissions":matched,"system_configs":configs,
            "installed_md5sums_sha256":md5_control_sha,"installed_filelist_sha256":filelist_sha,
            "config_inspection_issues":config_facts["inspection_issues"],
            "runtime_filter_inspection_complete":config_facts["runtime_filter_inspection_complete"]}

_RUNTIME_NARRATOR_JAVA_SOURCE=r'''import com.sun.jna.Native;
import com.sun.jna.NativeLibrary;
import com.mojang.text2speech.Narrator;
import java.nio.file.Path;

class NarratorProbe {
    public static void main(String[] args) throws Exception {
        if (args.length != 0 || !Native.VERSION.startsWith("5.19.1")) {
            throw new IllegalStateException("unexpected actual JNA version");
        }
        // Same unqualified library name loaded by the actual Mojang client.
        // No jna.library.path or synthetic unversioned symlink.
        NativeLibrary flite = NativeLibrary.getInstance("flite");
        if (flite.getFile() == null || !flite.getFile().isAbsolute()) {
            throw new IllegalStateException("actual JNA system library path missing");
        }
        Path loaded = flite.getFile().toPath().toRealPath();
        Path expected = Path.of("/usr/lib/x86_64-linux-gnu/libflite.so.2.2").toRealPath();
        if (!loaded.equals(expected) || flite.getFunction("flite_init") == null) {
            throw new IllegalStateException("actual versioned Flite system library mismatch");
        }
        Narrator narrator = Narrator.getNarrator();
        try {
            if (narrator == null ||
                !narrator.getClass().getName().equals("com.mojang.text2speech.NarratorLinux") ||
                !narrator.active()) {
                throw new IllegalStateException("actual Linux narrator inactive");
            }
        } finally {
            if (narrator != null) narrator.destroy();
        }
        // No speech is requested, played, generated or captured.
        System.out.println("ACTUAL_NARRATOR_INIT_PASS " + Native.VERSION + " " + loaded.getFileName());
    }
}
'''


def _runtime_narrator_target_dependencies(dependency_output, dependency_err):
    # Actual exact Linux classpath target analysis includes all platform
    # implementations in text2speech. Only these five observed Darwin-only
    # edges and their one aggregate heading may be unresolved. The Linux
    # entry point and every other dependency remain strict.
    darwin_only={b"ca.weblite.objc.Client",b"ca.weblite.objc.NSObject",
                 b"ca.weblite.objc.Proxy",b"ca.weblite.objc.RuntimeUtils",
                 b"ca.weblite.objc.annotations.Msg"}
    unresolved=[];aggregate=0
    for line in dependency_output.splitlines():
        if b"not found" not in line:continue
        if line==b"text2speech-1.19.12.jar -> not found":
            aggregate+=1;continue
        match=re.fullmatch(rb"[ \t]+com\.mojang\.text2speech\.NarratorMac[ \t]+->[ \t]+(ca\.weblite\.objc\.[A-Za-z.]+)[ \t]+not found",line)
        if match is None or match.group(1) not in darwin_only:
            raise ValueError("unknown actual Mojang target unresolved class")
        unresolved.append(match.group(1))
    linux_guava=[line for line in dependency_output.splitlines() if re.fullmatch(
        rb"[ \t]+com\.mojang\.text2speech\.NarratorLinux[ \t]+->[ \t]+com\.google\.common\.util\.concurrent\.ThreadFactoryBuilder[ \t]+guava-33\.8\.0-jre\.jar",line)]
    # Seven exact Linux-to-JNA edges observed on the actual pinned runtime.
    linux_jna = []
    for line in dependency_output.splitlines():
        match = re.fullmatch(rb"[ \t]+com\.mojang\.text2speech\.(NarratorLinux(?:\$[A-Za-z0-9]+)*)[ \t]+->[ \t]+com\.sun\.jna\.([A-Za-z0-9]+)[ \t]+jna-5\.19\.1-mojang\.jar", line)
        if match:
            linux_jna.append(match.groups())
    expected_linux_jna = {(b"NarratorLinux", b"Pointer")}
    expected_linux_jna.update((name, target) for name in
        (b"NarratorLinux$FliteLibrary", b"NarratorLinux$FliteLibrary$CmuUsKal16")
        for target in (b"Native", b"NativeLibrary", b"Pointer"))
    if ((unresolved and (len(unresolved)!=5 or set(unresolved)!=darwin_only or aggregate!=1))
            or (not unresolved and aggregate!=0) or b"not found" in dependency_err
            or len(linux_guava)!=1 or len(linux_jna)!=7 or set(linux_jna)!=expected_linux_jna):
        raise ValueError("actual Linux Mojang Narrator direct class dependency closure incomplete")
    return [x.decode("ascii") for x in sorted(unresolved)]


_RUNTIME_NARRATOR_JAVA_TOOLS = {
    "java": (16264, "1bf1aaef01e4f8d7c85d913c60fb2ee4624cbe54d4053254c59657b7ea913b25"),
    "javac": (16360, "269e2dff1d0b1c34e2ea0a801b5456aaf19024ed3542f947b995fc3ec36a5ca9"),
}


def _runtime_narrator_jdk_tools(jdk, raw_archive):
    """Check the four used tools against the exact original local JDK input."""
    jdk = safe_path(Path(jdk).absolute(), directory=True)
    _, _, archive_size, archive_sha = _code_input_pin("jdk")
    raw_archive = _runtime_pinned_file(Path(raw_archive).absolute(), archive_size, archive_sha)
    _private_directory(raw_archive.parent)
    expected = {"jdk-25.0.5+8/bin/" + name: name for name in ("java", "javac", "javap", "jdeps")}
    rows = {}
    # Read only the four actual original code members, never unpack another
    # JDK or read unrelated asset/media input. No provider or network.
    with tarfile.open(raw_archive, "r|gz") as archive:
        for member in archive:
            if member.name not in expected:
                continue
            name = expected[member.name]
            if name in rows or member.type != tarfile.REGTYPE or not 0 < member.size <= 1 << 20:
                raise ValueError("exact original JDK tool archive member required")
            with archive.extractfile(member) as stream:
                raw = stream.read(member.size + 1)
            if len(raw) != member.size:
                raise ValueError("exact original JDK tool archive size changed")
            pin = (member.size, hashlib.sha256(raw).hexdigest())
            path = _runtime_pinned_file(jdk / "bin" / name, *pin)
            if not os.access(path, os.X_OK):
                raise ValueError("exact JDK tool executable required")
            rows[name] = (path, pin)
    if set(rows) != set(expected.values()) or any(rows[name][1]!=pin for name,pin in _RUNTIME_NARRATOR_JAVA_TOOLS.items()):
        raise ValueError("exact actual original Java 25 tool pins changed")
    _runtime_pinned_file(raw_archive, archive_size, archive_sha)
    return rows


def verify_linux_stock_narrator(home, jdk, raw_jdk, output):
    """Actual exact original Linux narrator capability, no speech/gameplay or online hydration."""
    if sys.platform != "linux" or platform.machine() != "x86_64":
        raise ValueError("exact Linux x86-64 narrator capability mode required")
    output = Path(output).absolute()
    parent = _code_input_private_root(output.parent)
    if output.parent != parent or os.path.lexists(output):
        raise ValueError("new canonical private capability output required")
    _private_directory(output)
    output.mkdir(mode=0o700, exist_ok=False)
    result = {"status": "failed", "narrator_runtime_ready": False, "speech_audio_qualified": False,
              "runtime_ready": False, "stock_gameplay_qualified": False, "stages": []}
    def write(name, raw):
        path = output / name
        with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
            file.write(raw); file.flush(); os.fsync(file.fileno())
    def record(name, facts):
        write(name+".json", (json.dumps(facts, sort_keys=True, separators=(",",":"))+"\n").encode())
    def phase(label):
        result["phase"] = label
    class CapabilityGuard(ValueError):
        pass
    def require(value, message):
        if not value:
            raise CapabilityGuard(message)
    try:
        phase("ordinary-code-classpath")
        paths, classpath = _runtime_narrator_classpath(home)
        cp = ":".join(str(p) for p in paths)
        phase("exact-original-jdk-tools")
        tools = _runtime_narrator_jdk_tools(jdk, raw_jdk)
        result["jdk_tools"] = [{"name": name, "bytes": pin[0], "sha256": pin[1]} for name, (_, pin) in sorted(tools.items())]
        java, javap, jdeps = (str(tools[name][0]) for name in ("java","javap","jdeps"))
        with tempfile.TemporaryDirectory(prefix="mmc-narrator-local-code-", dir=output) as temp:
            work = Path(temp).resolve(strict=True)
            env = {"HOME": str(work), "TMPDIR": str(work), "PATH": "/usr/local/bin:/usr/bin:/bin",
                   "LANG": "C", "LC_ALL": "C", "JAVA_HOME": str(Path(jdk).resolve(strict=True))}
            def run(label, argv, timeout=40):
                q = subprocess.run(argv, cwd=work, env=env, capture_output=True, timeout=timeout)
                require(len(q.stdout) <= 262144 and len(q.stderr) <= 262144, "bounded actual capability probe streams")
                write(label+".stdout",q.stdout);write(label+".stderr",q.stderr)
                result["stages"].append({"stage":label,"rc":q.returncode,"stdout_bytes":len(q.stdout),
                    "stdout_sha256":hashlib.sha256(q.stdout).hexdigest(),"stderr_bytes":len(q.stderr),
                    "stderr_sha256":hashlib.sha256(q.stderr).hexdigest()})
                require(q.returncode==0,"actual narrator capability stage exit")
                return q.stdout,q.stderr
            phase("java-version")
            _,version=run("java-version",[java,"-version"])
            require(b"25.0.5" in version and b"+8" in version,"actual original Java version required")
            flite = _runtime_verify_exact_flite(run, require, lambda raw: hashlib.sha256(raw).hexdigest(), record, phase)
            result["flite"] = flite
            phase("narrator-jdeps")
            text2speech=next(str(p) for p in paths if p.name=="text2speech-1.19.12.jar")
            dependency_output,dependency_err=run("narrator-jdeps",[jdeps,"--multi-release","25","-verbose:class","-filter:none","--class-path",cp,text2speech],60)
            unresolved = _runtime_narrator_target_dependencies(dependency_output, dependency_err)
            phase("narrator-javap")
            output_api,_=run("narrator-javap",[javap,"-classpath",cp,"-public",
                "com.mojang.text2speech.Narrator","com.google.common.util.concurrent.ThreadFactoryBuilder",
                "com.google.common.util.concurrent.internal.InternalFutureFailureAccess","org.jspecify.annotations.Nullable"])
            require(all(token in output_api for token in (b"getNarrator();",b"boolean active();",b"void destroy();",
                b"com.google.common.util.concurrent.ThreadFactoryBuilder",b"java.util.concurrent.ThreadFactory build();",
                b"com.google.common.util.concurrent.internal.InternalFutureFailureAccess",b"org.jspecify.annotations.Nullable")),
                "actual Narrator and ordinary Guava dependency APIs")
            require(hashlib.sha256(_RUNTIME_NARRATOR_JAVA_SOURCE.encode()).hexdigest()=="2d6dfd6076ba8fe7e8aac39c843a67af27b9b81947357ff8f1c6a77fe93d4838","exact reviewed Narrator Java source")
            probe=work/"NarratorProbe.java"
            with os.fdopen(os.open(probe,os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"wb") as code:
                code.write(_RUNTIME_NARRATOR_JAVA_SOURCE.encode())
            phase("actual-narrator-init")
            out,err=run("narrator-init",[java,"-classpath",cp,str(probe)],60)
            markers=[line for line in out.splitlines() if line.startswith(b"ACTUAL_NARRATOR_INIT_PASS ")]
            require(len(markers)==1 and re.fullmatch(rb"ACTUAL_NARRATOR_INIT_PASS 5\.19\.1(?:-mojang)? libflite\.so\.2\.2",markers[0])
                    and not any(bad in out+err for bad in (b"Error while loading the narrator",b"UnsatisfiedLinkError",b"InitializeException")),
                    "actual versioned JNA loading and active Linux Narrator")
            result["actual_java_narrator_initialization_passed"]=True
            phase("final-exact-runtime-filter")
            require(flite["runtime_filter_inspection_complete"] and all(not row["observed_omitted"] or row["documented_exclusion_explained"] for row in flite["nonruntime_omissions"]),
                    "complete exact actual runtime filter and known omission explanation")
            for path,row in zip(paths,classpath["ordinary_code_classpath_rows"]):
                _runtime_pinned_file(path,row[1],row[0])
            for path,pin in tools.values():_runtime_pinned_file(path,*pin)
            result.update(status="actual_linux_narrator_capability_pass",narrator_runtime_ready=True,
                actual_marker=markers[0].decode("ascii"),target_jdeps_darwin_only_unresolved=unresolved,
                target_jdeps_linux_guava_resolved=True, **classpath)
    except Exception as exc:
        result["error_type"]=type(exc).__name__
        if isinstance(exc,CapabilityGuard):result["failed_check"]=str(exc)
        record("narrator-capability-terminal",result)
        raise RuntimeError("actual Linux narrator capability failed; see private bounded phase receipts") from None
    record("narrator-capability-terminal",result)
    return result

def verify_linux_stock_client_capabilities(home, jdk, raw_jdk, output):
    """Explicit actual local Linux prerequisites; never start the game or claim Stock readiness."""
    home = _runtime_private_home(home)
    report = verify_worker(home)
    if (not report["client_verified"] or not report["index_verified"]
            or report["objects_verified"] != 5404 or report["objects_expected"] != 5404
            or report["missing"] or report["changed"]):
        raise ValueError("complete original 5,404 Stock assets and offline wrapper required")
    output = Path(output).absolute()
    parent = _code_input_private_root(output.parent)
    if parent != output.parent or os.path.lexists(output):
        raise ValueError("new owner-private Linux client capability output required")
    _private_directory(output)
    output.mkdir(mode=0o700, exist_ok=False)
    outcomes = {}; failures = []
    from port_clients import verify_linux_stock_graphics
    # Independently attempt both bounded actual prerequisite gates so one
    # setup failure cannot hide the other. Never launch an actual game here.
    try:
        outcomes["graphics"] = verify_linux_stock_graphics(output / "graphics")
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile):
        failures.append("graphics")
    try:
        outcomes["narrator"] = verify_linux_stock_narrator(home, jdk, raw_jdk, output / "narrator")
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile, tarfile.TarError):
        failures.append("narrator")
    graphics = outcomes.get("graphics", {})
    narrator = outcomes.get("narrator", {})
    ready = (not failures and graphics.get("authenticated_xvfb") is True and
             graphics.get("actual_egl_llvmpipe", {}).get("status") == "ACTUAL_EGL_LLVMPIPE_PASS" and
             graphics.get("private_pulse_null_sink") is True and graphics.get("game_audio_qualified") is False and
             narrator.get("narrator_runtime_ready") is True and narrator.get("speech_audio_qualified") is False and
             narrator.get("ordinary_code_classpath_sha256") == _RUNTIME_NARRATOR_ORDER_SHA)
    if not ready and not failures:
        failures.append("incomplete-capability-evidence")
    report.update(status="linux_client_capabilities_verified" if ready else "linux_client_capability_failed",
                  ok=ready, wrapper_present=True, runtime_ready=False, stock_gameplay_qualified=False,
                  capability_failures=failures, linux_client_capabilities=outcomes,
                  next="Retain the current ordinary offline launcher and actual strict Stock proof; a prerequisite check is not gameplay.")
    raw = (json.dumps(report,sort_keys=True,separators=(",",":"))+"\n").encode()
    with os.fdopen(os.open(output/"client-capabilities-terminal.json",os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"wb") as f:
        f.write(raw);f.flush();os.fsync(f.fileno())
    return report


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

