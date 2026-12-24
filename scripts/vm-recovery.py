#!/usr/bin/env python3
"""Restore an exact Linux source checkpoint and its owned build cache.

This is a bootstrap, not a test runner. It never publishes source, starts a
Minecraft world, uploads original assets, or turns a build into a gameplay pass.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
import datetime
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from types import SimpleNamespace
from urllib.parse import urlparse
import zipfile

ROOT = Path(__file__).resolve().parents[1]
RUST = "1.100.0"
PLATFORM = "linux-x86_64"
HEX40 = re.compile(r"[0-9a-f]{40}\Z")
HEX64 = re.compile(r"[0-9a-f]{64}\Z")
ID = re.compile(r"[A-Za-z0-9_-]{1,80}\Z")
CRATE = re.compile(r"[a-z][a-z0-9_-]{0,79}\Z")
BASE_MOJANG = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
APP_PUBLIC = "https://github.com/devmogged/moddedMC-rust.git"
ENGINE_PUBLIC = "https://github.com/devmogged/mmc-engine.git"
REF = re.compile(r"refs/heads/[A-Za-z0-9_./-]{1,200}\Z")
TOOLS = {
    "pwsh": {
        "version": "7.6.6",
        "url": "https://github.com/PowerShell/PowerShell/releases/download/v7.6.6/powershell-7.6.6-linux-x64.tar.gz",
        "sha256": "ddbc4a2d113bbd46d283cfedcbcd117a70caefd7673f41f2b4e0000badf103bc",
        "size": 75876271, "entry": "pwsh", "prefix": ".",
    },
    "jdk": {
        "version": "25.0.5+8",
        "url": "https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5%2B8/OpenJDK25U-jdk_x64_linux_hotspot_25.0.5_8.tar.gz",
        "sha256": "68982529869257d0ee6b824ec5aa270ff8b118bb438670da0b97ebdab178d7fb",
        "entry": "bin/java", "prefix": "jdk-25.0.5+8",
    },
}
OPENBOX = {
    "openbox", "libobrender32v5", "libobt2v5", "libstartup-notification0",
    "libimlib2t64", "libpangoxft-1.0-0", "libxinerama1", "libxcb-util1",
}
CAVES_SHA = "131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0"
CAVES_CLIENT_SHA = "0c3ec587af28e5a785c0b4a7b8a30f9a8f78f838"

LOCK_FD = None


class RecoveryError(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise RecoveryError(reason)


def unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate JSON key: " + key)
        result[key] = value
    return result


def load_json(path, limit=2 << 20):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= limit,
            "missing, unsafe or oversized JSON: " + str(path))
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_pairs)


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode()


def key(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def digest(path, algorithm="sha256"):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, algorithm).hexdigest()


def shape(value, required, optional=(), label="record"):
    require(type(value) is dict and set(required) <= value.keys() <= set(required) | set(optional),
            "invalid " + label + " fields")


def token(value, pattern, label):
    require(isinstance(value, str) and pattern.fullmatch(value) is not None, "invalid " + label)
    return value


def rel(value):
    require(isinstance(value, str) and "\\" not in value and "\x00" not in value, "invalid relative path")
    p = Path(value)
    require(not p.is_absolute() and str(p) == value and value not in {"", "."}
            and all(x not in {"..", "."} for x in p.parts), "unsafe relative path: " + value)
    return p


def below(base, name):
    path = base / rel(name)
    current = base
    for part in rel(name).parts:
        current /= part
        require(not current.is_symlink(), "symlink in owned path: " + str(current))
    return path


def check_hex(value, pattern=HEX64):
    return token(value, pattern, "digest")


def branch_ref(value):
    token(value, REF, "public checkpoint branch")
    require(".." not in value and not value.endswith((".", "/"))
            and all(part and not part.startswith(".") and not part.endswith(".lock")
                    for part in value.split("/")), "invalid full Git branch ref")
    return value


def read_plan(path):
    p = load_json(path)
    shape(p, {"format", "source", "originals", "packages", "stock", "tasks"}, {"openbox_debs"}, "recovery plan")
    require(type(p["format"]) is int and p["format"] == 1 and type(p["stock"]) is bool,
            "unsupported recovery plan format")
    shape(p["source"], {"app", "engine"}, {"app_ref", "engine_ref"}, label="source")
    for name in ("app", "engine"):
        check_hex(p["source"][name], HEX40)
    refs = {"app_ref", "engine_ref"} & p["source"].keys()
    require(not refs or len(refs) == 2, "provide both public checkpoint refs or neither")
    for name in refs:
        branch_ref(p["source"][name])
    require(type(p["originals"]) is list and len(p["originals"]) <= 128, "invalid original release list")
    originals = {}
    for row in p["originals"]:
        shape(row, {"version", "filename", "sha256"}, {"project", "metadata", "port"}, "original release")
        version = token(row["version"], ID, "Modrinth version")
        require(version not in originals, "duplicate original release")
        if "project" in row:
            token(row["project"], ID, "Modrinth project")
        filename = rel(row["filename"])
        require(len(filename.parts) == 1 and filename.suffix in {".jar", ".zip"}, "invalid original filename")
        check_hex(row["sha256"])
        if "port" in row:
            token(row["port"], CRATE, "original port")
        if "metadata" in row:
            require(type(row["metadata"]) is dict and row["metadata"].get("version") == version
                    and row["metadata"].get("filename") == row["filename"], "invalid frozen intake metadata")
        originals[version] = row
    require(type(p["packages"]) is list and len(p["packages"]) <= 64, "invalid package list")
    crates = set()
    for row in p["packages"]:
        shape(row, {"crate"}, {"asset", "book_version", "features", "include_structure_templates",
                              "include_registry_mappings", "replace_sound_definitions",
                              "replace_item_definitions", "server_asset_copies"}, "package")
        crate = token(row["crate"], CRATE, "crate")
        require(crate not in crates, "duplicate package")
        crates.add(crate)
        if "book_version" in row:
            require(row["book_version"] in originals, "unknown book original")
        asset = row.get("asset")
        if asset is not None:
            require(type(asset) is dict, "invalid package asset")
            if asset.get("kind") in {"original", "alexscaves"}:
                shape(asset, {"kind", "version"}, label="original asset")
                require(asset["version"] in originals, "unknown package asset original")
                if asset["kind"] == "alexscaves":
                    require(crate == "alexscaves" and originals[asset["version"]]["sha256"] == CAVES_SHA,
                            "wrong Alex's Caves staging source")
            elif asset.get("kind") == "retained":
                shape(asset, {"kind", "path", "sha256"}, label="retained asset")
                rel(asset["path"])
                check_hex(asset["sha256"])
            else:
                raise RecoveryError("unknown asset staging recipe")
        for flag in ("include_structure_templates", "include_registry_mappings"):
            require(flag not in row or type(row[flag]) is bool, "invalid package flag")
        for field in ("features", "replace_sound_definitions", "replace_item_definitions"):
            vals = row.get(field, [])
            require(type(vals) is list and len(vals) <= 128 and all(isinstance(v, str) for v in vals)
                    and len(vals) == len(set(vals)), "invalid " + field)
            for value in vals:
                require(isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_.:/-]{1,180}", value)
                        and not value.startswith("-") and ".." not in value.split("/"), "unsafe " + field)
        copies = row.get("server_asset_copies", {})
        require(type(copies) is dict and len(copies) <= 128, "invalid server asset copies")
        for src, dest in copies.items():
            rel(src)
            rel(dest)
    require(type(p["tasks"]) is list and len(p["tasks"]) <= 512, "invalid task list")
    tasks = set()
    for row in p["tasks"]:
        shape(row, {"id", "kind", "scenario", "packages"}, label="qualification task")
        task_id = token(row["id"], ID, "task identity")
        require(task_id not in tasks and row["kind"] in {"native", "stock"}, "invalid/duplicate task")
        tasks.add(task_id)
        path = rel(row["scenario"])
        required = ("tests", "scenarios" if row["kind"] == "native" else "client")
        require(path.parts[:2] == required and path.suffix == ".txt", "invalid scenario path")
        require(row["kind"] != "stock" or p["stock"], "stock task without stock tools")
        require(type(row["packages"]) is list and row["packages"] and
                len(set(row["packages"])) == len(row["packages"]) and set(row["packages"]) <= crates,
                "unknown task packages")
    debs = p.get("openbox_debs")
    if debs is not None:
        require(type(debs) is list and len(debs) == len(OPENBOX), "incomplete Openbox dependency lock")
        names = set()
        for row in debs:
            shape(row, {"package", "version", "sha256"}, label="Openbox deb")
            require(row["package"] in OPENBOX and row["package"] not in names, "unknown/duplicate Openbox package")
            names.add(row["package"])
            require(isinstance(row["version"], str) and re.fullmatch(r"[0-9A-Za-z.+:~_-]{1,80}", row["version"]),
                    "unsafe Debian version")
            check_hex(row["sha256"])
        require(next(row["version"] for row in debs if row["package"] == "openbox") == "3.6.1-12build5",
                "wrong Openbox release")
    return p


def run(args, *, cwd=ROOT, env=None, capture=False, check=True, limit=None, input_bytes=None):
    # Keep the shared lock in any still-running owned child, even if the
    # notebook interrupts the Python coordinator. A new recover cannot race it.
    result = subprocess.run([str(x) for x in args], cwd=cwd, env=env, input=input_bytes,
                            stdout=subprocess.PIPE if capture else None,
                            stderr=subprocess.STDOUT if capture else None, timeout=limit, check=False,
                            pass_fds=() if LOCK_FD is None else (LOCK_FD,))
    if check and result.returncode:
        raise RecoveryError(f"{Path(str(args[0])).name} exited {result.returncode}")
    if capture:
        return result.stdout.decode("utf-8", errors="replace").strip()
    return result.returncode


def git(*args, cwd=ROOT):
    return run(["git", "-C", cwd, *args], capture=True)


def public_git_env():
    # For explicitly public reads, do not ask Git's credential helpers,
    # inherit injected Git config, or run credential programs.
    env = os.environ.copy()
    for name in list(env):
        if (name.startswith(("GIT_CONFIG_", "GIT_TRACE")) or name in {
                "GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_NAMESPACE", "GIT_CONFIG",
                "GIT_ASKPASS", "SSH_ASKPASS", "GIT_SSH", "GIT_SSH_COMMAND", "GIT_CURL_VERBOSE",
                "GH_TOKEN", "GITHUB_TOKEN", "GITHUB_AUTH_TOKEN", "SSH_AUTH_SOCK"}):
            env.pop(name, None)
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_TERMINAL_PROMPT="0", GIT_ASKPASS="/bin/false", SSH_ASKPASS="/bin/false")
    return env


def verify_public_refs(plan):
    source = plan["source"]
    require("app_ref" in source and "engine_ref" in source,
            "--verify-public requires both actual immutable public checkpoint refs")
    # Run outside any repository so a local http.extraHeader or URL rewrite
    # cannot accidentally send an authenticated request for this public check.
    env = public_git_env()
    with tempfile.TemporaryDirectory(prefix="mmc-public-refs-") as temp:
        for name, url in (("app", APP_PUBLIC), ("engine", ENGINE_PUBLIC)):
            ref = branch_ref(source[name + "_ref"])
            out = run(["git", "-c", "credential.helper=", "-c", "http.extraHeader=",
                       "ls-remote", "--exit-code", url, ref], cwd=Path(temp), env=env,
                      capture=True, limit=60)
            require(out.splitlines() == [source[name] + "\t" + ref],
                    "public " + name + " checkpoint ref does not identify its exact commit")
    return True


def check_submodule_public_url():
    module = "submodule.engine/pumpkin.url"
    url = run(["git", "config", "--file", ROOT / ".gitmodules", "--get-all", module], capture=True)
    require(url.splitlines() == [ENGINE_PUBLIC], "engine/pumpkin is not the recorded public repository")
    local = run(["git", "config", "--local", "--get-all", module], capture=True, check=False)
    require(not local or local.splitlines() == [ENGINE_PUBLIC],
            "local engine submodule URL differs; use a clean public recovery checkout")


def source_check(plan, *, initialize=False, offline=False):
    wanted = plan["source"]
    require(git("rev-parse", "HEAD") == wanted["app"], "checkout does not match source.app")
    require(git("rev-parse", "HEAD:engine/pumpkin") == wanted["engine"], "engine gitlink differs from source.engine")
    check_submodule_public_url()
    require(not git("status", "--porcelain=v1", "--untracked-files=all", "--ignore-submodules=none"),
            "checkout must be clean (put plan/status under owned cache, not source)")
    submodules = git("submodule", "status", "--recursive").splitlines()
    require(not any(s.startswith(("+", "U")) for s in submodules), "submodule points at wrong or conflicted revision")
    if initialize and any(s.startswith("-") for s in submodules):
        require(not offline, "offline restore cannot initialize missing submodules")
        run(["git", "-c", "credential.helper=", "-c", "http.extraHeader=",
             "submodule", "update", "--init", "--recursive", "--depth", "1"], env=public_git_env())
    if initialize:
        require(not any(s.startswith(("-", "+", "U")) for s in git("submodule", "status", "--recursive").splitlines()),
                "submodules not fully restored")
        require(git("rev-parse", "HEAD", cwd=ROOT / "engine/pumpkin") == wanted["engine"]
                and not git("status", "--porcelain=v1", "--untracked-files=all", cwd=ROOT / "engine/pumpkin"),
                "engine checkout does not match the clean checkpoint")
    for task in plan["tasks"]:
        require(below(ROOT, task["scenario"]).is_file(), "missing committed qualification fixture: " + task["scenario"])
    for row in plan["packages"]:
        require((ROOT / "mods" / row["crate"] / "Cargo.toml").is_file(), "unknown crate " + row["crate"])
    for pin in plan["originals"]:
        if "port" in pin:
            lock = load_json(ROOT / "mods" / pin["port"] / "module-lock.json")
            require(lock["sha256"] == pin["sha256"], "original differs from committed module lock: " + pin["port"])
    return git("rev-parse", "HEAD^{tree}")


def atomic_json(path, value):
    atomic_bytes(path, canonical(value) + b"\n")


def atomic_bytes(path, data, mode=0o600):
    path.parent.mkdir(parents=True, exist_ok=True)
    require(not path.is_symlink(), "unsafe receipt " + str(path))
    fd, temporary = tempfile.mkstemp(prefix=".vm-recovery-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.chmod(temporary, mode)
        os.replace(temporary, path)
    finally:
        Path(temporary).unlink(missing_ok=True)


def utc():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")


@contextmanager
def single_worker(cache):
    global LOCK_FD
    cache.mkdir(parents=True, exist_ok=True)
    lock = below(cache, "recovery-receipts-v1/lock")
    lock.parent.mkdir(parents=True, exist_ok=True)
    with lock.open("a") as stream:
        try:
            fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise RecoveryError("another recovery owns this shared cache; do not start another build") from error
        LOCK_FD = stream.fileno()
        try:
            yield
        finally:
            LOCK_FD = None


def verified(path, expected, *, algorithm="sha256", size=None):
    return (path.is_file() and not path.is_symlink() and (size is None or path.stat().st_size == size)
            and digest(path, algorithm) == expected)


def download(url, path, expected, *, size=None, algorithm="sha256", offline=False):
    if verified(path, expected, algorithm=algorithm, size=size):
        return path
    require(not offline, "offline cache miss: " + path.name)
    require(urlparse(url).scheme == "https", "artifact must use HTTPS")
    path.parent.mkdir(parents=True, exist_ok=True)
    require(not path.is_symlink(), "unsafe archive path")
    with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=path.parent) as temporary:
        staged = Path(temporary) / "artifact"
        args = ["curl", "-fsSL", "--proto", "=https", "--proto-redir", "=https",
                "--retry", "3", "--connect-timeout", "15", "--max-time", "900"]
        args += ["--max-filesize", str(size if size is not None else 1 << 30)]
        run([*args, "-o", staged, url], limit=970)
        require(verified(staged, expected, algorithm=algorithm, size=size), "artifact hash/size mismatch: " + path.name)
        os.replace(staged, path)
    return path


def tree_digest(directory, *, external_links=False):
    """Hash the content and relative links of an owned extracted tool directory."""
    h = hashlib.sha256()
    for item in sorted(directory.rglob("*"), key=lambda p: p.relative_to(directory).as_posix()):
        relative = item.relative_to(directory).as_posix()
        if relative == ".receipt.json":
            continue
        if item.is_symlink():
            target = os.readlink(item)
            require(external_links or (not Path(target).is_absolute()
                                      and item.resolve().is_relative_to(directory.resolve())),
                    "external tool symlink " + relative)
            h.update(canonical([relative, "link", target]))
        elif item.is_file():
            h.update(canonical([relative, "file", stat.S_IMODE(item.stat().st_mode), digest(item)]))
        elif item.is_dir():
            h.update(canonical([relative, "directory"]))
        else:
            raise RecoveryError("unexpected tool entry " + relative)
    return h.hexdigest()


def read_receipt(path):
    try:
        return load_json(path)
    except (OSError, ValueError):
        return None


def publish_directory(staged, target):
    require(not target.is_symlink(), "unsafe destination directory")
    # A complete receipt is written inside staged before the directory becomes
    # usable. Only this helper's content-addressed directories are replaced.
    if target.exists():
        require(target.is_dir(), "unexpected cache destination")
        old = Path(tempfile.mkdtemp(prefix=".vm-recovery-invalid-", dir=target.parent))
        old.rmdir()
        os.replace(target, old)
        try:
            os.replace(staged, target)
        except BaseException:
            if not target.exists():
                os.replace(old, target)
            raise
        shutil.rmtree(old)
    else:
        os.replace(staged, target)


def tool_archive(cache, name, offline):
    spec = TOOLS[name]
    target = below(cache, f"tools/recovery-v1/{name}-{spec['sha256'][:16]}")
    receipt = read_receipt(target / ".receipt.json")
    if receipt and receipt.get("archive") == spec["sha256"] and receipt.get("tree") == tree_digest(target):
        return target
    archive = below(cache, f"cache/downloads/{spec['sha256']}.tar.gz")
    download(spec["url"], archive, spec["sha256"], size=spec.get("size"), offline=offline)
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=target.parent) as temp:
        unpacked = Path(temp) / "unpacked"
        unpacked.mkdir()
        with tarfile.open(archive, "r:gz") as bundle:
            members = bundle.getmembers()
            require(len(members) <= 100000 and sum(row.size for row in members) <= (2 << 30),
                    "oversized tool archive")
            require(hasattr(tarfile, "data_filter"), "Python with safe tar extraction support is required")
            bundle.extractall(unpacked, members=members, filter="data")
        staged = unpacked / spec["prefix"]
        executable = staged / spec["entry"]
        require(executable.is_file() and os.access(executable, os.X_OK), "missing runnable " + name)
        if name == "jdk":
            version = run([executable, "-version"], capture=True, limit=30)
            require('25.0.5' in version and '+8' in version, "unexpected Java compiler")
        else:
            version = run([executable, "-NoProfile", "-Command", "$PSVersionTable.PSVersion.ToString()"],
                          capture=True, limit=30)
            require(version == spec["version"], "unexpected PowerShell version")
        atomic_json(staged / ".receipt.json", {"archive": spec["sha256"], "tree": tree_digest(staged)})
        publish_directory(staged, target)
    return target


def system_tools(stock, install, offline):
    requirements = {"git": "git", "curl": "curl", "cc": "build-essential", "pkg-config": "pkg-config",
                    "jq": "jq", "unzip": "unzip", "timeout": "coreutils", "flock": "util-linux"}
    if stock:
        requirements |= {"Xvfb": "xvfb", "xvfb-run": "xvfb", "xauth": "xauth", "dpkg-deb": "dpkg"}
    missing = sorted({pkg for exe, pkg in requirements.items() if not shutil.which(exe)})
    if missing:
        require(install and not offline, "missing system packages (use --install-system): " + ", ".join(missing))
        apt = [] if os.geteuid() == 0 else ["sudo", "-n"]
        run([*apt, "apt-get", "update", "-qq"], limit=600)
        run([*apt, "apt-get", "install", "-y", "-qq", *missing], limit=1200)
        require(all(shutil.which(exe) for exe in requirements), "system dependency install incomplete")


def rust_toolchain(offline):
    local = str(Path.home() / ".cargo/bin")
    os.environ["PATH"] = local + os.pathsep + os.environ.get("PATH", "")
    if not shutil.which("rustup"):
        require(not offline, "official rustup bootstrap required")
        # Same official HTTPS bootstrap as vm-setup.sh. The actual compiler and
        # components are independently pinned and checked below.
        with tempfile.TemporaryDirectory(prefix="mmc-rustup-") as temp:
            path = Path(temp) / "rustup.sh"
            run(["curl", "-fsSL", "--proto", "=https", "--proto-redir", "=https",
                 "--connect-timeout", "15", "--max-time", "180", "-o", path, "https://sh.rustup.rs"], limit=200)
            run(["sh", path, "-y", "--default-toolchain", "none", "--profile", "minimal"], limit=600)
    require(tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"] == RUST,
            "recovery toolchain does not match committed Rust pin")
    def installed():
        try:
            # Avoid rustup's implicit network installation for an absent +toolchain.
            names = run(["rustup", "toolchain", "list"], capture=True, limit=30).splitlines()
            if not any(row.split()[0] == RUST + "-x86_64-unknown-linux-gnu" for row in names if row.strip()):
                return None
            components = run(["rustup", "component", "list", "--toolchain", RUST, "--installed"],
                             capture=True, limit=30).splitlines()
            if not all(any(c.startswith(name + "-") for c in components) for name in ("rustfmt", "clippy")):
                return None
            version = run(["rustc", "+" + RUST, "--version", "--verbose"], capture=True, limit=45)
            run(["cargo", "+" + RUST, "clippy", "--version"], capture=True, limit=45)
            run(["rustfmt", "+" + RUST, "--version"], capture=True, limit=45)
            return version if f"release: {RUST}" in version else None
        except (OSError, ValueError):
            return None
    version = installed()
    if version is None:
        require(not offline, "exact Rust compiler/components not cached")
        run(["rustup", "toolchain", "install", RUST, "--profile", "minimal",
             "--component", "rustfmt", "--component", "clippy"], limit=900)
        version = installed()
    require(version is not None, "Rust toolchain incomplete or different")
    return version


def fetch_json(url):
    require(urlparse(url).scheme == "https" and urlparse(url).hostname == "piston-meta.mojang.com",
            "unreviewed Mojang metadata URL")
    with tempfile.TemporaryDirectory(prefix="mmc-mojang-") as temp:
        path = Path(temp) / "metadata.json"
        run(["curl", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-filesize", str(8 << 20),
             "--connect-timeout", "15", "--retry", "3", "--max-time", "120", "-o", path, url], limit=140)
        return load_json(path, 8 << 20)


def mojang(cache, version, kind, offline, expected=None):
    require((version, kind) in {("26.3", "server"), ("1.20.1", "client")}, "unreviewed Mojang artifact")
    path = below(cache, f"cache/mc-{version}/{kind}.jar")
    # This old client archive is used only by the exact original nonmusical
    # asset-staging recipe. Receive previously authorized reference bytes;
    # never auto-fetch an external client archive to recover its art.
    if kind == "client":
        require(path.is_file() and not path.is_symlink(),
                "authorized retained Minecraft 1.20.1 client reference required")
    metadata = path.with_suffix(".receipt.json")
    row = read_receipt(metadata)
    if (not row or row.get("version") != version or row.get("kind") != kind
            or not re.fullmatch(r"[a-f0-9]{40}", str(row.get("sha1"))) or type(row.get("size")) is not int
            or row.get("size", 0) <= 0):
        require(not offline, "Mojang artifact receipt missing")
        manifest = fetch_json(BASE_MOJANG)
        selected = [v for v in manifest["versions"] if v["id"] == version]
        require(len(selected) == 1, "missing exact Minecraft release")
        entry = fetch_json(selected[0]["url"])["downloads"][kind]
        row = {"version": version, "kind": kind, **{k: entry[k] for k in ("sha1", "size", "url")}}
    require(expected is None or row["sha1"] == expected, "Minecraft client differs from asset recipe pin")
    require(urlparse(row["url"]).hostname == "piston-data.mojang.com" and
            re.fullmatch(r"[a-f0-9]{40}", row["sha1"]) and 0 < row["size"] <= (1 << 30),
            "invalid Mojang archive identity")
    download(row["url"], path, row["sha1"], size=row["size"], algorithm="sha1",
             offline=offline or kind == "client")
    atomic_json(metadata, row)
    return path


def original(cache, pin, offline):
    # Exactly the existing sanctioned intake metadata/validation/fetch path.
    import port_intake
    meta = below(cache, "cache/originals/metadata/" + pin["version"] + ".json")
    row = pin.get("metadata") or read_receipt(meta)
    if row is None:
        require(not offline, "missing exact Modrinth metadata " + pin["version"])
        doc = port_intake.catalog([pin["version"]], [], None, None)
        rows = doc["releases"]
        require(len(rows) == 1, "missing exact supported original release")
        row = rows[0]
    port_intake.validate(row)
    require(row["version"] == pin["version"] and row["filename"] == pin["filename"]
            and ("project" not in pin or row["project"] == pin["project"]), "original metadata differs from plan")
    target = below(cache, "cache/originals/" + row["sha512"] + "/" + pin["filename"])
    correct = verified(target, pin["sha256"], size=row["size"]) and digest(target, "sha512") == row["sha512"]
    if not correct:
        # The authorized reference archive, not arbitrary external media,
        # supplies the bytes. The existing intaker verifies the official size
        # and SHA-512. A missing local original is a real input blocker, even
        # during online toolchain preparation.
        search = [target.parent, cache / "cache/port-jars", ROOT / "cache/port-jars"]
        path = port_intake.cached(row, SimpleNamespace(jars=search, fetch=False))
        require(verified(path, pin["sha256"], size=row["size"]), "original differs from locked SHA-256")
        target.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=target.parent) as temp:
            new = Path(temp) / "original"
            shutil.copyfile(path, new)
            require(verified(new, pin["sha256"], size=row["size"]) and digest(new, "sha512") == row["sha512"],
                    "original changed during cache copy")
            os.replace(new, target)
    atomic_json(meta, row)
    return target, row


def deb_info(path):
    return {name: run(["dpkg-deb", "-f", path, name.capitalize()], capture=True, limit=45)
            for name in ("package", "version", "architecture")}


def openbox(cache, plan, offline, install):
    # If a prior actual lock is in the plan, every package must match it. A
    # first bootstrap can resolve the fixed package list from signed Ubuntu apt
    # metadata and records the actual package/version hashes for future plans.
    lock_path = below(cache, "cache/openbox/lock.json")
    rows = plan.get("openbox_debs") or read_receipt(lock_path)
    debdir = below(cache, "cache/openbox/debs")
    debdir.mkdir(parents=True, exist_ok=True)
    if rows is None:
        require(not offline, "missing signed Openbox dependency lock")
        expected = None
        names = ["openbox=3.6.1-12build5", *sorted(OPENBOX - {"openbox"})]
    else:
        require(type(rows) is list and {r["package"] for r in rows} == OPENBOX
                and len(rows) == len(OPENBOX), "invalid cached Openbox package lock")
        for row in rows:
            check_hex(row["sha256"])
            require(re.fullmatch(r"[0-9A-Za-z.+:~_-]{1,80}", row["version"]), "invalid cached apt version")
        require(next(r["version"] for r in rows if r["package"] == "openbox") == "3.6.1-12build5",
                "wrong cached Openbox release")
        expected = {r["package"]: r for r in rows}
        names = [r["package"] + "=" + r["version"] for r in rows]
    selected = {}
    if expected:
        for row in rows:
            path = debdir / (row["sha256"] + ".deb")
            if verified(path, row["sha256"]):
                selected[row["package"]] = path
    missing = [name for name in names if name.split("=")[0] not in selected]
    if missing:
        require(not offline, "uncached Openbox Debian dependencies")
        if install and run(["apt-cache", "show", "openbox=3.6.1-12build5"], check=False, limit=30):
            apt = [] if os.geteuid() == 0 else ["sudo", "-n"]
            run([*apt, "apt-get", "update", "-qq"], limit=600)
        with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=debdir) as temp:
            run(["apt-get", "download", *missing], cwd=Path(temp), limit=360)
            for path in Path(temp).glob("*.deb"):
                info = deb_info(path)
                name = info["package"]
                require(name in OPENBOX and name not in selected and info["architecture"] in {"amd64", "all"},
                        "unexpected Openbox package")
                hash_ = digest(path)
                if expected:
                    require(info["version"] == expected[name]["version"] and hash_ == expected[name]["sha256"],
                            "Openbox dependency differs from captured lock")
                dest = debdir / (hash_ + ".deb")
                os.replace(path, dest)
                selected[name] = dest
    require(set(selected) == OPENBOX, "missing Openbox dependency")
    actual = [{"package": name, "version": deb_info(path)["version"], "sha256": digest(path)}
              for name, path in sorted(selected.items())]
    require(next(r["version"] for r in actual if r["package"] == "openbox") == "3.6.1-12build5",
            "wrong Openbox release")
    if expected:
        require(actual == sorted(rows, key=lambda r: r["package"]), "Openbox dependency metadata changed")
    target = below(cache, "tools/recovery-v1/openbox-" + key(actual)[:16])
    receipt = read_receipt(target / ".receipt.json")
    if not receipt or receipt.get("packages") != actual or receipt.get("tree") != tree_digest(target, external_links=True):
        target.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=target.parent) as temp:
            staged = Path(temp) / "openbox"
            staged.mkdir()
            for path in selected.values():
                run(["dpkg-deb", "-x", path, staged], limit=90)
            exe = staged / "usr/bin/openbox"
            require(exe.is_file() and (staged / "etc/xdg/openbox/rc.xml").is_file(), "Openbox extraction incomplete")
            env = dict(os.environ, LD_LIBRARY_PATH=f"{staged}/usr/lib/x86_64-linux-gnu:{staged}/lib/x86_64-linux-gnu")
            require("not found" not in run(["ldd", exe], env=env, capture=True, limit=30), "Openbox shared library missing")
            atomic_json(staged / ".receipt.json", {"packages": actual, "tree": tree_digest(staged, external_links=True)})
            publish_directory(staged, target)
    atomic_json(lock_path, actual)
    return target, actual


def tool_env(cache, java, powershell, server, wm, jobs, offline):
    env = os.environ.copy()
    # No unchecked user-local compiler overrides or credentials are written to
    # the recovery receipt. Preserve the existing standard Cargo registry cache.
    for name in list(env):
        if name.startswith(("CARGO_PROFILE_", "CARGO_TARGET_", "CARGO_BUILD_RUST")) or name in {
                "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
                "CARGO_BUILD_TARGET", "RUSTDOCFLAGS", "RUSTUP_TOOLCHAIN"}:
            env.pop(name, None)
    exports = {"JAVA_HOME": str(java), "GRADLE_USER_HOME": str(cache / "cache/gradle"),
               "PUMPKIN_MINECRAFT_SERVER_JAR": str(server), "CARGO_TARGET_DIR": str(cache / "target"),
               "CARGO_INCREMENTAL": "0", "CARGO_PROFILE_PACK_INCREMENTAL": "false",
               "CARGO_BUILD_JOBS": str(jobs), "RUSTUP_TOOLCHAIN": RUST}
    if wm:
        exports["MMC_CLIENT_OPENBOX_HOME"] = str(wm)
    if offline:
        exports["CARGO_NET_OFFLINE"] = "true"
    gradle = Path(exports["GRADLE_USER_HOME"])
    gradle.mkdir(parents=True, exist_ok=True)
    require(not any((gradle / name).exists() for name in ("init.gradle", "init.gradle.kts", "init.d")),
            "recover only into an isolated Gradle home without init overrides")
    path_prefix = os.pathsep.join(map(str, (powershell, java / "bin", Path.home() / ".cargo/bin")))
    env.update(exports)
    env["PATH"] = path_prefix + os.pathsep + env.get("PATH", "")
    lines = ["# Verified VM recovery tool paths; no credentials or test status.", *(
        "export " + k + "=" + shlex.quote(v) for k, v in exports.items()),
        "export PATH=" + shlex.quote(path_prefix + ":") + '"$PATH"']
    env_path = below(cache, "recovery-receipts-v1/vm-env.sh")
    atomic_bytes(env_path, ("\n".join(lines) + "\n").encode())
    return env, env_path


def gradle_distribution(cache, env, offline):
    wrapper = ROOT / "companion/gradle/wrapper"
    config = (wrapper / "gradle-wrapper.properties").read_text(encoding="utf-8")
    expected = [
        r"distributionUrl=https\://downloads.gradle.org/distributions/gradle-9.9.1-bin.zip",
        "distributionSha256Sum=d8a18a7a841dd5df825d35a685fad6f2d7f12ac0c280e57b67c27b4a520ba228",
    ]
    for line in expected:
        field = line.split("=", 1)[0] + "="
        require([s for s in config.splitlines() if s.startswith(field)] == [line],
                "Gradle wrapper pin differs from verified stock launcher")
    installed = below(cache, "cache/gradle/wrapper/dists/gradle-9.9.1-bin/3ls9ph24bttoftw55f7whsyo0")
    if offline:
        require((installed / "gradle-9.9.1-bin.zip.ok").is_file()
                and (installed / "gradle-9.9.1/lib/gradle-launcher-9.9.1.jar").is_file(),
                "offline Gradle distribution not provisioned")
    out = run([Path(env["JAVA_HOME"]) / "bin/java", "-classpath", wrapper / "gradle-wrapper.jar",
               "org.gradle.wrapper.GradleWrapperMain", "--no-daemon", "--console=plain", "--version"],
              env=env, capture=True, limit=600)
    require("Gradle 9.9.1" in out.splitlines(), "verified Gradle wrapper distribution absent")
    return str(installed)


def assert_unchanged(tree):
    require(git("rev-parse", "HEAD^{tree}") == tree
            and not git("status", "--porcelain=v1", "--untracked-files=all", "--ignore-submodules=none"),
            "source changed while recovering; no cache receipt installed")


def elf(path):
    require(path.is_file() and not path.is_symlink() and os.access(path, os.X_OK), "missing executable " + path.name)
    with path.open("rb") as stream:
        header = stream.read(20)
    require(len(header) == 20 and header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\x3e\x00",
            "not a GNU x86_64 ELF: " + path.name)


def mmc(path, crate):
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        require(len(names) == len(set(names)) and "mod.json" in names and "linux-x86_64.so" in names,
                "incomplete or duplicate MMC archive")
        require(z.getinfo("mod.json").file_size <= 65536, "oversized MMC manifest")
        info = json.loads(z.read("mod.json"), object_pairs_hook=unique_pairs)
        require(info["id"] == crate and type(info["abi"]) is int, "wrong packed mod identity")
        with z.open("linux-x86_64.so") as stream:
            header = stream.read(20)
        require(len(header) == 20 and header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\x3e\x00",
                "wrong packed native library architecture")


def artifact_receipt(directory, identity, names):
    row = read_receipt(directory / ".receipt.json")
    if not isinstance(row, dict) or row.get("identity") != identity or not isinstance(row.get("artifacts"), dict):
        return None
    if set(row["artifacts"]) != set(names):
        return None
    for name in names:
        item = row["artifacts"][name]
        if (not isinstance(item, dict) or not isinstance(item.get("sha256"), str)
                or not HEX64.fullmatch(item["sha256"]) or type(item.get("size")) is not int
                or item["size"] <= 0 or not verified(directory / name, item["sha256"], size=item["size"])):
            return None
    return row


def finish_artifacts(directory, identity, names, origin):
    row = {"identity": identity, "origin": origin, "artifacts": {
        n: {"sha256": digest(directory / n), "size": (directory / n).stat().st_size} for n in names}}
    atomic_json(directory / ".receipt.json", row)
    return row


def cargo_command(jobs, offline, packages):
    return ["cargo", "+" + RUST, "build", "--locked", "--profile", "pack",
            "--manifest-path", "engine/Cargo.toml", "-j" + str(jobs),
            *([ "--offline"] if offline else []), *(part for p in packages for part in ("-p", p))]


def kernel(cache, compiler, env, jobs, offline, tree):
    # Exactly the published Linux release helper's existing build-input tree
    # identity; a docs/mod-only checkpoint can reuse the verified server.
    inputs = ("engine", "api", "Cargo.toml", "rust-toolchain.toml", ".cargo")
    identity = {"input_tree": git("ls-tree", "HEAD", "--", *inputs),
                "platform": PLATFORM, "compiler": compiler, "profile": "pack", "incremental": False}
    names = ("pack-dev", "moddedmc-bot", "moddedmc-harness")
    target = below(cache, "kits/recovery-v1/kernel-" + key(identity)[:24])
    current = artifact_receipt(target, identity, names)
    if current:
        for name in names:
            elf(target / name)
        return target, current
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=target.parent) as temp:
        staged = Path(temp) / "kit"
        staged.mkdir()
        prebuilt = not offline and run(["bash", "scripts/vm-binaries.sh", "HEAD", staged],
                                       env=env, check=False, limit=400) == 0
        origin = {"kind": "compiled"}
        if prebuilt:
            published = (staged / "commit.txt").read_text().strip()
            check_hex(published, HEX40)
            # Retain the existing release verification and apply the more
            # conservative recovery comparison as well (root Cargo config).
            prebuilt = git("ls-tree", published, "--", *inputs) == identity["input_tree"]
        if prebuilt:
            origin = {"kind": "verified-published", "commit": published}
            run(cargo_command(jobs, offline, ["moddedmc-harness"]), env=env)
        else:
            (staged / "commit.txt").unlink(missing_ok=True)
            run(cargo_command(jobs, offline, names), env=env)
        for name in names:
            if not prebuilt or name == "moddedmc-harness":
                shutil.copy2(Path(env["CARGO_TARGET_DIR"]) / "pack" / name, staged / name)
            elf(staged / name)
        assert_unchanged(tree)
        row = finish_artifacts(staged, identity, names, origin)
        publish_directory(staged, target)
    return target, row


def caves_assets(cache, release, client, env, tree):
    identity = {"app_tree": tree, "original": digest(release), "client": digest(client, "sha1")}
    target = below(cache, "kits/recovery-v1/caves-assets-" + key(identity)[:24])
    name = "assets.zip"
    if artifact_receipt(target, identity, [name]):
        return target / name
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=target.parent) as temp:
        staged = Path(temp) / "assets"
        staged.mkdir()
        run([sys.executable, ROOT / "scripts/stage-alexscaves-release-assets.py", release,
             client, staged / name], env=env)
        assert_unchanged(tree)
        finish_artifacts(staged, identity, [name], {"kind": "exact-local-asset-stage"})
        publish_directory(staged, target)
    return target / name


def pack_command(row, asset, book, output):
    # Convert only validated typed options using a fixed PowerShell expression
    # that reads JSON on stdin. Never interpolate a manifest into executable code.
    args = {"Crate": row["crate"], "OutDir": str(output), "Locked": True}
    if asset:
        args["AssetPack"] = str(asset)
    if book:
        args["BookJar"] = str(book)
    for field, name in (("features", "Features"), ("replace_sound_definitions", "ReplaceSoundDefinitions"),
                        ("replace_item_definitions", "ReplaceItemDefinitions"), ("server_asset_copies", "ServerAssetCopies"),
                        ("include_structure_templates", "IncludeStructureTemplates"),
                        ("include_registry_mappings", "IncludeRegistryMappings")):
        if row.get(field):
            args[name] = row[field]
    command = "$ErrorActionPreference = 'Stop'; $p = [Console]::In.ReadToEnd() | ConvertFrom-Json -AsHashtable; & ./scripts/pack-mod.ps1 @p"
    return ["pwsh", "-NoProfile", "-Command", command], canonical(args)


def package(cache, row, originals, env, tree, compiler, client):
    asset = row.get("asset")
    asset_path = None
    if asset:
        if asset["kind"] == "original":
            asset_path = originals[asset["version"]]
        elif asset["kind"] == "alexscaves":
            require(client is not None, "missing verified Mojang asset staging dependency")
            asset_path = caves_assets(cache, originals[asset["version"]], client, env, tree)
        elif asset["kind"] == "retained":
            asset_path = below(cache, asset["path"])
            require(verified(asset_path, asset["sha256"]), "missing or changed retained asset pack")
    book = originals.get(row.get("book_version"))
    identity = {"app_tree": tree, "compiler": compiler, "platform": PLATFORM, "profile": "pack",
                "packer_runtime": TOOLS["pwsh"]["sha256"], "recipe": row,
                "asset_sha256": digest(asset_path) if asset_path else None, "book_sha256": digest(book) if book else None}
    crate = row["crate"]
    target = below(cache, "kits/recovery-v1/mod-" + crate + "-" + key(identity)[:24])
    name = crate + ".mmc"
    receipt = artifact_receipt(target, identity, [name])
    if receipt:
        mmc(target / name, crate)
        return target / name, receipt
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=target.parent) as temp:
        staged = Path(temp) / "module"
        staged.mkdir()
        args, payload = pack_command(row, asset_path, book, staged)
        run(args, env=env, input_bytes=payload)
        mmc(staged / name, crate)
        assert_unchanged(tree)
        receipt = finish_artifacts(staged, identity, [name], {"kind": "scoped-package"})
        publish_directory(staged, target)
    return target / name, receipt


def cohort(cache, crates, artifacts):
    names = [crate + ".mmc" for crate in sorted(crates)]
    identity = {"packages": {n: artifacts[n[:-4]][1] for n in names}}
    for name in names:
        require(verified(artifacts[name[:-4]][0], identity["packages"][name]),
                "package receipt changed before cohort assembly")
    target = below(cache, "kits/recovery-v1/cohort-" + key(identity)[:24])
    receipt = artifact_receipt(target, identity, names)
    if receipt:
        return target, receipt
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".vm-recovery-", dir=target.parent) as temp:
        staged = Path(temp) / "mods"
        staged.mkdir()
        for name in names:
            # The cache is immutable and content addressed; avoid a second
            # copy of licensed assets when the filesystem supports hardlinks.
            source = artifacts[name[:-4]][0]
            dest = staged / name
            try:
                os.link(source, dest)
            except OSError:
                shutil.copyfile(source, dest)
            require(verified(dest, identity["packages"][name]), "package changed during cohort assembly")
        receipt = finish_artifacts(staged, identity, names, {"kind": "exact-cohort"})
        publish_directory(staged, target)
    return target, receipt


class Status:
    def __init__(self, cache, plan, tree):
        self.path = below(cache, "recovery-receipts-v1/status-" + key(plan)[:24] + ".json")
        self.value = {"format": 1, "plan_sha256": key(plan), "source": plan["source"], "app_tree": tree,
                      "phases": {}, "test_plan": [{**task, "fixture_sha256": digest(below(ROOT, task["scenario"]))}
                                                  for task in plan["tasks"]],
                      "qualification": "not executed by bootstrap"}
        prior = read_receipt(self.path)
        if prior and all(prior.get(k) == self.value[k] for k in ("plan_sha256", "source", "app_tree")):
            self.value["phases"] = prior.get("phases", {})
            for phase in self.value["phases"].values():
                if phase.get("state") == "running":
                    phase["state"] = "interrupted"
                elif phase.get("state") == "ready":
                    # A retained status file is historical evidence, not proof
                    # that a newly connected backend still has those bytes.
                    phase["state"] = "previously_ready_unchecked"
        self.save()
    def save(self):
        self.value["updated_utc"] = utc()
        atomic_json(self.path, self.value)
    def stage(self, name, fn):
        self.value["phases"][name] = {"state": "running"}
        self.save()
        try:
            result, evidence = fn()
        except BaseException as error:
            self.value["phases"][name] = {"state": "incomplete", "ended_utc": utc(),
                                          "failure_type": type(error).__name__}
            if isinstance(error, RecoveryError):
                self.value["phases"][name]["reason"] = str(error)[:400]
            self.save()
            raise
        self.value["phases"][name] = {"state": "ready", "evidence": evidence, "ended_utc": utc()}
        self.save()
        return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plan", type=Path)
    parser.add_argument("--cache", type=Path, required=True, help="owned shared cache; no auto-mount or upload")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--prepare", action="store_true", help="restore exact tools, originals and Mojang files")
    mode.add_argument("--build", action="store_true", help="also recover or build the scoped kernel and planned mods")
    parser.add_argument("--install-system", action="store_true", help="allow missing signed distro packages")
    parser.add_argument("--offline", action="store_true", help="only use already verified cached inputs")
    parser.add_argument("--verify-public", action="store_true",
                        help="read-only unauthenticated check of both immutable public branch pins")
    parser.add_argument("--jobs", type=int, default=min(6, os.cpu_count() or 2))
    args = parser.parse_args(argv)
    try:
        require(platform.system() == "Linux" and platform.machine() == "x86_64", "expected Linux x86_64 recovery host")
        require(1 <= args.jobs <= min(12, os.cpu_count() or 1), "invalid scoped build job count")
        require(args.cache.is_absolute() and not args.cache.is_symlink(), "--cache must be an absolute owned path")
        cache = args.cache
        plan = read_plan(args.plan)
        require(not (args.offline and args.verify_public), "offline recovery cannot verify public refs")
        tree = source_check(plan)
        if args.verify_public:
            verify_public_refs(plan)
        if not (args.prepare or args.build):
            print(json.dumps({"plan_sha256": key(plan), "source": plan["source"], "app_tree": tree,
                              "public_refs_verified": args.verify_public,
                              "prepare": True, "package_crates": [p["crate"] for p in plan["packages"]],
                              "tests": plan["tasks"], "executed": False}, indent=2))
            return 0
        with single_worker(cache):
            source_check(plan, initialize=True, offline=args.offline)
            status = Status(cache, plan, tree)
            if args.verify_public:
                status.value["public_refs_verified_utc"] = utc()
                status.save()
            status.stage("system", lambda: (system_tools(plan["stock"], args.install_system, args.offline), "available"))
            compiler = status.stage("rust", lambda: ((v := rust_toolchain(args.offline)), v))
            java = status.stage("java", lambda: ((v := tool_archive(cache, "jdk", args.offline)), str(v)))
            pwsh = status.stage("pwsh", lambda: ((v := tool_archive(cache, "pwsh", args.offline)), str(v)))
            server = status.stage("mojang-server", lambda: ((v := mojang(cache, "26.3", "server", args.offline)),
                                                            {"sha1": digest(v, "sha1"), "path": str(v)}))
            wm = None
            if plan["stock"]:
                wm = status.stage("openbox", lambda: ((v := openbox(cache, plan, args.offline, args.install_system))[0],
                                                      {"path": str(v[0]), "debs": v[1]}))
            env, env_path = tool_env(cache, java, pwsh, server, wm, args.jobs, args.offline)
            if plan["stock"]:
                status.stage("gradle-distribution", lambda: (
                    (v := gradle_distribution(cache, env, args.offline)),
                    {"path": v, "version": "9.9.1", "runtime_dependencies": "actual stock run required"}))
            originals = {}
            for pin in plan["originals"]:
                version = pin["version"]
                originals[version] = status.stage("original-" + version,
                    lambda pin=pin: ((v := original(cache, pin, args.offline))[0],
                                     {"sha256": pin["sha256"], "path": str(v[0]), "metadata": v[1]}))
            client = None
            if any((row.get("asset") or {}).get("kind") == "alexscaves" for row in plan["packages"]):
                client = status.stage("caves-client-source", lambda: (
                    (v := mojang(cache, "1.20.1", "client", args.offline, CAVES_CLIENT_SHA)),
                    {"sha1": digest(v, "sha1"), "path": str(v)}))
            if args.build:
                status.stage("kernel", lambda: ((v := kernel(cache, compiler, env, args.jobs, args.offline, tree))[0],
                                                 {"path": str(v[0]), **v[1]}))
                artifacts = {}
                for row in plan["packages"]:
                    phase = "package-" + row["crate"]
                    path = status.stage(phase, lambda row=row: (
                        (v := package(cache, row, originals, env, tree, compiler, client))[0],
                        {"path": str(v[0]), **v[1]}))
                    artifacts[row["crate"]] = (path, status.value["phases"][phase]["evidence"]["artifacts"][
                        row["crate"] + ".mmc"]["sha256"])
                groups = {tuple(sorted(row["packages"])) for row in plan["tasks"]}
                if artifacts:
                    groups.add(tuple(sorted(artifacts)))
                cohorts = {}
                for crates in sorted(groups):
                    cohorts[crates] = status.stage("cohort-" + key(crates)[:16], lambda crates=crates: (
                        (v := cohort(cache, crates, artifacts))[0],
                        {"path": str(v[0]), **v[1]}))
                for task in status.value["test_plan"]:
                    task["mods_directory"] = str(cohorts[tuple(sorted(task["packages"]))])
                source_check(plan, initialize=True, offline=True)
            status.value["environment"] = str(env_path)
            status.save()
            print(f"Recovery receipts: {status.path}\nsource {shlex.quote(str(env_path))}")
            print("No gameplay tests were executed. Use the qualification queue's exact task plan.")
        return 0
    except (OSError, ValueError, TypeError, subprocess.TimeoutExpired, zipfile.BadZipFile, KeyError, tarfile.TarError) as exc:
        print(f"Recovery stopped: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
