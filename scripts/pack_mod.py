#!/usr/bin/env python3
"""Fast incremental .mmc mod packer (drop-in Python equivalent of scripts/pack-mod.ps1).

Eliminates PowerShell startup, redundant `cargo pkgid` / `cargo metadata` invocations,
and slow Deflate recompression of local dev/pack artifacts while producing a valid
`.mmc` archive (mod.json + <os>-<arch>.<ext> + data/** + assets/** + LICENSE.md).
"""

import argparse
import hashlib
import json
import os
import shutil
import platform
import posixpath
import re
import stat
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


# This is intentionally a narrow source-graft preflight, not Rust compilation or
# dependency resolution. Only direct, simple quoted include_bytes!/include_str!
# paths into tests/fixtures are admitted. Report other macro arguments separately.
_FIXTURE_TOKENS = re.compile(
    r'//|/\*|\b(?:br|cr|r)(?P<hashes>#{0,255})"|'
    r"'(?:\\(?:u\{[0-9A-Fa-f_]+\}|x[0-9A-Fa-f]{2}|.)|[^'\\\n])'|"
    r'"|\b(?P<include>include_(?:bytes|str))\s*!'
)
_FIXTURE_ARG = re.compile(r'\s*\(\s*"([a-zA-Z0-9_./-]+)"\s*,?\s*\)')


def literal_fixture_sites(text: str, source: str) -> tuple[list[dict], list[dict]]:
    """Recognize direct literal fixture paths outside comments and strings."""
    sites, unsupported = [], []
    block_boundary = re.compile(r"/\*|\*/")
    i = 0
    while token := _FIXTURE_TOKENS.search(text, i):
        value = token.group()
        i = token.end()
        if value == "//":
            i = text.find("\n", i)
            if i == -1:
                break
        elif value == "/*":
            depth = 1
            while depth:
                boundary = block_boundary.search(text, i)
                if boundary is None:
                    raise ValueError(f"unterminated comment in {source}")
                depth += 1 if boundary.group() == "/*" else -1
                i = boundary.end()
        elif token.group("hashes") is not None:
            end = '"' + token.group("hashes")
            close = text.find(end, i)
            if close == -1:
                raise ValueError(f"unterminated raw string in {source}")
            i = close + len(end)
        elif value == '"':
            while i < len(text) and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
            if i >= len(text):
                raise ValueError(f"unterminated string in {source}")
            i += 1
        elif token.group("include") is not None:
            site = dict(source=source, line=text.count("\n", 0, token.start()) + 1,
                        macro=token.group("include"))
            argument = _FIXTURE_ARG.match(text, i)
            if argument is None:
                unsupported.append(site)
                continue
            i = argument.end()
            literal = argument.group(1)
            target = posixpath.normpath(posixpath.join(posixpath.dirname(source), literal))
            if target.startswith("tests/fixtures/"):
                if literal != posixpath.relpath(target, posixpath.dirname(source)):
                    raise ValueError(f"noncanonical fixture literal at {source}:{site['line']}: {literal}")
                sites.append(dict(site, path=target))
    return sites, unsupported


def check_declared_generated_rust(root, selected, entries, tree, tracked_bytes, modules):
    """Check only existing tracked locks, Rust outputs and their declared raw rule digests."""
    outputs, rules, receipts = {}, {}, []

    def pin(value, where):
        if not isinstance(value, str) or not re.fullmatch(r"[a-f0-9]{64}", value):
            raise ValueError(f"invalid generated module lock digest: {where}")
        return value

    for crate in selected:
        prefix = f"mods/{crate}/"
        port = root / prefix
        lock_path = prefix + modules.LOCK
        if lock_path not in entries:
            # An optional local/untracked lock is not a selected HEAD declaration.
            receipts.append(dict(crate=crate, status="not_tracked"))
            continue
        raw = tracked_bytes(lock_path, entries, where="selected module lock")
        lock = modules.decode_module_lock(port, raw)
        checked, excluded, crate_rules = 0, [], set()
        for family, record in sorted(lock["modules"].items()):
            relative = modules.RUST.get(family, "")
            if not relative.startswith("src/") or not relative.endswith(".rs"):
                excluded.append(family)
                continue
            path = prefix + relative
            if not isinstance(record, dict) or record.get("path") != relative:
                raise ValueError(f"invalid locked generated Rust path: {lock_path} ({family})")
            if path not in entries:
                raise ValueError(f"missing tracked generated Rust declared by {lock_path}: {path}")
            if path in outputs:
                raise ValueError(f"duplicate locked generated Rust path: {path}")
            outputs[path] = pin(record.get("sha256"), path)
            declared = record.get("rules")
            known = {item.name for item in modules.policies(port, family)}
            if not isinstance(declared, dict) or not declared.keys() <= known:
                raise ValueError(f"invalid raw rule declarations: {lock_path} ({family})")
            for name, expected in declared.items():
                rule = prefix + name
                expected = pin(expected, rule)
                if rule in rules and rules[rule] != expected:
                    raise ValueError(f"conflicting locked raw rule digests: {rule}")
                rules[rule] = expected
                crate_rules.add(rule)
            checked += 1
        receipts.append(dict(crate=crate, status="checked", lock=lock_path, blob=entries[lock_path][2],
                             rust_modules=checked, raw_rules=len(crate_rules), non_rust_excluded=excluded))

    members = tree(sorted(rules))
    for rule, expected in sorted(rules.items()):
        raw = tracked_bytes(rule, members, where="declared generated module rule")
        if modules.port_sync.digest(raw) != expected:
            raise ValueError(f"generated module lock raw rule digest mismatch: {rule}")
    return outputs, receipts


def check_test_fixture_includes(root: Path, crates: list[str]) -> dict:
    """Check recognized fixtures and declared generated Rust/rules at selected tracked HEAD."""
    import port_modules

    root = root.resolve(strict=True)
    selected = sorted({name.strip() for raw in crates for name in raw.split(",") if name.strip()})
    if not selected or any(not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", name) for name in selected):
        raise ValueError("fixture preflight requires explicit local mod crates")
    if len(selected) > 32:
        raise ValueError("fixture preflight supports at most 32 selected crates")

    def git(*args: str) -> bytes:
        # A paired ambient GIT_DIR/GIT_WORK_TREE can pass the worktree check
        # while choosing a different commit and omitting declared locks.
        env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
        env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                   GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1",
                   GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL="")
        raw = subprocess.run(["git", "--no-replace-objects", "--literal-pathspecs", *args], cwd=root, env=env,
                             check=True, capture_output=True, timeout=60).stdout
        if len(raw) > 16 * 1024 * 1024:
            raise ValueError("fixture preflight Git receipt exceeds bound")
        return raw

    def head() -> str:
        return git("rev-parse", "--verify", "HEAD^{commit}").decode("ascii").strip()

    if Path(git("rev-parse", "--show-toplevel").decode("utf-8").strip()).resolve() != root:
        raise ValueError("fixture preflight does not match the selected Git worktree")
    revision = head()
    object_format = git("rev-parse", "--show-object-format").decode("ascii").strip()
    if object_format not in ("sha1", "sha256") or not re.fullmatch(
            r"[a-f0-9]{40}" if object_format == "sha1" else r"[a-f0-9]{64}", revision):
        raise ValueError("fixture preflight requires an exact Git commit/object format")

    def tree(paths: list[str]) -> dict:
        if not paths:
            return {}
        records = {}
        for offset in range(0, len(paths), 48):
            batch = paths[offset:offset + 48]
            for record in git("ls-tree", "-rz", "--full-tree", revision, "--", *batch).split(b"\0"):
                if not record:
                    continue
                meta, name = record.split(b"\t", 1)
                mode, kind, oid = meta.decode("ascii").split()
                path = name.decode("utf-8")
                if path in records:
                    raise ValueError(f"duplicate fixture preflight Git path: {path}")
                records[path] = (mode, kind, oid)
        return records

    total = 0

    def tracked_bytes(path: str, entries: dict, *, where: str) -> bytes:
        nonlocal total
        if not re.fullmatch(r"[a-zA-Z0-9_./-]+", path) or any(
                part in ("", ".", "..") for part in path.split("/")):
            raise ValueError(f"invalid fixture preflight path: {path}")
        mode, kind, oid = entries.get(path, ("", "", ""))
        if mode not in ("100644", "100755") or kind != "blob":
            raise ValueError(f"untracked or nonregular fixture preflight path: {path} ({where})")
        file = root / path
        try:
            for parent in file.parents:
                if parent == root:
                    break
                if not stat.S_ISDIR(parent.lstat().st_mode):
                    raise ValueError(f"linked or special fixture preflight directory: {parent} ({where})")
            before = file.lstat()
            if not stat.S_ISREG(before.st_mode) or before.st_size > 8 * 1024 * 1024:
                raise ValueError(f"linked, special or oversized fixture preflight file: {path} ({where})")
            with file.open("rb") as stream:
                raw = stream.read(8 * 1024 * 1024 + 1)
            after = file.lstat()
        except FileNotFoundError as error:
            raise ValueError(f"missing fixture preflight path: {path} ({where})") from error
        def identity(st):
            return st.st_dev, st.st_ino, st.st_mode, st.st_size, st.st_mtime_ns

        if identity(before) != identity(after) or len(raw) != before.st_size:
            raise ValueError(f"fixture preflight file changed while reading: {path} ({where})")
        actual = hashlib.new(object_format, f"blob {len(raw)}\0".encode("ascii") + raw).hexdigest()
        if actual != oid:
            raise ValueError(f"fixture preflight bytes differ from selected HEAD: {path} ({where})")
        total += len(raw)
        if total > 64 * 1024 * 1024:
            raise ValueError("fixture preflight selected bytes exceed bound")
        return raw

    prefixes = [f"mods/{crate}/{name}" for crate in selected
                for name in ("Cargo.toml", "build.rs", "src", "tests", "examples", "benches",
                             port_modules.LOCK)]
    entries = tree(prefixes)
    sources = sorted(path for path in entries if path.endswith(".rs"))
    if len(sources) > 4096:
        raise ValueError("fixture preflight selected sources exceed bound")
    for crate in selected:
        manifest = f"mods/{crate}/Cargo.toml"
        tracked_bytes(manifest, entries, where=crate)
        if not any(path.startswith(f"mods/{crate}/") for path in sources):
            raise ValueError(f"no tracked Rust source for {crate}")

    locked_outputs, module_locks = check_declared_generated_rust(
        root, selected, entries, tree, tracked_bytes, port_modules)
    sites, unsupported = [], []
    for source in sources:
        raw = tracked_bytes(source, entries, where="selected Rust source")
        if source in locked_outputs and port_modules.port_sync.digest(raw) != locked_outputs[source]:
            raise ValueError(f"generated module lock Rust digest mismatch: {source}")
        found, skipped = literal_fixture_sites(raw.decode("utf-8"), source)
        sites.extend(found)
        unsupported.extend(skipped)
    if len(sites) + len(unsupported) > 4096:
        raise ValueError("fixture preflight macro sites exceed bound")
    by_path = {}
    for site in sites:
        by_path.setdefault(site["path"], []).append(site)
    members = tree(sorted(by_path))
    fixtures = []
    for path, references in sorted(by_path.items()):
        first = references[0]
        raw = tracked_bytes(path, members, where=f"{first['source']}:{first['line']}")
        fixtures.append(dict(path=path, blob=members[path][2], sha256=hashlib.sha256(raw).hexdigest(),
                             bytes=len(raw), sites=references))
    if head() != revision:
        raise ValueError("fixture preflight HEAD changed during inspection")
    return dict(revision=revision, crates=selected, source_files=len(sources), fixtures=fixtures,
                unsupported_macros=unsupported, scope="direct literal test fixture includes",
                module_locks=module_locks,
                module_lock_scope="declared Rust and raw rule lock digests (LF-normalized; no resources)")


# Only the observed shared app `pack` SDK collision is covered here. A local
# target, other profiles, isolated trial manifests and --no-build stay unchanged.
_SDK_STAMP = ".moddedmc-sdk-pack-source-v1.json"
_SDK_LEASE = ".moddedmc-sdk-pack-source-v1.lock"
_SDK_MAX_FILES = 4096
_SDK_MAX_BYTES = 32 * 1024 * 1024


def _sdk_regular(path: Path, limit: int = _SDK_MAX_BYTES) -> bytes:
    before = path.lstat()
    if not stat.S_ISREG(before.st_mode) or before.st_size > limit:
        raise ValueError(f"invalid shared SDK source/receipt file: {path}")
    with path.open("rb") as source:
        raw = source.read(limit + 1)
    after = path.lstat()
    def identity(st):
        return st.st_dev, st.st_ino, st.st_mode, st.st_size, st.st_mtime_ns

    if identity(before) != identity(after) or len(raw) != before.st_size:
        raise ValueError(f"shared SDK source/receipt changed while reading: {path}")
    return raw


def _sdk_optional(path: Path, limit: int = _SDK_MAX_BYTES) -> bytes | None:
    try:
        return _sdk_regular(path, limit)
    except FileNotFoundError:
        return None


def _sdk_source_inputs(root: Path, package: dict, cargo_version: str, rustc_version: str,
                       env: dict[str, str]) -> tuple[str, int, str]:
    """Hash SDK source identity separately from the invocation's Cargo flag context."""
    api = root / "api"
    if api.resolve(strict=True) != api or not api.is_dir() or not (api / "src/lib.rs").is_file():
        raise ValueError("missing or linked shared SDK source")
    inputs = {}
    total = 0

    def walk_error(error):
        raise error

    for directory, dirs, files in os.walk(api, followlinks=False, onerror=walk_error):
        base = Path(directory)
        for name in dirs:
            if not stat.S_ISDIR((base / name).lstat().st_mode):
                raise ValueError("linked or special directory in shared SDK source")
        for name in files:
            path = base / name
            raw = _sdk_regular(path)
            total += len(raw)
            if len(inputs) >= _SDK_MAX_FILES or total > _SDK_MAX_BYTES:
                raise ValueError("shared SDK source closure exceeds bound")
            inputs[path.relative_to(api).as_posix()] = hashlib.sha256(raw).hexdigest()
    if not {"Cargo.toml", "src/lib.rs"} <= inputs.keys():
        raise ValueError("incomplete shared SDK source closure")

    manifest = tomllib.loads(_sdk_regular(root / "Cargo.toml").decode("utf-8"))
    ws = manifest.get("workspace", {})
    if ws.get("dependencies", {}).get("moddedmc-api") != {"path": "api"}:
        raise ValueError("changed shared SDK workspace dependency; review source guard")
    profiles = manifest.get("profile", {})
    if profiles.get("pack", {}).get("inherits") != "release":
        raise ValueError("changed shared SDK pack profile; review source guard")

    def relevant_profile(name):
        result = dict(profiles.get(name, {}))
        overrides = result.pop("package", {})
        selected = {key: value for key, value in overrides.items()
                    if key == "*" or key == "moddedmc-api"
                    or key.startswith(("moddedmc-api@", "moddedmc-api:"))}
        if selected:
            result["package"] = selected
        return result

    channel = tomllib.loads(_sdk_regular(root / "rust-toolchain.toml").decode("utf-8"))["toolchain"]["channel"]
    if not isinstance(channel, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", channel):
        raise ValueError("shared SDK guard requires the pinned numeric toolchain")
    if not cargo_version.startswith("cargo " + channel + " "):
        raise ValueError("shared SDK guard cargo differs from the pinned toolchain")
    config = {}
    config_dir = root / ".cargo"
    if config_dir.is_symlink() or (config_dir.exists() and not config_dir.is_dir()):
        raise ValueError("linked or special shared SDK project configuration")
    for name in (".cargo/config", ".cargo/config.toml"):
        raw = _sdk_optional(root / name)
        if raw is not None:
            config[name] = hashlib.sha256(raw).hexdigest()
    flags = {key: value for key, value in env.items() if key in {
        "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC", "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER", "RUSTUP_TOOLCHAIN", "CARGO_BUILD_TARGET",
        "CARGO_BUILD_RUSTFLAGS", "CARGO_BUILD_RUSTC", "RUSTC_BOOTSTRAP",
    } or key.startswith(("CARGO_PROFILE_PACK_", "CARGO_PROFILE_RELEASE_"))
        or key.startswith("CARGO_TARGET_") and key.endswith(("_RUSTFLAGS", "_LINKER"))}
    # Cargo fingerprints per-unit requested features and compiler flags.
    # A launcher adding -C link-arg=-fuse-ld alone is not a source collision.
    # Keep other compiler/target/profile inputs and project config conservative.
    rustflags = {key for key in flags if key in {
        "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS",
    } or key.startswith("CARGO_TARGET_") and key.endswith("_RUSTFLAGS")}
    source_flags = {key: value for key, value in flags.items() if key not in rustflags}
    proof = dict(files=inputs, sdk={key: package[key] for key in ("name", "version", "edition", "features")},
                 workspace_edition=ws.get("package", {}).get("edition"),
                 profiles={name: relevant_profile(name) for name in ("pack", "release")},
                 channel=channel, cargo=cargo_version, rustc=rustc_version, config=config, flags=source_flags)
    raw = json.dumps(proof, sort_keys=True, separators=(",", ":")).encode()
    context = json.dumps(dict(config=config, flags=flags), sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(raw).hexdigest(), len(inputs), hashlib.sha256(context).hexdigest()


def guard_shared_sdk_cache(root: Path, profile: str, env: dict[str, str] | None = None,
                           *, explicit: bool = False) -> dict | None:
    """Inside the existing sole app writer, invalidate only a stale shared pack SDK."""
    env = dict(os.environ if env is None else env)
    root = root.resolve(strict=True)
    selected = env.get("CARGO_TARGET_DIR")
    if not selected or profile != "pack":
        if explicit:
            raise ValueError("shared SDK guard requires explicit CARGO_TARGET_DIR and pack profile")
        return None
    raw_target = Path(selected)
    target = (root / raw_target).resolve()
    if target.is_relative_to(root):
        if explicit:
            raise ValueError("shared SDK guard requires the external shared target")
        return None
    if not raw_target.is_absolute() or raw_target != target:
        raise ValueError("shared SDK target must be an absolute canonical directory")

    def run(command):
        return subprocess.run(command, cwd=root, env=env, check=True, text=True,
                              capture_output=True, timeout=120).stdout

    metadata = run(["cargo", "metadata", "--locked", "--offline", "--no-deps",
                    "--format-version", "1"])
    if len(metadata) > 16 * 1024 * 1024:
        raise ValueError("shared SDK metadata exceeds bound")
    meta = json.loads(metadata)
    if (meta.get("workspace_root") != str(root) or meta.get("target_directory") != str(target)
            or meta.get("build_directory") != str(target)):
        raise ValueError("unproved shared SDK Cargo workspace/target/build directory")
    packages = [pkg for pkg in meta.get("packages", []) if pkg.get("name") == "moddedmc-api"]
    if (len(packages) != 1 or packages[0].get("manifest_path") != str(root / "api/Cargo.toml")
            or packages[0].get("source") is not None or packages[0].get("dependencies") != []
            or not packages[0].get("targets")
            or any("custom-build" in unit.get("kind", [])
                   or not isinstance(unit.get("src_path"), str)
                   or not Path(unit["src_path"]).is_file()
                   or not Path(unit["src_path"]).resolve().is_relative_to(root / "api")
                   for unit in packages[0]["targets"])):
        raise ValueError("unproved dependency-free shared SDK source; review source guard")
    package = packages[0]
    cargo_version = run(["cargo", "--version"]).strip()
    rustc_version = run([env.get("RUSTC", "rustc"), "-vV"]).strip()

    def identity():
        digest, count, context = _sdk_source_inputs(root, package, cargo_version, rustc_version, env)
        return dict(format=1, profile="pack", source_sha256=digest, files=count), context

    current, context = identity()
    stamp = (json.dumps(current, sort_keys=True, separators=(",", ":")) + "\n").encode()
    target.mkdir(parents=True, exist_ok=True)
    if target.resolve(strict=True) != target or not stat.S_ISDIR(target.lstat().st_mode):
        raise ValueError("shared SDK target changed before writer lease")
    marker, lease = target / _SDK_STAMP, target / _SDK_LEASE
    lock = os.open(lease, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    owned = os.fstat(lock)
    try:
        previous = _sdk_optional(marker, 4096)
        if previous is not None:
            prior = json.loads(previous)
            if (not isinstance(prior, dict) or prior.keys() != current.keys()
                    or type(prior.get("format")) is not int or prior["format"] != 1
                    or prior.get("profile") != "pack"
                    or type(prior.get("files")) is not int or prior["files"] < 1
                    or not isinstance(prior.get("source_sha256"), str)
                    or not re.fullmatch(r"[a-f0-9]{64}", prior["source_sha256"])):
                raise ValueError("invalid shared SDK source receipt")
            canonical = (json.dumps(prior, sort_keys=True, separators=(",", ":")) + "\n").encode()
            if previous != canonical:
                raise ValueError("noncanonical shared SDK source receipt")
        profile_dir = target / "pack"
        try:
            mode = profile_dir.lstat().st_mode
        except FileNotFoundError:
            mode = None
        if mode is not None and not stat.S_ISDIR(mode):
            raise ValueError("linked or special shared SDK pack directory")
        if previous == stamp:
            if identity() != (current, context) or _sdk_optional(marker, 4096) != previous:
                raise ValueError("shared SDK source/receipt changed during cache hit")
            return dict(current, cache="hit", target=str(target), build_context_sha256=context)
        cleaned = None
        if mode is not None:
            # This is the exact observed package/profile recovery, not a target clean.
            toolchain = cargo_version.split()[1]  # Verified against the pinned numeric channel.
            result = subprocess.run(["cargo", "+" + toolchain, "clean", "--profile", "pack", "-p", "moddedmc-api"],
                                    cwd=root, env=env, check=True, text=True, capture_output=True, timeout=120)
            cleaned = (result.stdout + result.stderr).strip()
        if (target.resolve(strict=True) != target or identity() != (current, context)
                or _sdk_optional(marker, 4096) != previous):
            raise ValueError("shared SDK source/receipt changed during targeted invalidation")
        fd, name = tempfile.mkstemp(prefix=marker.name + ".", dir=target)
        temporary = Path(name)
        try:
            with os.fdopen(fd, "wb") as output:
                output.write(stamp)
                output.flush()
                os.fsync(output.fileno())
            if _sdk_optional(marker, 4096) != previous:
                raise ValueError("shared SDK receipt changed before publication")
            os.replace(temporary, marker)
        finally:
            temporary.unlink(missing_ok=True)
        try:
            if _sdk_regular(marker, 4096) != stamp or identity() != (current, context):
                raise ValueError("shared SDK source/receipt changed after publication")
        except Exception:
            # Revoke only our own matching receipt, including when the source
            # read itself failed. A different or unreadable marker isn't ours.
            try:
                same = _sdk_optional(marker, 4096) == stamp
            except (OSError, ValueError):
                same = False
            if same:
                marker.unlink()
            raise
        return dict(current, cache="cleaned" if cleaned is not None else "empty",
                    target=str(target), clean_log=cleaned, build_context_sha256=context)
    finally:
        os.close(lock)
        current_lock = lease.lstat()
        if (owned.st_dev, owned.st_ino) != (current_lock.st_dev, current_lock.st_ino):
            raise ValueError("shared SDK writer lease changed")
        lease.unlink()

def profile_subdir(profile: str) -> str:
    return "debug" if profile == "dev" else profile


def collect_resource_files(crate_root: Path) -> list[tuple[Path, str]]:
    resources_root = crate_root / "resources"
    entries: list[tuple[Path, str]] = []
    for sub in ("data", "assets"):
        base = resources_root / sub
        if not base.is_dir():
            continue
        stack = [(str(base), sub)]
        while stack:
            dirpath, rel_prefix = stack.pop()
            dirs: list[tuple[str, str]] = []
            files: list[tuple[str, str]] = []
            with os.scandir(dirpath) as it:
                for entry in it:
                    name = entry.name
                    rel = f"{rel_prefix}/{name}"
                    if entry.is_dir(follow_symlinks=False):
                        dirs.append((entry.path, rel))
                    elif entry.is_file(follow_symlinks=True):
                        files.append((entry.path, rel))
            files.sort(key=lambda item: item[1])
            for full_str, rel in files:
                entries.append((Path(full_str), rel))
            dirs.sort(key=lambda item: item[1], reverse=True)
            stack.extend(dirs)
    return entries


def _fast_linker_env(base_env: dict[str, str] | None = None) -> dict[str, str] | None:
    """Bound CARGO_BUILD_JOBS to host RAM and optionally select mold/lld when MMC_PORT_FAST_LINKER=1."""
    env = dict(os.environ if base_env is None else base_env)
    if "CARGO_BUILD_JOBS" not in env:
        try:
            import port_capacity as _pc
            env["CARGO_BUILD_JOBS"] = str(_pc.cargo_jobs())
        except Exception:
            pass
    if os.name == "nt" or env.get("MMC_PORT_FAST_LINKER", "").strip().lower() not in {"1", "true", "yes"}:
        return env
    existing = env.get("RUSTFLAGS", "")
    if "-fuse-ld=" in existing:
        return env
    for linker in ("mold", "lld"):
        if shutil.which(linker):
            flag = f"-C link-arg=-fuse-ld={linker}"
            env["RUSTFLAGS"] = f"{existing} {flag}".strip()
            break
    return env


def resolve_default_profile(explicit: str | None = None) -> str:
    if explicit:
        return explicit
    env_profile = os.environ.get("MMC_PORT_CARGO_PROFILE", "").strip()
    return env_profile or "pack"


_RUSTC_VER_CACHE: dict[str, str] = {}


def _rustc_version_key() -> str:
    rustc = os.environ.get("RUSTC", "rustc")
    if rustc not in _RUSTC_VER_CACHE:
        try:
            _RUSTC_VER_CACHE[rustc] = subprocess.run(
                [rustc, "-vV"], capture_output=True, text=True, check=True, timeout=15,
            ).stdout.strip()
        except (OSError, subprocess.SubprocessError):
            _RUSTC_VER_CACHE[rustc] = "unknown"
    return _RUSTC_VER_CACHE[rustc]


def _hash_tree(root: Path, rel_dirs: tuple[str, ...], digest: "hashlib._Hash") -> None:
    for rel in rel_dirs:
        base = root / rel
        if base.is_file():
            digest.update(f"F:{rel}\0".encode("utf-8"))
            with base.open("rb") as f:
                for chunk in iter(lambda: f.read(1 << 20), b""):
                    digest.update(chunk)
            digest.update(b"\0")
        elif base.is_dir():
            files: list[Path] = []
            for dirpath, dirnames, filenames in os.walk(base, followlinks=False):
                dirnames[:] = sorted(d for d in dirnames if d != "target")
                for fn in sorted(filenames):
                    p = Path(dirpath) / fn
                    if p.is_file() and not p.is_symlink():
                        files.append(p)
            for p in files:
                rel_p = p.relative_to(root).as_posix()
                digest.update(f"F:{rel_p}\0".encode("utf-8"))
                with p.open("rb") as f:
                    for chunk in iter(lambda: f.read(1 << 20), b""):
                        digest.update(chunk)
                digest.update(b"\0")


def compute_mod_artifact_key(
    *,
    crate: str,
    root: Path,
    profile: str,
    dependencies: list[str],
    features: list[str] | None,
    deflate: bool | None,
) -> str:
    """Content-addressed cache key for an unchanged workspace .mmc across worktrees."""
    h = hashlib.sha256()
    _, entry_lib, _ = host_lib_spec()
    meta = {
        "v": 1,
        "crate": crate,
        "profile": profile,
        "dependencies": list(dependencies),
        "features": sorted(features or ()),
        "deflate": (profile == "release") if deflate is None else bool(deflate),
        "host": entry_lib,
        "rustc": _rustc_version_key(),
        "rustflags": os.environ.get("RUSTFLAGS", ""),
    }
    h.update(json.dumps(meta, sort_keys=True, separators=(",", ":")).encode("utf-8"))
    h.update(b"\0")
    _hash_tree(
        root,
        ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "api", f"mods/{crate}"),
        h,
    )
    return h.hexdigest()[:32]


def _artifact_cache_dir(explicit: Path | None = None) -> Path | None:
    # A per-crate prebuild key cannot prove Cargo's transitive path,
    # feature-unification and effective build inputs. Preserve the ordinary
    # build/SDK guard even for a previously configured cache. Until an actual
    # postbuild content receipt is qualified, never restore or write .mmc cache.
    return None


def _try_restore_cached_mmc(cache_dir: Path, crate: str, key: str, dest_dir: Path) -> Path | None:
    cached = cache_dir / f"{crate}-{key}.mmc"
    if not cached.is_file() or cached.is_symlink():
        return None
    try:
        with zipfile.ZipFile(cached, "r") as zf:
            if "mod.json" not in zf.namelist():
                return None
    except (OSError, zipfile.BadZipFile):
        return None
    dest_dir.mkdir(parents=True, exist_ok=True)
    out_path = dest_dir / f"{crate}.mmc"
    fd, tmp_name = tempfile.mkstemp(prefix=f".{crate}.", suffix=".mmc.tmp", dir=dest_dir)
    os.close(fd)
    tmp_path = Path(tmp_name)
    try:
        shutil.copyfile(cached, tmp_path)
        os.replace(tmp_path, out_path)
    finally:
        tmp_path.unlink(missing_ok=True)
    return out_path


def _store_cached_mmc(cache_dir: Path, crate: str, key: str, built_path: Path) -> None:
    try:
        cache_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        target = cache_dir / f"{crate}-{key}.mmc"
        if target.is_file():
            return
        fd, tmp_name = tempfile.mkstemp(prefix=f".{crate}.", suffix=".mmc.cache", dir=cache_dir)
        os.close(fd)
        tmp_path = Path(tmp_name)
        try:
            shutil.copyfile(built_path, tmp_path)
            os.replace(tmp_path, target)
        finally:
            tmp_path.unlink(missing_ok=True)
    except OSError:
        pass


def pack_crates(
    *,
    crates: list[str],
    root: Path = ROOT,
    out_dir: Path | None = None,
    profile: str | None = None,
    dependencies: list[str] | None = None,
    features: list[str] | None = None,
    manifest_path: Path | None = None,
    no_build: bool = False,
    deflate: bool | None = None,
    artifact_cache: Path | None = None,
    exclusive_output: bool = False,
) -> list[Path]:
    """Build all requested workspace crates in a single cargo invocation, then pack each .mmc."""
    unique: list[str] = []
    seen: set[str] = set()
    for raw in crates:
        for part in raw.split(","):
            name = part.strip()
            if name and name not in seen:
                seen.add(name)
                unique.append(name)
    if not unique:
        raise ValueError("At least one crate name is required")
    effective_profile = resolve_default_profile(profile)
    if len(unique) == 1:
        return [
            pack_crate(
                crate=unique[0],
                root=root,
                out_dir=out_dir,
                profile=effective_profile,
                dependencies=dependencies,
                features=features,
                manifest_path=manifest_path,
                no_build=no_build,
                deflate=deflate,
                artifact_cache=artifact_cache,
                exclusive_output=exclusive_output,
            )
        ]
    if manifest_path is not None:
        raise ValueError("--manifest-path cannot be combined with multiple crates")
    for crate in unique:
        crate_root = root / "mods" / crate
        if not (crate_root / "Cargo.toml").is_file():
            raise FileNotFoundError(f"Missing Cargo.toml at {crate_root}")

    cache_dir = _artifact_cache_dir(artifact_cache) if not no_build else None
    if exclusive_output and cache_dir is not None:
        raise ValueError("exclusive postbuild output refuses a prebuild cache")
    dest_dir = (out_dir if out_dir is not None else root / "target" / "mods").resolve()
    cached_outputs: dict[str, Path] = {}
    cache_keys: dict[str, str] = {}
    to_build: list[str] = []
    for crate in unique:
        if cache_dir is not None:
            deps = resolve_dependencies(crate, dependencies, root)
            key = compute_mod_artifact_key(
                crate=crate, root=root, profile=effective_profile,
                dependencies=deps, features=features, deflate=deflate,
            )
            cache_keys[crate] = key
            hit = _try_restore_cached_mmc(cache_dir, crate, key, dest_dir)
            if hit is not None:
                cached_outputs[crate] = hit
                continue
        to_build.append(crate)

    if not no_build and to_build:
        cmd = ["cargo", "build", "--profile", effective_profile]
        for crate in to_build:
            cmd.extend(["-p", crate])
        if features:
            cmd.extend(["--features", ",".join(features)])
        env = _fast_linker_env()
        receipt = guard_shared_sdk_cache(root, effective_profile, env)
        if receipt is not None:
            print(json.dumps(receipt, sort_keys=True), file=sys.stderr)
        subprocess.run(cmd, cwd=root, env=env, check=True)

    outputs: list[Path] = []
    for crate in unique:
        if crate in cached_outputs:
            outputs.append(cached_outputs[crate])
            continue
        built = pack_crate(
            crate=crate,
            root=root,
            out_dir=out_dir,
            profile=effective_profile,
            dependencies=dependencies,
            features=features,
            manifest_path=None,
            no_build=True,
            deflate=deflate,
            exclusive_output=exclusive_output,
        )
        if cache_dir is not None and crate in cache_keys:
            _store_cached_mmc(cache_dir, crate, cache_keys[crate], built)
        outputs.append(built)
    return outputs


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
    artifact_cache: Path | None = None,
    exclusive_output: bool = False,
) -> Path:
    if manifest_path is not None:
        manifest_path = manifest_path.resolve()
        crate_root = manifest_path.parent
    else:
        crate_root = root / "mods" / crate

    if not (crate_root / "Cargo.toml").is_file():
        raise FileNotFoundError(f"Missing Cargo.toml at {crate_root}")

    deps = resolve_dependencies(crate, dependencies, root)
    dest_dir = (out_dir if out_dir is not None else root / "target" / "mods").resolve()
    cache_dir = _artifact_cache_dir(artifact_cache) if (not no_build and manifest_path is None) else None
    if exclusive_output and cache_dir is not None:
        raise ValueError("exclusive postbuild output refuses a prebuild cache")
    cache_key: str | None = None
    if cache_dir is not None:
        cache_key = compute_mod_artifact_key(
            crate=crate, root=root, profile=profile,
            dependencies=deps, features=features, deflate=deflate,
        )
        hit = _try_restore_cached_mmc(cache_dir, crate, cache_key, dest_dir)
        if hit is not None:
            return hit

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
        env = _fast_linker_env()
        if manifest_path is None:
            receipt = guard_shared_sdk_cache(root, profile, env)
            if receipt is not None:
                print(json.dumps(receipt, sort_keys=True), file=sys.stderr)
        subprocess.run(cmd, cwd=root, env=env, check=True)

    target_dir = resolve_target_dir(root, manifest_path)
    _, entry_lib_name, file_pattern = host_lib_spec()
    stem = crate.replace("-", "_")
    lib_path = target_dir / profile_subdir(profile) / file_pattern.format(stem=stem)
    if not lib_path.is_file():
        raise FileNotFoundError(f"Built library not found: {lib_path}")

    version = read_crate_version(crate_root, root)
    abi = read_abi_version(root)

    metadata: dict[str, object] = {"id": crate, "version": version, "abi": abi}
    if deps:
        metadata["dependencies"] = deps
    metadata_bytes = json.dumps(metadata, separators=(",", ":")).encode("utf-8")

    dest_dir.mkdir(parents=True, exist_ok=True)
    out_path = dest_dir / f"{crate}.mmc"

    use_deflate = (profile == "release") if deflate is None else deflate
    compression = zipfile.ZIP_DEFLATED if use_deflate else zipfile.ZIP_STORED

    def populate(zf):
        zf.writestr("mod.json", metadata_bytes)
        zf.write(lib_path, entry_lib_name)
        for full, rel in collect_resource_files(crate_root):
            zf.write(full, rel)
        license_path = crate_root / "LICENSE.md"
        if license_path.is_file():
            zf.write(license_path, "LICENSE.md")

    if exclusive_output:
        # A partial exclusive package has no postbuild manifest and cannot
        # qualify; never replace an existing file, even on a volume mount.
        fd = os.open(out_path, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w+b") as complete:
            with zipfile.ZipFile(complete, "w", compression=compression) as zf:
                populate(zf)
            complete.flush()
            os.fsync(complete.fileno())
    else:
        fd, tmp_name = tempfile.mkstemp(prefix=f".{crate}.", suffix=".mmc.tmp", dir=dest_dir)
        os.close(fd)
        tmp_path = Path(tmp_name)
        try:
            with zipfile.ZipFile(tmp_path, "w", compression=compression) as zf:
                populate(zf)
            os.replace(tmp_path, out_path)
        finally:
            if tmp_path.exists():
                tmp_path.unlink(missing_ok=True)
    if cache_dir is not None and cache_key is not None:
        _store_cached_mmc(cache_dir, crate, cache_key, out_path)
    return out_path


# Explicit new postbuild custody only. Normal pack and the disabled
# per-mod prebuild cache are unchanged.
_POSTBUILD_MAX_PACKAGE = 512 << 20
_POSTBUILD_MAX_TOTAL = 2 << 30
_POSTBUILD_MANIFEST = "postbuild.json"


def postbuild_crates(raw: list[str]) -> list[str]:
    names = [part.strip() for item in raw for part in item.split(",")]
    if (not 1 <= len(names) <= 32 or len(names) != len(set(names))
            or any(not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", name) for name in names)):
        raise ValueError("postbuild kit needs distinct explicit mod crate names")
    return sorted(names)


def postbuild_source_identity(root: Path, crates: list[str], revision: str,
                              tree: str, engine: str) -> dict:
    """Prove the explicit selected clean app source; never fetch the engine."""
    from port_jar import safe_path
    from verify_runtime_receipt import check_engine_filters, engine_pin, git, object_id

    if not all(isinstance(v, str) and re.fullmatch(r"[0-9a-f]{40}", v)
               for v in (revision, tree, engine)):
        raise ValueError("postbuild requires exact source revision, tree and engine gitlink")
    root = safe_path(root.absolute(), directory=True)
    if (Path(git(root, "rev-parse", "--show-toplevel").strip()).resolve(strict=True) != root
            or object_id(root, "HEAD^{commit}") != revision
            or object_id(root, revision + "^{tree}") != tree
            or engine_pin(root, revision) != engine):
        raise ValueError("postbuild selected source identity changed")
    # Current product worktrees are intentionally sparse outside the chosen
    # crate/API/controls. The nested engine may not exist at all; its actual
    # compiled common artifact remains separately verified by the caller.
    check_engine_filters(root, label="root")
    link = git(root, "ls-files", "--stage", "-z", "--", "engine/pumpkin")
    if link != f"160000 {engine} 0\tengine/pumpkin\0":
        raise ValueError("postbuild staged engine gitlink differs")
    if git(root, "-c", "core.fsmonitor=false", "status", "--porcelain=v1",
           "--untracked-files=normal", "--ignore-submodules=all"):
        raise ValueError("postbuild selected app checkout is dirty")
    required = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml",
                "api/Cargo.toml", "api/src/abi.rs", "scripts/pack_mod.py", "scripts/mod-dependencies.json",
                *(f"mods/{crate}/Cargo.toml" for crate in crates)]
    selected = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo", "api",
                "scripts/pack_mod.py", "scripts/mod-dependencies.json", *(f"mods/{crate}" for crate in crates)]
    index = git(root, "-c", "core.fsmonitor=false", "ls-files", "-v", "--stage", "-z", "--", *selected)
    if not index.endswith("\0") or len(index) > 8 << 20:
        raise ValueError("postbuild selected tracked index unavailable")
    seen = set()
    for entry in index.split("\0")[:-1]:
        metadata, sep, name = entry.partition("\t")
        fields = metadata.split(" ")
        if (not sep or not name or name in seen or len(fields) != 4 or fields[0] != "H"
                or fields[1] not in ("100644", "100755") or not re.fullmatch(r"[0-9a-f]{40}", fields[2])
                or fields[3] != "0"):
            raise ValueError("postbuild selected index has hidden, linked or unresolved files")
        seen.add(name)
    if not set(required).issubset(seen):
        raise ValueError("postbuild selected tracked inputs missing")
    if git(root, "ls-files", "--others", "--ignored", "--exclude-standard", "-z", "--", *selected):
        raise ValueError("postbuild selected source or resources contain ignored files")
    api = object_id(root, revision + ":api")
    crate_trees = {crate: object_id(root, revision + ":mods/" + crate) for crate in crates}
    if object_id(root, "HEAD^{commit}") != revision:
        raise ValueError("postbuild source HEAD changed during inspection")
    return dict(revision=revision, tree=tree, api_tree=api, crate_trees=crate_trees,
                engine_gitlink=engine, engine_gitlink_only=True, nested_engine_verified=False)


def postbuild_destination(root: Path, kit: Path) -> Path:
    from port_jar import safe_path
    from verify_runtime_receipt import git_environment

    kit = safe_path(kit.absolute(), directory=True)
    if kit.exists() or not safe_path(kit.parent, directory=True).is_dir():
        raise ValueError("postbuild kit requires a new directory in an existing canonical parent")
    if kit.is_relative_to(root):
        check = subprocess.run(["git", "-C", str(root), "check-ignore", "-q", "--", str(kit / _POSTBUILD_MANIFEST)],
                               env=git_environment(), capture_output=True)
        if check.returncode or check.stdout or check.stderr:
            raise ValueError("postbuild kit must be ignored or outside the checkout")
    return kit


def _postbuild_package(root: Path, path: Path, crate: str) -> dict:
    from port_jar import safe_path
    from verify_runtime_receipt import package_identity, plain_artifact, unique_fields

    path = plain_artifact(safe_path(path))
    before = path.lstat()

    def identity(st):
        return st.st_dev, st.st_ino, st.st_mode, st.st_nlink, st.st_size, st.st_mtime_ns, st.st_ctime_ns

    if not 1 <= before.st_size <= _POSTBUILD_MAX_PACKAGE:
        raise ValueError("postbuild package size exceeds bound")
    expected = dict(id=crate, version=read_crate_version(root / "mods" / crate, root), abi=read_abi_version(root))
    dependencies = resolve_dependencies(crate, None, root)
    if dependencies:
        expected["dependencies"] = dependencies
    _, native, _ = host_lib_spec()
    with path.open("rb") as stream:
        if identity(os.fstat(stream.fileno())) != identity(before):
            raise ValueError("postbuild package changed before read")
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
        stream.seek(0)
        with zipfile.ZipFile(stream) as archive:
            names = archive.namelist()
            if len(names) > 65536 or len(names) != len(set(names)) or not {"mod.json", native} <= set(names):
                raise ValueError("postbuild package member set is incomplete or ambiguous")
            metadata, member = (archive.getinfo(name) for name in ("mod.json", native))
            if (not 1 <= metadata.file_size <= 65536 or not 1 <= member.file_size <= _POSTBUILD_MAX_PACKAGE
                    or any(info.is_dir() or info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                           for info in (metadata, member))):
                raise ValueError("postbuild package metadata or native library shape changed")
            actual = json.loads(archive.read(metadata), object_pairs_hook=unique_fields)
            if package_identity(actual) != package_identity(expected) or actual != expected:
                raise ValueError("postbuild package identity differs from selected crate")
            with archive.open(member) as library:
                native_digest = hashlib.file_digest(library, "sha256").hexdigest()
        if identity(os.fstat(stream.fileno())) != identity(before):
            raise ValueError("postbuild package changed during read")
    if identity(path.lstat()) != identity(before):
        raise ValueError("postbuild package changed after read")
    return dict(name=path.name, bytes=before.st_size, sha256=digest, id=crate,
                version=expected["version"], abi=expected["abi"], native_member=native,
                native_bytes=member.file_size, native_sha256=native_digest)


def _postbuild_kit_receipt(root: Path, kit: Path, crates: list[str], profile: str,
                           source: dict) -> tuple[bytes, dict]:
    from port_jar import safe_path

    kit = safe_path(kit.absolute(), directory=True)
    mods = safe_path(kit / "mods", directory=True)
    if not mods.is_dir() or not kit.is_dir():
        raise ValueError("postbuild kit directory missing")
    if postbuild_source_identity(root, crates, source["revision"], source["tree"], source["engine_gitlink"]) != source:
        raise ValueError("postbuild source changed")
    filenames = {crate + ".mmc" for crate in crates}
    if {p.name for p in mods.iterdir()} != filenames:
        raise ValueError("postbuild package set differs from fresh selected crates")
    if sum((mods / name).lstat().st_size for name in filenames) > _POSTBUILD_MAX_TOTAL:
        raise ValueError("postbuild selected package bytes exceed bound")
    rows = [_postbuild_package(root, mods / (crate + ".mmc"), crate) for crate in crates]
    if sum(row["bytes"] for row in rows) > _POSTBUILD_MAX_TOTAL:
        raise ValueError("postbuild selected package bytes exceed bound")
    if postbuild_source_identity(root, crates, source["revision"], source["tree"], source["engine_gitlink"]) != source:
        raise ValueError("postbuild source changed while pinning packages")
    receipt = dict(version=1, postbuild_only=True, prebuild_cache_hit=False, package_bytes_verified=True,
                   source=source, profile=profile,
                   mods_directory=str(mods), crates=crates, packages={row["name"]: row["sha256"] for row in rows},
                   artifacts=rows, native_gameplay="not_run", stock_gameplay="not_run", runtime_ready=False)
    return (json.dumps(receipt, sort_keys=True, separators=(",", ":")) + "\n").encode("utf-8"), receipt


def _postbuild_readback(path: Path, expected: bytes, receipt: dict) -> dict:
    from verify_runtime_receipt import plain_artifact

    path = plain_artifact(path)
    with path.open("rb") as file:
        actual = file.read(len(expected) + 1)
    if actual != expected:
        raise ValueError("postbuild manifest differs from actual selected package pins")
    return dict(receipt, manifest=str(path), manifest_bytes=len(actual),
                manifest_sha256=hashlib.sha256(actual).hexdigest())


def publish_postbuild_kit(root: Path, kit: Path, crates: list[str], profile: str,
                          source: dict, outputs: list[Path]) -> dict:
    from port_jar import safe_path

    kit = safe_path(kit.absolute(), directory=True)
    if {p.name for p in kit.iterdir()} != {"mods"}:
        raise ValueError("postbuild output is not the exclusive fresh kit directory")
    if sorted(outputs) != sorted(kit / "mods" / (crate + ".mmc") for crate in crates):
        raise ValueError("actual pack outputs differ from the exclusive postbuild kit")
    raw, receipt = _postbuild_kit_receipt(root, kit, crates, profile, source)
    manifest = kit / _POSTBUILD_MANIFEST
    if manifest.exists() or manifest.is_symlink():
        raise ValueError("postbuild manifest already exists")
    # Exclusive creation also works on private volume mounts. A partial
    # manifest is never ready: independently reconstructed exact bytes
    # must pass the full readback before this successful pack returns.
    fd = os.open(manifest, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "wb") as file:
        file.write(raw)
        file.flush()
        os.fsync(file.fileno())
    return _postbuild_readback(manifest, raw, receipt)


def verify_postbuild_kit(root: Path, kit: Path, crates: list[str], profile: str, source: dict) -> dict:
    """Independent current byte/source readback of a completed postbuild only."""
    from port_jar import safe_path

    kit = safe_path(kit.absolute(), directory=True)
    if {p.name for p in kit.iterdir()} != {"mods", _POSTBUILD_MANIFEST}:
        raise ValueError("postbuild kit is incomplete or has extra artifacts")
    raw, receipt = _postbuild_kit_receipt(root, kit, crates, profile, source)
    return _postbuild_readback(kit / _POSTBUILD_MANIFEST, raw, receipt)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "-c",
        "--crate",
        action="append",
        help="Mod crate name(s) (repeatable or comma-separated; e.g. -c refinedstorage -c create)",
    )
    mode.add_argument("--guard-shared-sdk-cache", action="store_true",
                      help="check external shared pack SDK source inside the existing sole writer; no build/pack")
    parser.add_argument("--check-test-fixture-includes", action="store_true",
                        help="with -c, check tracked test fixture includes and declared Rust/rule locks; no pack")
    parser.add_argument("-o", "--out-dir", type=Path, help="Output directory (default: target/mods)")
    parser.add_argument("--postbuild-kit", type=Path, help="new exclusive directory for actual packages and postbuild manifest")
    parser.add_argument("--postbuild-source-revision", help="exact selected app commit for --postbuild-kit")
    parser.add_argument("--postbuild-source-tree", help="exact selected app tree for --postbuild-kit")
    parser.add_argument("--postbuild-engine-gitlink", help="exact selected app engine gitlink for --postbuild-kit")
    parser.add_argument(
        "--profile",
        default=None,
        help="Cargo profile (default: MMC_PORT_CARGO_PROFILE or pack; e.g. dev-pack, dev, pack, release)",
    )
    parser.add_argument("--release", action="store_true", help="Shorthand for --profile release --deflate")
    parser.add_argument("--dependencies", action="append", help="Override runtime dependencies (comma-separated)")
    parser.add_argument("--features", action="append", help="Cargo features to enable")
    parser.add_argument("--manifest-path", type=Path, help="Optional isolated Cargo.toml path")
    parser.add_argument("--no-build", action="store_true", help="Skip cargo build and repack the existing library")
    parser.add_argument("--deflate", dest="deflate", action="store_true", default=None, help="Compress entries with Deflate")
    parser.add_argument("--store", dest="deflate", action="store_false", help="Store entries uncompressed for fastest local iteration")
    args = parser.parse_args(argv)

    profile = "release" if args.release else resolve_default_profile(args.profile)
    postbuild = (args.postbuild_kit, args.postbuild_source_revision, args.postbuild_source_tree,
                 args.postbuild_engine_gitlink)
    if any(value is not None for value in postbuild) and (
            not all(value is not None for value in postbuild) or not args.crate
            or args.out_dir is not None or args.check_test_fixture_includes or args.guard_shared_sdk_cache
            or args.manifest_path is not None or args.no_build or args.dependencies or args.features
            or args.release or args.deflate is not None or profile not in ("pack", "dev-pack")):
        parser.error("postbuild kit requires explicit normal crate pack, source revision/tree/gitlink and new directory")
    if args.check_test_fixture_includes:
        if (not args.crate or args.out_dir or args.profile is not None or args.release
                or args.dependencies or args.features or args.manifest_path or args.no_build
                or args.deflate is not None):
            parser.error("--check-test-fixture-includes only accepts explicit mod crates (-c)")
        try:
            receipt = check_test_fixture_includes(ROOT, args.crate)
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            parser.exit(2, f"test fixture preflight: {error}\n")
        print(json.dumps(receipt, sort_keys=True))
        return 0
    if args.guard_shared_sdk_cache:
        if (args.out_dir or args.release or args.dependencies or args.features
                or args.manifest_path or args.no_build or args.deflate is not None):
            parser.error("--guard-shared-sdk-cache only accepts the shared pack target and profile")
        receipt = guard_shared_sdk_cache(ROOT, profile, explicit=True)
        print(json.dumps(receipt, sort_keys=True))
        return 0
    deflate = True if args.release else args.deflate
    kit = source = None
    selected = args.crate
    if args.postbuild_kit is not None:
        if _artifact_cache_dir() is not None:
            raise ValueError("postbuild kit refuses a prebuild artifact cache")
        selected = postbuild_crates(args.crate)
        source = postbuild_source_identity(ROOT, selected, args.postbuild_source_revision,
                                           args.postbuild_source_tree, args.postbuild_engine_gitlink)
        kit = postbuild_destination(ROOT, args.postbuild_kit)
        kit.mkdir(mode=0o700, exist_ok=False)
        (kit / "mods").mkdir(mode=0o700, exist_ok=False)
    outputs = pack_crates(
        crates=selected,
        root=ROOT,
        out_dir=kit / "mods" if kit is not None else args.out_dir,
        profile=profile,
        dependencies=args.dependencies,
        features=args.features,
        manifest_path=args.manifest_path,
        no_build=args.no_build,
        deflate=deflate,
        exclusive_output=kit is not None,
    )
    if kit is not None:
        print(json.dumps(publish_postbuild_kit(ROOT, kit, selected, profile, source, outputs), sort_keys=True))
    for out in outputs:
        print(f"packed {out} ({out.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
