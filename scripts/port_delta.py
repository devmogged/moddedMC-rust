#!/usr/bin/env python3
"""Compact dirty-worktree delta packaging, remote apply, and safe receipt writeback.

Packages uncommitted edits (base commit SHA + binary git diff + untracked non-ignored
source/fixture files, strictly excluding target/, cache/, run/, and private assets) so
remote Modal/SSH workers can run builds and cohorts on an exact snapshot without uploading
large build artifacts or downloading binaries back.
"""

from __future__ import annotations

import base64
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import posixpath
import re
import stat
import subprocess
import tarfile
import tempfile
import tomllib
from typing import Any

DEFAULT_MAX_DELTA_BYTES = 16 << 20   # 16 MiB uncompressed source delta cap
DEFAULT_MAX_FILE_BYTES = 4 << 20     # 4 MiB per untracked file cap
DEFAULT_MAX_PLAN_BYTES = 2 << 20     # 2 MiB per staged reviewed cohort/manifest JSON
DEFAULT_MAX_RECEIPT_BYTES = 8 << 20  # 8 MiB total receipts returned
DEFAULT_MAX_LOG_TAIL_BYTES = 256 << 10
_RECEIPT_WINDOWS = os.name == "nt"

_EXCLUDED_DIR_PREFIXES = (
    "target/", "engine/target/", "cache/", "run/", ".wt/", ".git/", "node_modules/",
    "__pycache__/", ".venv/", "venv/",
)
_EXCLUDED_NAME_RE = re.compile(
    r"(?:^|/)(?:\.env(?:\.[^/]*)?|.*(?:secret|token|credential|password|apikey|private_key).*|"
    r".*\.(?:jar|mmc|part|pem|key|p12|pfx|jks|exe|dll|so|dylib|rlib|rmeta|o|a|class|zip|tar|gz|tgz|7z|rar|png|jpg|ogg|wav))$",
    re.IGNORECASE,
)
_ALLOWED_RECEIPT_PREFIXES = ("run/importer-cohorts/", "run/native-batches/")
_RECEIPT_JSON_NAMES = frozenset({
    "result.json", "plan.json", "admitted.json", "state.json", "process.json",
    "native.json", "report.json", "warm-origin.json", "companion-build.json",
})


def _is_excluded_untracked(rel_posix: str) -> bool:
    norm = rel_posix.replace("\\", "/")
    while norm.startswith("./"):
        norm = norm[2:]
    if not norm or norm.startswith("/") or ".." in norm.split("/"):
        return True
    if any(norm.startswith(prefix) for prefix in _EXCLUDED_DIR_PREFIXES):
        return True
    if _EXCLUDED_NAME_RE.search(norm):
        return True
    return False


def _validate_rel_path(rel_posix: str) -> Path:
    norm = rel_posix.replace("\\", "/")
    if not norm or norm.startswith("/") or ":" in norm:
        raise ValueError(f"unsafe relative path: {rel_posix}")
    parts = norm.split("/")
    if any(p in ("", ".", "..") for p in parts):
        raise ValueError(f"path traversal rejected: {rel_posix}")
    return Path(*parts)


def _git(root: Path, *args: str, input_bytes: bytes | None = None, timeout: float = 60.0) -> subprocess.CompletedProcess[bytes]:
    env = dict(os.environ, LC_ALL="C", LANG="C")
    return subprocess.run(
        ["git", "--no-optional-locks", *args],
        cwd=str(root),
        input=input_bytes,
        env=env,
        capture_output=True,
        check=False,
        timeout=timeout,
    )


def _public_git(root: Path, *args: str, input_bytes: bytes | None = None,
                timeout: float = 60.0) -> subprocess.CompletedProcess[bytes]:
    # Only original public tree membership authorizes these blob bytes. A
    # replacement tree can retain the public OID while changing its entries.
    # Keep the ordinary private delta reader unchanged.
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
    env.update(LC_ALL="C", LANG="C", GIT_CONFIG_NOSYSTEM="1",
               GIT_CONFIG_GLOBAL=os.devnull, GIT_NO_REPLACE_OBJECTS="1",
               GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0",
               GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL="")
    return subprocess.run(
        ["git", "--no-optional-locks", "--no-replace-objects", *args],
        cwd=str(root),
        input=input_bytes,
        env=env,
        capture_output=True,
        check=False,
        timeout=timeout,
    )


def _public_checkout_root(checkout_root: Path) -> Path:
    root = Path(checkout_root).resolve(strict=True)
    top = _public_git(root, "rev-parse", "--show-toplevel")
    if (top.returncode or not top.stdout.strip()
            or Path(top.stdout.decode("utf-8").rstrip("\r\n")).resolve(strict=True) != root):
        raise ValueError("public Git checkout does not match the selected root")
    return root


def _public_rows_sha(rows: list[dict[str, Any]]) -> str:
    return hashlib.sha256(json.dumps(rows, separators=(",", ":"), ensure_ascii=True).encode()).hexdigest()


def cofit_git_row_digests(rows: list[dict[str, Any]]) -> dict[str, Any]:
    """Encode explicit mod Git-row pins in named legacy cofit digest domains.

    These are row encodings only: neither selection, Git membership nor any
    actual blob body is verified here. Callers compare expected rows to a
    separate inventory of independently verified actual content OIDs/sizes.
    """
    if not isinstance(rows, list) or not 1 <= len(rows) <= 8192:
        raise ValueError("cofit inventory requires 1..8192 explicit mod Git rows")
    if not isinstance(rows[0], dict):
        raise ValueError("invalid cofit Git row")
    common = {"path", "mode", "bytes"}
    # The normal public source rows use git_blob; older crate inventories use
    # blob. Accept either one complete schema, never mixed or duplicate aliases.
    oid_key = "git_blob" if set(rows[0]) == common | {"git_blob"} else "blob"
    seen, pins, canonical, total = set(), {}, [], 0
    for row in rows:
        if not isinstance(row, dict) or set(row) != common | {oid_key}:
            raise ValueError("invalid or mixed cofit Git row schema")
        path, mode, oid, size = (row[key] for key in ("path", "mode", oid_key, "bytes"))
        if (not isinstance(path, str) or len(path) > 512
                or not re.fullmatch(r"mods/[a-z0-9_.-]+/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", path)
                or any(part.startswith(".") for part in path.split("/"))
                or path.lower() in seen or mode != "100644"
                or not isinstance(oid, str) or not re.fullmatch(r"[0-9a-f]{40}", oid)
                or type(size) is not int or not 0 <= size <= DEFAULT_MAX_FILE_BYTES):
            raise ValueError("unsafe, duplicate or oversized cofit Git row")
        if pins.setdefault(oid, size) != size:
            raise ValueError("conflicting cofit Git blob size")
        seen.add(path.lower())
        total += size
        if total > DEFAULT_MAX_DELTA_BYTES:
            raise ValueError("cofit inventory exceeds bounded selected blob bytes")
        canonical.append(dict(path=path, mode=mode, blob=oid, bytes=size))
    canonical.sort(key=lambda row: row["path"])

    return dict(rows=len(canonical), blob_bytes=total, input_oid_field=oid_key,
                git_membership_verified=False, content_verified=False, digests=_cofit_git_domains(canonical))


def _cofit_pin(raw: bytes) -> dict[str, Any]:
    return dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest())


def _cofit_git_domains(canonical: list[dict[str, Any]]) -> dict[str, Any]:
    # Keep historical formats explicit; the order, literal "blob", size,
    # tabs/LF and JSON field names/order are intentionally different.
    metadata_tsv = "".join(
        f'{r["mode"]}\tblob\t{r["blob"]}\t{r["bytes"]}\t{r["path"]}\n'
        for r in canonical).encode("ascii")
    content_tsv = "".join(
        f'{r["path"]}\t{r["mode"]}\t{r["blob"]}\t{r["bytes"]}\n'
        for r in canonical).encode("ascii")
    thin = [{k: r[k] for k in ("path", "mode", "blob")} for r in canonical]
    return {
        "git_tree_metadata_tsv": _cofit_pin(metadata_tsv),
        "git_content_oid_size_tsv": _cofit_pin(content_tsv),
        "crate_path_mode_blob_json": _cofit_pin(json.dumps(thin, separators=(",", ":"), ensure_ascii=True).encode("ascii")),
        "crate_path_mode_blob_size_json": _cofit_pin(json.dumps(canonical, separators=(",", ":"), ensure_ascii=True).encode("ascii")),
    }

_PUBLIC_ROOT_FILES = frozenset(("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml", "LICENSE"))
_PUBLIC_MEMBER = re.compile(r"(?:api|host|agent|packer|recompiler/fabric-host|(?:mods|shared)/[a-z0-9_.-]+)")
_PUBLIC_INCLUDE = re.compile(r"\b(include|include_str|include_bytes)\b")
_PUBLIC_SHARED_SOURCE = re.compile(r"shared/[a-z0-9_.-]+\.rs")
_PUBLIC_INCLUDE_ALIAS = re.compile(r"as\b")
_PUBLIC_CFG_ATTRIBUTE = re.compile(r"cfg_attr\b")
_PUBLIC_PATH_NAME = re.compile(r"path\b")
_PUBLIC_RAW_PREFIX = re.compile(r'(?:br|r)(\#{0,32})"')
_PUBLIC_LONG_RAW_PREFIX = re.compile(r'(?:br|r)\#{33,}"')
_PUBLIC_ATTR_RAW_PREFIX = re.compile(r'(?:br|r)#+?"')
_PUBLIC_CHAR = re.compile(r"'(?:[^'\\\n]|\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.))'")
_PUBLIC_LITERAL = r'"[A-Za-z0-9_./-]+"'
_PUBLIC_LITERAL_INCLUDE = re.compile(rf"\s*\(\s*({_PUBLIC_LITERAL})\s*,?\s*\)")
_PUBLIC_CONCAT_INCLUDE = re.compile(
    rf'\s*\(\s*concat\s*!\s*\(\s*(?:(env\s*!\s*\(\s*"CARGO_MANIFEST_DIR"\s*\))\s*,\s*)?'
    rf'({_PUBLIC_LITERAL}(?:\s*,\s*{_PUBLIC_LITERAL})*)\s*,?\s*\)\s*,?\s*\)'
)
_PUBLIC_MODULE_PATH = re.compile(
    rf"\s*=\s*({_PUBLIC_LITERAL})\s*\]\s*(?:pub(?:\((?:crate|super|self)\))?\s+)?mod\s+[A-Za-z_]\w*\s*;"
)


def _public_compile_data_path(path: str, package: str) -> bool:
    if (not isinstance(path, str)
            or not re.fullmatch(r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", path)
            or any(part.startswith(".") for part in path.split("/"))):
        return False
    return (path.endswith(".json") and path.startswith((
        f"mods/{package}/src/", f"mods/{package}/resources/data/",
        f"mods/{package}/resources/assets/", "tests/fixtures/"))
        or path.endswith(".nbt") and path.startswith(f"mods/{package}/src/"))


def public_check_git_tree(checkout_root: Path, head: str) -> str:
    if not isinstance(head, str) or not re.fullmatch(r"[0-9a-f]{40}", head):
        raise ValueError("public manifest requires an exact Git commit")
    root = _public_checkout_root(checkout_root)
    actual = _public_git(root, "rev-parse", "--verify", f"{head}^{{commit}}")
    tree = _public_git(root, "rev-parse", "--verify", f"{head}^{{tree}}")
    value = tree.stdout.strip().decode("ascii")
    if (actual.returncode or actual.stdout.strip().decode("ascii") != head
            or tree.returncode or not re.fullmatch(r"[0-9a-f]{40}", value)):
        raise ValueError("public manifest Git commit/tree unavailable")
    return value


def _public_tree_entries(root: Path, treeish: str, paths: list[str] | None = None,
                         *, subtree: str = "", recursive: bool = False,
                         include_sizes: bool = True) -> dict[str, tuple]:
    args = ["--literal-pathspecs", "ls-tree", "-z"]
    if include_sizes:
        args.append("-l")
    if recursive:
        args.append("-r")
    args.append(treeish)
    if paths is not None:
        if not paths:
            return {}
        args.extend(["--", *paths])
    result = _public_git(root, *args)
    if result.returncode or len(result.stdout) > 4 << 20:
        raise ValueError("public manifest Git tree metadata unavailable or oversized")
    entries = {}
    for line in result.stdout.split(b"\0"):
        if not line:
            continue
        meta, path = line.split(b"\t", 1)
        fields = meta.decode("ascii").split()
        if include_sizes:
            mode, kind, oid, size = fields
            size = int(size) if size != "-" else None
        else:
            mode, kind, oid = fields
            size = None
        name = subtree + path.decode("ascii")
        if name in entries:
            raise ValueError("duplicate public Git tree path")
        entries[name] = (mode, kind, oid, size)
    if len(entries) > 8192:
        raise ValueError("public manifest Git tree metadata exceeds entry limit")
    return entries


def _public_manifest_row(entries: dict[str, tuple], path: str) -> dict[str, Any]:
    if path not in entries:
        raise ValueError(f"missing public manifest input: {path}")
    mode, kind, oid, size = entries[path]
    if (mode != "100644" or kind != "blob" or type(size) is not int
            or not 0 <= size <= DEFAULT_MAX_FILE_BYTES
            or not re.fullmatch(r"[0-9a-f]{40}", oid)
            or not re.fullmatch(r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", path)
            or any(p.startswith(".") for p in path.split("/")) and path != ".cargo/config.toml"):
        raise ValueError(f"unsafe public manifest Git blob: {path}")
    return {"path": path, "mode": mode, "git_blob": oid, "bytes": size}


def _public_blob_bodies(root: Path, rows: list[dict[str, Any]]):
    source = _public_git(root, "cat-file", "--batch", input_bytes="".join(
        r["git_blob"] + "\n" for r in rows).encode("ascii"))
    if source.returncode:
        raise ValueError("cannot read exact public Git blobs")
    offset = 0
    for r in rows:
        header_end = source.stdout.find(b"\n", offset)
        header = f'{r["git_blob"]} blob {r["bytes"]}'.encode("ascii")
        if header_end < 0 or source.stdout[offset:header_end] != header:
            raise ValueError("public Git blob header mismatch")
        start = header_end + 1
        body = source.stdout[start:start + r["bytes"]]
        offset = start + r["bytes"] + 1
        if (len(body) != r["bytes"] or source.stdout[offset - 1:offset] != b"\n"
                or hashlib.sha1(f'blob {len(body)}\0'.encode() + body).hexdigest() != r["git_blob"]):
            raise ValueError("public Git blob bytes mismatch")
        yield r, body
    if offset != len(source.stdout):
        raise ValueError("unexpected public Git blob output")


def _public_relative(base: str, value: str) -> str:
    if (not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", value)
            or any(piece in {"", "."} for piece in value.split("/"))):
        raise ValueError("unsupported relative public source path")
    path = posixpath.normpath(posixpath.join(base, value))
    if path in {"", ".", ".."} or path.startswith("../") or path.startswith("/"):
        raise ValueError("public source path escapes repository")
    return path


def _public_members(root: Path, head: str, cargo: dict[str, Any]) -> list[str]:
    workspace = cargo.get("workspace", {})
    members = workspace.get("members")
    if ("package" in cargo or "patch" in cargo or "replace" in cargo
            or not isinstance(members, list) or not members or len(members) > 64):
        raise ValueError("unsupported public Cargo workspace")
    excluded = workspace.get("exclude", [])
    if not isinstance(excluded, list) or any(
            not isinstance(x, str) or re.fullmatch(r"[A-Za-z0-9_-]+(?:/[A-Za-z0-9_-]+)*", x) is None
            for x in excluded):
        raise ValueError("unsupported public workspace exclusion")
    roots = []
    for member in members:
        if member == "mods/*":
            children = _public_tree_entries(root, f"{head}:mods", subtree="mods/")
            if any(kind != "tree" for _, kind, _, _ in children.values()):
                raise ValueError("unsupported entry in public mods workspace")
            roots.extend(children)
        elif isinstance(member, str) and _PUBLIC_MEMBER.fullmatch(member):
            roots.append(member)
        else:
            raise ValueError("unsupported public workspace member")
    roots = [member for member in roots if member not in excluded]
    if (not roots or len(roots) > 128 or len(set(roots)) != len(roots)
            or any(not _PUBLIC_MEMBER.fullmatch(member) for member in roots)):
        raise ValueError("ambiguous or oversized public workspace members")
    return sorted(roots)


def _public_dependency_roots(manifests: dict[str, dict[str, Any]], workspace: dict[str, Any],
                             selected: str) -> set[str]:
    roots = set()
    pending = [selected]
    shared = workspace.get("dependencies", {})
    while pending:
        member = pending.pop()
        if member in roots:
            continue
        roots.add(member)
        manifest = manifests[member]
        tables = [(manifest, False)]
        tables.extend((target, True) for target in manifest.get("target", {}).values())
        for table, conditional in tables:
            if any(kind in table for kind in ("build_dependencies", "dev_dependencies")):
                raise ValueError("review deprecated public Cargo dependency table spelling")
            for kind in ("dependencies", "build-dependencies", "dev-dependencies"):
                if kind == "dev-dependencies" and member != selected:
                    continue
                for name, spec in table.get(kind, {}).items():
                    if isinstance(spec, str):
                        continue
                    if not isinstance(spec, dict):
                        raise ValueError("unsupported public Cargo dependency")
                    base = member
                    optional = spec.get("optional", False)
                    if spec.get("workspace") is True:
                        if "path" in spec or name not in shared:
                            raise ValueError("unresolved inherited public Cargo dependency")
                        spec, base = shared[name], ""
                        if isinstance(spec, str):
                            continue
                    if not isinstance(spec, dict) or any(key in spec for key in ("git", "registry", "registry-index")):
                        raise ValueError("unsupported non-registry public Cargo dependency")
                    if "path" not in spec:
                        continue
                    if optional or spec.get("optional") or conditional:
                        raise ValueError("review conditional local Cargo dependency")
                    dependency = _public_relative(base, spec["path"])
                    if (dependency not in manifests
                            or manifests[dependency]["package"]["name"] != spec.get("package", name)):
                        raise ValueError("unresolved local public Cargo dependency")
                    pending.append(dependency)
    return roots


def _public_declared_license(member: str, manifest: dict[str, Any],
                             workspace: dict[str, Any]) -> str | None:
    package = manifest["package"]
    if "license_file" in package:
        raise ValueError("review deprecated public Cargo license file spelling")
    value = package.get("license-file")
    base = member
    if value is None:
        return None
    if value == {"workspace": True}:
        value = workspace.get("package", {}).get("license-file")
        base = ""
    if not isinstance(value, str):
        raise ValueError("unresolved public Cargo license-file")
    path = _public_relative(base, value)
    if path != "LICENSE" and path not in {f"{member}/{name}" for name in ("LICENSE", "LICENSE.md", "NOTICE.md")}:
        raise ValueError("review unsupported public Cargo license-file")
    return path


def _public_explicit_targets(member: str, manifest: dict[str, Any]) -> set[str]:
    result = set()
    lib = manifest.get("lib")
    if lib is not None:
        result.add(_public_relative(member, lib.get("path", "src/lib.rs")))
    for kind in ("bin", "example", "test", "bench"):
        for entry in manifest.get(kind, []):
            if "path" not in entry:
                raise ValueError("review implicit custom public Cargo target")
            result.add(_public_relative(member, entry["path"]))
    if any(not path.startswith(member + "/") or not path.endswith(".rs") for path in result):
        raise ValueError("public Cargo target outside its Rust member")
    return result


def _public_rust_trivia(source: str, at: int) -> tuple[int, bool]:
    """Only whitespace/comment trivia between known source tokens; not a Rust parser."""
    comment = False
    while at < len(source):
        if source[at].isspace():
            at += 1
        elif source.startswith("//", at):
            comment = True
            end = source.find("\n", at + 2)
            at = len(source) if end < 0 else end + 1
        elif source.startswith("/*", at):
            comment = True
            at, depth = at + 2, 1
            while at < len(source) and depth:
                if source.startswith("/*", at):
                    at, depth = at + 2, depth + 1
                elif source.startswith("*/", at):
                    at, depth = at + 2, depth - 1
                else:
                    at += 1
                if depth > 32:
                    raise ValueError("review oversized public Rust comment trivia")
            if depth:
                raise ValueError("review incomplete public Rust comment trivia")
        else:
            break
    return at, comment


def _public_top_level(source: str, end: int) -> bool:
    """Conservative brace balance before a direct module attribute."""
    at, depth = 0, 0
    while at < end:
        if source.startswith(("//", "/*"), at):
            at, _ = _public_rust_trivia(source, at)
            continue
        if source[at] in {"r", "b"}:
            raw = _PUBLIC_RAW_PREFIX.match(source, at, end)
            if raw:
                closing = '"' + raw[1]
                position = source.find(closing, raw.end(), end)
                if position < 0:
                    return False
                at = position + len(closing)
                continue
            if _PUBLIC_LONG_RAW_PREFIX.match(source, at, end):
                return False
        if source[at] == '"':
            at += 1
            while at < end and source[at] != '"':
                at += 2 if source[at] == "\\" else 1
            if at >= end:
                return False
        elif source[at] == "'":
            char = _PUBLIC_CHAR.match(source, at, end)
            if char:
                at = char.end()
                continue
        elif source[at] == "{":
            depth += 1
        elif source[at] == "}":
            depth -= 1
            if depth < 0:
                return False
        at += 1
    return depth == 0 and at == end


def _public_attribute_end(source: str, start: int) -> int:
    """Bound the existing conditional attribute only to refuse alternate paths."""
    at, depth, stop = start, 1, min(len(source), start + 8192)
    while at < stop:
        if source.startswith(("//", "/*"), at):
            at, _ = _public_rust_trivia(source, at)
            continue
        if _PUBLIC_ATTR_RAW_PREFIX.match(source, at, stop):
            raise ValueError("review raw-string public attribute syntax")
        if source[at] == '"':
            at += 1
            while at < stop and source[at] != '"':
                at += 2 if source[at] == "\\" else 1
            if at >= stop:
                break
        elif source[at] == "[":
            depth += 1
        elif source[at] == "]":
            depth -= 1
            if depth == 0:
                return at
        if depth > 32:
            break
        at += 1
    raise ValueError("review incomplete or oversized public attribute")


def _public_source_references(path: str, member: str, body: bytes) -> tuple[set[str], set[str]]:
    source = body.decode("utf-8")
    includes = set()
    for macro in _PUBLIC_INCLUDE.finditer(source):
        bang, comment = _public_rust_trivia(source, macro.end())
        if _PUBLIC_INCLUDE_ALIAS.match(source, bang):
            raise ValueError(f"review unsupported public compile include alias in {path}")
        if source[bang:bang + 1] != "!":
            continue
        if comment:
            raise ValueError(f"review unsupported public compile include trivia in {path}")
        if literal := _PUBLIC_LITERAL_INCLUDE.match(source, bang + 1):
            base, value = posixpath.dirname(path), literal[1][1:-1]
        elif concat := _PUBLIC_CONCAT_INCLUDE.match(source, bang + 1):
            base = member if concat[1] else posixpath.dirname(path)
            value = "".join(part[1:-1] for part in re.findall(_PUBLIC_LITERAL, concat[2]))
            if concat[1]:
                if not value.startswith("/") or value.startswith("//"):
                    raise ValueError(f"review public manifest include path in {path}")
                value = value[1:]
        else:
            raise ValueError(f"review unsupported public compile include in {path}")
        includes.add(_public_relative(base, value))
    return includes, _public_module_paths(path, source)


def _public_module_paths(path: str, source: str) -> set[str]:
    modules = set()
    for mark in re.finditer("#", source):
        bracket, first_comment = _public_rust_trivia(source, mark.end())
        if source[bracket:bracket + 1] != "[":
            continue
        name, second_comment = _public_rust_trivia(source, bracket + 1)
        if _PUBLIC_CFG_ATTRIBUTE.match(source, name):
            # Do not infer conditional alternate module paths.
            end = _public_attribute_end(source, name)
            if re.search(r"\bpath\b", source[name:end]):
                raise ValueError(f"review unsupported conditional public module path in {path}")
        if not _PUBLIC_PATH_NAME.match(source, name):
            continue
        literal_path = _PUBLIC_MODULE_PATH.match(source, name + 4)
        if (first_comment or second_comment or literal_path is None
                or mark.start() != source.rfind("\n", 0, mark.start()) + 1
                or len(modules) >= 64 or not _public_top_level(source, mark.start())):
            raise ValueError(f"review unsupported public module path in {path}")
        referenced = _public_relative(posixpath.dirname(path), literal_path[1][1:-1])
        if not referenced.endswith(".rs"):
            raise ValueError(f"review non-Rust public module path in {path}")
        modules.add(referenced)
    return modules


def _public_standalone_module_declarations(text: str, declared: set[str]) -> None:
    explicit_count = len(list(re.finditer(
        r'(?m)^\#\[\s*path\b', text)))
    implicit_count = 0
    identifier = re.compile(r"[A-Za-z_]\w*")
    for token in re.finditer(r"\bmod\b", text):
        start, _ = _public_rust_trivia(text, token.end())
        if name := identifier.match(text, start):
            end, _ = _public_rust_trivia(text, name.end())
            implicit_count += text[end:end + 1] == ";"
    if implicit_count > explicit_count or explicit_count != len(declared):
        raise ValueError("review implicit or ambiguous shared public module declaration")


# Receipt domains for the current portable public product source cofits.
# Ordinary strict source authorization, whole-content and package admission
# are separate; no new public payload path allowlist is created.
_COFIT_PRODUCT_LEDGER = "docs/MECHANICS.md"
_COFIT_CONTROL_ROOTS = frozenset((
    ".agents/skills/moddedmc-port-importer/SKILL.md", ".cargo/config.toml",
    ".gitattributes", ".gitignore", ".gitmodules", "AGENTS.md", "Cargo.lock",
    "Cargo.toml", "README.md", "docs/CLIENT-HARNESS.md", "docs/MECHANICS.md",
    "docs/PORT-IMPORT.md", "rust-toolchain.toml",
))
_COFIT_PATH = re.compile(r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*")
_COFIT_SCRIPT = re.compile(r"scripts/(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.[A-Za-z0-9]+")
_COFIT_SCRIPT_SUFFIXES = {".py", ".ps1", ".sh", ".json", ".toml", ".md", ".yml", ".yaml", ".txt"}


def _cofit_selected_script(path):
    if not _COFIT_SCRIPT.fullmatch(path):
        return False
    name = posixpath.basename(path)
    suffix = posixpath.splitext(name)[1].lower()
    # The existing bounded production control custody excludes test modules.
    return suffix in _COFIT_SCRIPT_SUFFIXES and not (suffix == ".py" and name.startswith("test_"))


def _cofit_git_text_path(path: str) -> bool:
    parts = path.split("/")
    return (len(parts) >= 2 and parts[-1] in {".gitignore", ".gitattributes"}
            and all(part and not part.startswith(".") for part in parts[:-1])
            and not path.startswith("scripts/") and path not in _COFIT_CONTROL_ROOTS
            and len(path) <= 512 and _COFIT_PATH.fullmatch(path) is not None)


def _cofit_git_text_controls(root, head, raw):
    # Explicitly reviewed nested Git text control metadata is separate from
    # old C custody. Admit neither arbitrary dot paths nor a body read.
    if not isinstance(raw, list) or not 1 <= len(raw) <= 64:
        raise ValueError("cofit requires explicit nested Git text control rows")
    seen, rows = set(), []
    for row in raw:
        if not isinstance(row, dict) or set(row) != {"path", "mode", "oid"}:
            raise ValueError("invalid nested Git text control row")
        path, mode, oid = (row[k] for k in ("path", "mode", "oid"))
        if (not isinstance(path, str) or not _cofit_git_text_path(path)
                or path.lower() in seen or mode != "100644"
                or not isinstance(oid, str) or not re.fullmatch(r"[0-9a-f]{40}", oid)):
            raise ValueError("unsafe or duplicate nested Git text control row")
        seen.add(path.lower())
        rows.append(dict(path=path, mode=mode, oid=oid))
    rows.sort(key=lambda row: row["path"])
    expected = {row["path"]: (row["mode"], "blob", row["oid"], None) for row in rows}
    if _public_tree_entries(root, head, list(expected), include_sizes=False) != expected:
        raise ValueError("cofit nested Git text controls disagree with exact donor Git metadata")
    return rows


def _cofit_union_rows(raw: list[dict[str, Any]], *, git_text_paths=frozenset()) -> list[dict[str, str]]:
    if not isinstance(raw, list) or not 1 <= len(raw) <= 8192:
        raise ValueError("cofit selected union requires 1..8192 explicit rows")
    rows, seen = [], set()
    for row in raw:
        if not isinstance(row, dict) or set(row) != {"path", "mode", "oid"}:
            raise ValueError("invalid cofit selected union path/mode/OID row")
        path, mode, oid = (row[key] for key in ("path", "mode", "oid"))
        if (not isinstance(path, str) or len(path) > 512 or not _COFIT_PATH.fullmatch(path)
                or any(part in (".", "..") for part in path.split("/"))
                or (any(part.startswith(".") for part in path.split("/")) and path not in _COFIT_CONTROL_ROOTS
                    and (path not in git_text_paths or not _cofit_git_text_path(path) or mode != "100644"))
                or path.lower() in seen or mode not in ("100644", "100755")
                or not isinstance(oid, str) or not re.fullmatch(r"[0-9a-f]{40}", oid)):
            raise ValueError("unsafe, duplicate or case-aliased cofit selected union row")
        seen.add(path.lower())
        rows.append(dict(path=path, mode=mode, oid=oid))
    return sorted(rows, key=lambda row: row["path"])


def _cofit_union_domain(rows: list[dict[str, str]]) -> dict[str, Any]:
    # This is deliberately not the older crate JSON with a "blob" field.
    raw = json.dumps(rows, separators=(",", ":"), ensure_ascii=True).encode("ascii")
    return dict(rows=len(rows), path_mode_oid_json=_cofit_pin(raw))


def _cofit_control_domains(rows: list[dict[str, Any]]) -> dict[str, Any]:
    scripts = [row for row in rows if row["path"].startswith("scripts/")]
    non_scripts = [row for row in rows if not row["path"].startswith("scripts/")]
    if not scripts or {row["path"] for row in non_scripts} != _COFIT_CONTROL_ROOTS:
        raise ValueError("cofit control custody must contain its exact nonscript and script domains")

    def describe(selected):
        return dict(rows=len(selected), blob_bytes=sum(row["bytes"] for row in selected),
                    **{"digests": _cofit_git_domains(selected)})

    return dict(control_full=describe(rows), control_scripts=describe(scripts),
                control_non_scripts=describe(non_scripts))


def _cofit_control_metadata(root, custody, union, *, ledger=None):
    if (not isinstance(custody, dict) or set(custody) != {"head", "tree", "rows"}
            or not all(isinstance(custody[key], str) and re.fullmatch(r"[0-9a-f]{40}", custody[key])
                       for key in ("head", "tree"))
            or not isinstance(custody["rows"], list) or not 1 <= len(custody["rows"]) <= 1024):
        raise ValueError("cofit scope requires exact separate control custody")
    if public_check_git_tree(root, custody["head"]) != custody["tree"]:
        raise ValueError("cofit control custody Git tree changed")
    pins, total, previous, rows = {}, 0, "", []
    for raw in custody["rows"]:
        if not isinstance(raw, list) or len(raw) != 4:
            raise ValueError("invalid cofit control custody row")
        path, oid, size, digest = raw
        if (not isinstance(path, str) or path <= previous
                or path not in _COFIT_CONTROL_ROOTS and not _cofit_selected_script(path)
                or path not in _COFIT_CONTROL_ROOTS and any(part.startswith(".") for part in path.split("/"))
                or path not in union or not isinstance(oid, str)
                or (ledger is None or path != _COFIT_PRODUCT_LEDGER) and union[path]["oid"] != oid
                or not re.fullmatch(r"[0-9a-f]{40}", oid)
                or type(size) is not int or not 0 <= size <= DEFAULT_MAX_FILE_BYTES
                or not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest)):
            raise ValueError("unsafe or changed selected cofit control custody row")
        if pins.setdefault(oid, (size, digest)) != (size, digest):
            raise ValueError("conflicting cofit control blob custody")
        total += size
        if total > DEFAULT_MAX_DELTA_BYTES:
            raise ValueError("cofit control custody exceeds bounded bytes")
        previous = path
        # A separately reviewed changed product ledger stays a regular
        # non-executable file; its new OID is not part of old C custody.
        mode = "100644" if ledger is not None and path == _COFIT_PRODUCT_LEDGER else union[path]["mode"]
        rows.append(dict(path=path, mode=mode, blob=oid, bytes=size))
    # The already-verified custody provides the body SHA. Bind its metadata
    # to the exact current control tree's ordinary script selection and the
    # explicitly reviewed nonscript roots, without reading any new bodies.
    # ls-tree -l requests blob sizes even for excluded test code. A
    # partial checkout need not have those objects. Survey tree paths
    # without sizes, then size only the exact selected custody rows.
    script_tree = _public_tree_entries(root, custody["head"], ["scripts"], recursive=True, include_sizes=False)
    required = {path for path in script_tree if _cofit_selected_script(path)} | _COFIT_CONTROL_ROOTS
    actual = {row["path"]: (row["mode"], "blob", row["blob"], row["bytes"]) for row in rows}
    _cofit_paths_match("control custody", required, actual)
    selected = {path for path in union if path.startswith("scripts/") or path in _COFIT_CONTROL_ROOTS}
    _cofit_paths_match("selected control", actual, selected)
    if _cofit_sized_entries(root, custody["head"], sorted(required)) != actual:
        raise ValueError("cofit control custody metadata does not match its exact local tree")
    return rows


def _cofit_paths_match(label, required, selected):
    missing, extra = sorted(set(required) - set(selected)), sorted(set(selected) - set(required))
    if missing or extra:
        raise ValueError(f"cofit {label} paths disagree: missing={missing[:6]} ({len(missing)}), "
                         f"unexpected={extra[:6]} ({len(extra)})")


def _cofit_sized_entries(root, head, selected):
    entries = {}
    try:
        for first in range(0, len(selected), 64):
            entries.update(_public_tree_entries(root, head, selected[first:first + 64]))
    except ValueError as exc:
        raise ValueError("cofit selected local Git object metadata unavailable") from exc
    return entries


def _cofit_selected_product_ledger(root, head, union, raw):
    if (not isinstance(raw, dict) or set(raw) != {"path", "mode", "oid", "bytes", "sha256"}
            or raw["path"] != _COFIT_PRODUCT_LEDGER or raw["mode"] != "100644"
            or not isinstance(raw["oid"], str) or not re.fullmatch(r"[0-9a-f]{40}", raw["oid"])
            or type(raw["bytes"]) is not int or not 0 <= raw["bytes"] <= DEFAULT_MAX_FILE_BYTES
            or not isinstance(raw["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", raw["sha256"])):
        raise ValueError("cofit selected product ledger requires the exact reviewed regular mechanics path")
    path = _COFIT_PRODUCT_LEDGER
    if union.get(path) != dict(path=path, mode=raw["mode"], oid=raw["oid"]):
        raise ValueError("cofit selected product ledger disagrees with selected union")
    row = _public_manifest_row(_cofit_sized_entries(root, head, [path]), path)
    if (row["mode"], row["git_blob"], row["bytes"]) != (raw["mode"], raw["oid"], raw["bytes"]):
        raise ValueError("cofit selected product ledger disagrees with exact donor Git metadata")
    # One explicitly selected ordinary public text body already approved by
    # the caller's source plan. Never substitute the old C body's digest.
    (_, body), = _public_blob_bodies(root, [row])
    if hashlib.sha256(body).hexdigest() != raw["sha256"] or b"\0" in body:
        raise ValueError("cofit selected product ledger exact body SHA-256 disagrees")
    try:
        body.decode("utf-8", errors="strict")
    except UnicodeDecodeError as exc:
        raise ValueError("cofit selected product ledger is not UTF-8 text") from exc
    return dict(raw)


def _cofit_product_modules(root, head, product_roots, union):
    if (not isinstance(product_roots, list) or not 1 <= len(product_roots) <= 8
            or any(not isinstance(member, str) or not re.fullmatch(r"mods/[a-z0-9_-]+", member)
                   for member in product_roots)
            or len(set(product_roots)) != len(product_roots)):
        raise ValueError("cofit scope requires explicit unique product crate roots")
    product_roots = sorted(product_roots)
    # Scope the actual read-only source survey to ordinary Rust targets and
    # exact Cargo manifests. Resource rows are already independently selected;
    # do not enumerate an entire media/resource tree just to find Rust paths.
    code_roots = ("src", "tests", "examples", "benches", "build.rs", "Cargo.toml")
    entries = _public_tree_entries(root, head, [f"{member}/{leaf}" for member in product_roots
                                               for leaf in code_roots], recursive=True, include_sizes=False)
    manifest_paths = [f"{member}/Cargo.toml" for member in product_roots]
    owner = {path: member for member in product_roots for path in entries
             if path.startswith(member + "/") and path.endswith(".rs")}
    if set(owner.values()) != set(product_roots):
        raise ValueError("cofit scope missing a selected product Rust source root")
    selected = {path for path in union if path.endswith(".rs")
                and any(path.startswith(member + "/") for member in product_roots)}
    _cofit_paths_match("selected product Rust", owner, selected)
    sized = _cofit_sized_entries(root, head, sorted(set(manifest_paths) | set(owner)))
    manifests = [_public_manifest_row(sized, path) for path in manifest_paths]
    if sum(row["bytes"] for row in manifests) > DEFAULT_MAX_PLAN_BYTES:
        raise ValueError("cofit product Cargo manifest bytes exceed bound")
    for row, raw in _public_blob_bodies(root, manifests):
        if union.get(row["path"]) != dict(path=row["path"], mode=row["mode"], oid=row["git_blob"]):
            raise ValueError("cofit product Cargo manifest identity disagrees: " + row["path"])
        member = posixpath.dirname(row["path"])
        manifest = tomllib.loads(raw.decode("utf-8"))
        try:
            if not isinstance(manifest["package"]["name"], str):
                raise ValueError("invalid selected cofit package name")
            explicit = _public_explicit_targets(member, manifest)
            build = manifest["package"].get("build")
        except (KeyError, TypeError, AttributeError) as exc:
            raise ValueError("invalid cofit product Cargo manifest shape") from exc
        if isinstance(build, str):
            explicit.add(_public_relative(member, build))
        elif build is not None and type(build) is not bool:
            raise ValueError("review cofit product Cargo build target")
        if any(path not in entries or not path.endswith(".rs") for path in explicit):
            raise ValueError("cofit product explicit Cargo target outside selected ordinary Rust roots")
    rust = [_public_manifest_row(sized, path) for path in sorted(owner)]
    total = sum(row["bytes"] for row in rust)
    if total > DEFAULT_MAX_DELTA_BYTES:
        raise ValueError("cofit selected product Rust bytes exceed bound")
    for row in rust:
        if union[row["path"]] != dict(path=row["path"], mode=row["mode"], oid=row["git_blob"]):
            raise ValueError("cofit selected Rust Git identity disagrees: " + row["path"])
    pending, shared = set(), {}

    def references(path, member, body):
        declared = _public_module_paths(path, body.decode("utf-8"))
        if member is None:
            _public_standalone_module_declarations(body.decode("utf-8"), declared)
        for target in declared:
            if member is not None and target.startswith(member + "/") and owner.get(target) == member:
                continue
            if not _PUBLIC_SHARED_SOURCE.fullmatch(target):
                raise ValueError("cofit module path outside selected product or standalone shared source: " + target)
            if target not in shared:
                pending.add(target)
        if len(pending) + len(shared) > 64:
            raise ValueError("cofit standalone shared module paths exceed bound")

    # Exact selected whole-crate Rust metadata, not a previous lane's extras
    # or working-tree source. Existing literal path parser is shared with the
    # normal public check closure, without selecting compile data here.
    for row, body in _public_blob_bodies(root, rust):
        references(row["path"], owner[row["path"]], body)
    while pending:
        path = min(pending)
        pending.remove(path)
        if path in shared:
            continue
        row = _public_manifest_row(_public_tree_entries(root, head, [path]), path)
        total += row["bytes"]
        if total > DEFAULT_MAX_DELTA_BYTES:
            raise ValueError("cofit selected product and shared Rust bytes exceed bound")
        shared[path] = dict(path=path, mode=row["mode"], oid=row["git_blob"])
        (_, body), = _public_blob_bodies(root, [row])
        references(path, None, body)
    # In this scoped product cofit, standalone shared/*.rs rows belong only
    # to the explicitly derived product module paths. Nested shared Cargo
    # member inputs are distinct, and no caller can relabel old lane extras.
    selected_shared = {path for path in union if _PUBLIC_SHARED_SOURCE.fullmatch(path)}
    _cofit_paths_match("standalone shared Rust", shared, selected_shared)
    if any(union[path] != row for path, row in shared.items()):
        raise ValueError("cofit standalone shared Git identity disagrees")
    return [shared[path] for path in sorted(shared)]


def cofit_scope_receipt(checkout_root: Path, scope: dict, *,
                        inventory: list[dict[str, Any]] | None = None) -> dict[str, Any]:
    """Named receipt domains for explicitly selected current public source, not admission.

    Uses only already available exact Git metadata, selected Rust source and
    an optional explicitly pinned product ledger. The caller retains complete
    independent source/content, common, fixture and package checks. Never
    provision, apply source or qualify a runtime.
    """
    required = {"version", "repo", "head", "rootTree", "control_custody", "product_roots", "selected_rows"}
    if (not isinstance(scope, dict) or not required <= scope.keys()
            or scope.keys() - required - {"selected_product_ledger", "selected_git_text_controls"}
            or type(scope["version"]) is not int or scope["version"] != 1
            or scope["repo"] != "devmogged/moddedMC-rust"):
        raise ValueError("invalid explicit cofit scope receipt input")
    root = _public_checkout_root(checkout_root)
    head = scope["head"]
    if public_check_git_tree(root, head) != scope["rootTree"]:
        raise ValueError("cofit scope root tree changed")
    text_controls = (_cofit_git_text_controls(root, head, scope["selected_git_text_controls"])
                     if "selected_git_text_controls" in scope else [])
    text_paths = {row["path"] for row in text_controls}
    rows = _cofit_union_rows(scope["selected_rows"], git_text_paths=text_paths)
    if [row for row in rows if row["path"] in text_paths] != text_controls:
        raise ValueError("cofit nested Git text controls disagree with selected union")
    union = {row["path"]: row for row in rows}
    ledger = None
    if "selected_product_ledger" in scope:
        ledger = _cofit_selected_product_ledger(root, head, union, scope["selected_product_ledger"])
    controls = _cofit_control_metadata(root, scope["control_custody"], union, ledger=ledger)
    domains = _cofit_control_domains(controls)
    if ledger is not None:
        old = next(row for row in scope["control_custody"]["rows"] if row[0] == _COFIT_PRODUCT_LEDGER)
        if old[1] == ledger["oid"] or old[3] == ledger["sha256"]:
            raise ValueError("cofit selected product ledger must differ from old control custody")
        domains["selected_product_ledger"] = dict(
            path=_COFIT_PRODUCT_LEDGER,
            control=dict(mode="100644", oid=old[1], bytes=old[2], sha256=old[3]),
            selected={key: ledger[key] for key in ("mode", "oid", "bytes", "sha256")},
        )
    shared_rows = _cofit_product_modules(root, head, scope["product_roots"], union)
    domains["selected_union"] = _cofit_union_domain(rows)
    if text_controls:
        domains["selected_git_text_controls"] = dict(paths=[row["path"] for row in text_controls],
                                                       git_metadata_verified=True,
                                                       **_cofit_union_domain(text_controls))
    domains["product_standalone_shared"] = dict(paths=[row["path"] for row in shared_rows],
                                                  **_cofit_union_domain(shared_rows))
    if inventory is not None:
        observed = cofit_git_row_digests(inventory)
        oid_key = observed["input_oid_field"]
        for row in inventory:
            path, mode, oid = (row[key] for key in ("path", "mode", oid_key))
            if (union.get(path) != dict(path=path, mode=mode, oid=oid)
                    or not any(path.startswith(member + "/") for member in scope["product_roots"])):
                raise ValueError("cofit explicit mod inventory disagrees with selected product rows: " + path)
        domains["mod_inventory"] = observed
    return dict(version=1, repo=scope["repo"], head=head, rootTree=scope["rootTree"],
                control_head=scope["control_custody"]["head"], control_tree=scope["control_custody"]["tree"],
                product_roots=sorted(scope["product_roots"]), domains=domains, admission=False,
                git_membership_verified=False, content_verified=False, provisioned=False)



# Scoped authoring metadata is a separate, explicitly reviewed domain. This
# helper does not authorize source, inspect controller code or start a job.
_SCOPED_META_LABEL = re.compile(r"[a-z][a-z0-9_-]{0,63}")
_SCOPED_META_KEY = re.compile(r"[A-Za-z0-9_.-]{1,128}")


def canonical_scoped_metadata(value: Any) -> bytes:
    """Encode reviewed wire metadata without Python-only types or type aliases."""
    pending = [(value, 0)]
    nodes = 0
    try:
        while pending:
            item, depth = pending.pop()
            nodes += 1
            if depth > 32 or nodes > 100_000:
                raise ValueError("scoped metadata structure exceeds bound")
            kind = type(item)
            if kind is dict:
                if any(type(key) is not str for key in item):
                    raise ValueError("scoped metadata requires literal JSON object keys")
                for key, child in item.items():
                    key.encode("utf-8")
                    pending.append((child, depth + 1))
            elif kind is list:
                pending.extend((child, depth + 1) for child in item)
            elif kind is str:
                item.encode("utf-8")
            elif item is not None and kind not in (bool, int, float):
                raise ValueError("scoped metadata requires JSON-native types; no tuples or Python objects")
        raw = json.dumps(value, sort_keys=True, ensure_ascii=True,
                         separators=(",", ":"), allow_nan=False).encode("ascii")
    except (UnicodeError, OverflowError, RecursionError) as error:
        raise ValueError("invalid scoped metadata JSON value") from error
    if len(raw) > DEFAULT_MAX_PLAN_BYTES:
        raise ValueError("scoped metadata bytes exceed bound")
    return raw


def _scoped_metadata_oid(value: Any) -> bool:
    return type(value) is str and re.fullmatch(r"[0-9a-f]{40}", value) is not None


def _scoped_metadata_named(value: Any, maximum: int) -> bool:
    return (type(value) is dict and len(value) <= maximum
            and all(type(key) is str and _SCOPED_META_LABEL.fullmatch(key) for key in value))


def _scoped_metadata_git(root: Path, label: str, relation: dict[str, Any]) -> dict[str, Any]:
    head, tree = relation["head"], relation["tree"]
    if public_check_git_tree(root, head) != tree:
        raise ValueError(f"scoped metadata {label}: root tree mismatch")
    # Read the actual commit header, not rev-list ancestry (which is affected
    # by shallow boundaries and may omit the direct parents).
    result = _public_git(root, "cat-file", "commit", head)
    if result.returncode or len(result.stdout) > 1 << 20 or b"\n\n" not in result.stdout:
        raise ValueError(f"scoped metadata {label}: exact commit metadata unavailable")
    header = result.stdout.split(b"\n\n", 1)[0].split(b"\n")
    if [line for line in header if line.startswith(b"tree ")] != [b"tree " + tree.encode("ascii")]:
        raise ValueError(f"scoped metadata {label}: commit root tree mismatch")
    parents = [line[7:] for line in header if line.startswith(b"parent ")]
    if parents != [parent.encode("ascii") for parent in relation["parents"]]:
        raise ValueError(f"scoped metadata {label}: ordered direct parent mismatch")
    for path, subtree in sorted(relation["subtrees"].items()):
        # Literal single-path metadata, never blob bodies or inferred dependencies.
        actual = _public_tree_entries(root, head, [path], include_sizes=False)
        if actual != {path: ("040000", "tree", subtree, None)}:
            raise ValueError(f"scoped metadata {label}: dependency tree mismatch: {path}")
    return relation


def _scoped_metadata_document(raw: bytes, label: str) -> dict[str, Any]:
    def pairs(values):
        result = {}
        for key, value in values:
            if key in result:
                raise ValueError("duplicate JSON key")
            result[key] = value
        return result

    def constant(_):
        raise ValueError("non-finite JSON constant")

    def number(token):
        value = float(token)
        if not -float("inf") < value < float("inf"):
            raise ValueError("non-finite JSON number")
        return value

    try:
        result = json.loads(raw.decode("utf-8"), object_pairs_hook=pairs,
                            parse_constant=constant, parse_float=number)
    except (UnicodeError, ValueError, RecursionError):
        raise ValueError(f"scoped metadata {label}: invalid or duplicate-key JSON receipt") from None
    if type(result) is not dict:
        raise ValueError(f"scoped metadata {label}: expected a JSON receipt object")
    return result


def scoped_controller_metadata_contract(
    checkout_root: Path | None, expected: dict[str, Any], *,
    expected_sha256: str, receipt_bytes: dict[str, bytes],
) -> bytes:
    """Bind caller-reviewed Git roles and JSON receipt fields before admission.

    The independently reviewed expected pin is over canonical_scoped_metadata().
    Prior receipts are separately selected and pinned by full raw bytes/SHA;
    the caller may use read_exact_receipt() to get those bytes. A counted
    array derives its length from that exact reviewed document, not from a
    duplicated numeric literal. No new source, object hydration, file write,
    provider request or gameplay qualification is performed. Reuse the exact
    returned JSON bytes in both controller and runner metadata.
    """
    declared_raw = canonical_scoped_metadata(expected)
    if (type(expected_sha256) is not str or re.fullmatch(r"[0-9a-f]{64}", expected_sha256) is None
            or hashlib.sha256(declared_raw).hexdigest() != expected_sha256):
        raise ValueError("scoped metadata independently reviewed contract pin mismatch")
    if (type(expected) is not dict or set(expected) != {"version", "repo", "git", "receipts"}
            or type(expected["version"]) is not int or expected["version"] != 1
            or expected["repo"] != "devmogged/moddedMC-rust"
            or not _scoped_metadata_named(expected["git"], 8)
            or not _scoped_metadata_named(expected["receipts"], 8)
            or not (expected["git"] or expected["receipts"])
            or type(receipt_bytes) is not dict or set(receipt_bytes) != set(expected["receipts"])):
        raise ValueError("invalid scoped metadata contract shape or receipt labels")

    subtree_count = 0
    for label, relation in expected["git"].items():
        if (type(relation) is not dict or set(relation) != {"head", "tree", "parents", "subtrees"}
                or not _scoped_metadata_oid(relation["head"])
                or not _scoped_metadata_oid(relation["tree"])
                or type(relation["parents"]) is not list or len(relation["parents"]) > 8
                or not all(_scoped_metadata_oid(parent) for parent in relation["parents"])
                or type(relation["subtrees"]) is not dict):
            raise ValueError(f"scoped metadata {label}: invalid explicit Git role")
        subtree_count += len(relation["subtrees"])
        if (subtree_count > 32 or any(
                type(path) is not str or len(path) > 512 or not _COFIT_PATH.fullmatch(path)
                or any(part.startswith(".") for part in path.split("/"))
                or not _scoped_metadata_oid(oid) for path, oid in relation["subtrees"].items())
                or len({path.lower() for path in relation["subtrees"]}) != len(relation["subtrees"])):
            raise ValueError(f"scoped metadata {label}: unsafe or excessive literal dependency trees")

    bound_receipts = {}
    total_bytes = 0
    for label, receipt in sorted(expected["receipts"].items()):
        raw = receipt_bytes[label]
        if (type(receipt) is not dict or set(receipt) != {"bytes", "sha256", "fields"}
                or type(receipt["bytes"]) is not int
                or not 1 <= receipt["bytes"] <= DEFAULT_MAX_RECEIPT_BYTES
                or type(receipt["sha256"]) is not str
                or re.fullmatch(r"[0-9a-f]{64}", receipt["sha256"]) is None
                or not _scoped_metadata_named(receipt["fields"], 64) or not receipt["fields"]
                or type(raw) is not bytes or len(raw) != receipt["bytes"]):
            raise ValueError(f"scoped metadata {label}: invalid exact receipt declaration or size")
        total_bytes += len(raw)
        if total_bytes > DEFAULT_MAX_DELTA_BYTES or hashlib.sha256(raw).hexdigest() != receipt["sha256"]:
            raise ValueError(f"scoped metadata {label}: receipt hash or total byte budget mismatch")
        document = _scoped_metadata_document(raw, label)
        values = {}
        for name, field in sorted(receipt["fields"].items()):
            if (type(field) is not dict
                    or set(field) not in ({"path", "equals"}, {"path", "count"})
                    or type(field["path"]) is not list or not 1 <= len(field["path"]) <= 8
                    or not all(type(key) is str and _SCOPED_META_KEY.fullmatch(key)
                               for key in field["path"])
                    or ("count" in field and field["count"] is not True)):
                raise ValueError(f"scoped metadata {label}.{name}: invalid explicit field binding")
            value = document
            for key in field["path"]:
                if type(value) is not dict or key not in value:
                    raise ValueError(f"scoped metadata {label}.{name}: missing literal field {key}")
                value = value[key]
            if "equals" in field:
                # Python equality alone conflates True with 1 and 6 with 6.0.
                if canonical_scoped_metadata(value) != canonical_scoped_metadata(field["equals"]):
                    raise ValueError(f"scoped metadata {label}.{name}: exact typed field mismatch")
                values[name] = value
            else:
                if type(value) is not list:
                    raise ValueError(f"scoped metadata {label}.{name}: expected a countable JSON array")
                values[name] = len(value)
        bound_receipts[label] = dict(bytes=len(raw), sha256=receipt["sha256"], values=values)

    bound_git = {}
    if expected["git"]:
        if checkout_root is None:
            raise ValueError("scoped metadata requires its exact local public checkout")
        root = _public_checkout_root(checkout_root)
        for label, relation in sorted(expected["git"].items()):
            bound_git[label] = _scoped_metadata_git(root, label, relation)

    return canonical_scoped_metadata(dict(
        version=1, repo=expected["repo"], expected_contract_sha256=expected_sha256,
        git=bound_git, receipts=bound_receipts, metadata_only=True,
        admission=False, content_verified=False, runtime_verified=False, provisioned=False,
    ))


_SCOPED_AUTHORING_NAME = "SCOPED_AUTHORING"
_SCOPED_AUTHORING_ROLES = ("source", "controller", "runner", "status")


def _scoped_authoring_pin(raw: bytes, pin: dict, label: str) -> None:
    if (type(raw) is not bytes or type(pin) is not dict or set(pin) != {"bytes", "sha256"}
            or type(pin["bytes"]) is not int or not 1 <= pin["bytes"] <= DEFAULT_MAX_PLAN_BYTES
            or type(pin["sha256"]) is not str or not re.fullmatch(r"[0-9a-f]{64}", pin["sha256"])
            or len(raw) != pin["bytes"] or hashlib.sha256(raw).hexdigest() != pin["sha256"]):
        raise ValueError("scoped authoring exact input pin mismatch: " + label)


def _scoped_authoring_text(value, maximum):
    return (type(value) is str and 1 <= len(value) <= maximum
            and value == value.strip() and all(ch.isprintable() for ch in value))


def scoped_controller_authoring_binding(
    expected: dict[str, Any], *, expected_sha256: str, donor_plan_bytes: bytes,
) -> bytes:
    """Draft immutable named source/controller metadata, not source or job admission.

    Pin an independent declaration and the original exact donor plan bytes.
    Generate the next/slice vectors and source/readback paths once; use the
    returned canonical JSON in the plan and each new role's SCOPED_AUTHORING
    literal. No scripts are run, no source is fetched, and no path is inferred
    from a mechanic caption or previous job. Existing strict gates still run.
    """
    declaration = canonical_scoped_metadata(expected)
    if (type(expected_sha256) is not str
            or hashlib.sha256(declaration).hexdigest() != expected_sha256):
        raise ValueError("scoped authoring independently reviewed declaration changed")
    keys = {"version", "repo", "module", "topic", "donor_head", "donor_tree",
            "donor_plan", "source_head", "source_tree", "selected_domain_name", "selected_domain",
            "cache_root", "source_receipts", "commands"}
    if (type(expected) is not dict or set(expected) != keys or type(expected["version"]) is not int
            or expected["version"] != 1 or expected["repo"] != "devmogged/moddedMC-rust"
            or type(expected["module"]) is not str
            or not re.fullmatch(r"[a-z][a-z0-9_-]{0,79}", expected["module"])
            or not _scoped_authoring_text(expected["topic"], 4096)
            or (expected["topic"].startswith("@") and not re.fullmatch(r"@[0-9a-f]{12}", expected["topic"]))
            or not all(_scoped_metadata_oid(expected[k])
                       for k in ("donor_head", "donor_tree", "source_head", "source_tree"))):
        raise ValueError("invalid scoped authoring declaration identity")
    _scoped_authoring_pin(donor_plan_bytes, expected["donor_plan"], "donor plan")
    donor = _scoped_metadata_document(donor_plan_bytes, "authoring donor plan")
    if (donor.get("version") != 1 or type(donor.get("version")) is not int
            or donor.get("repo") != expected["repo"] or donor.get("head") != expected["donor_head"]
            or donor.get("rootTree") != expected["donor_tree"] or type(donor.get("rows")) is not list
            or not 1 <= len(donor["rows"]) <= 100_000
            or any(type(row) is not dict or type(row.get("path")) is not str for row in donor["rows"])
            or len({row["path"] for row in donor["rows"]}) != len(donor["rows"])):
        raise ValueError("scoped authoring donor identity or row domain changed")
    selected = expected["selected_domain"]
    if (type(expected["selected_domain_name"]) is not str
            or not re.fullmatch(r"[a-z][a-z0-9_.-]{0,127}", expected["selected_domain_name"])
            or type(selected) is not dict or set(selected) != {"rows", "bytes", "sha256"}
            or type(selected["rows"]) is not int or not 1 <= selected["rows"] <= 100_000
            or type(selected["bytes"]) is not int or not 1 <= selected["bytes"] <= (1 << 40)
            or type(selected["sha256"]) is not str or not re.fullmatch(r"[0-9a-f]{64}", selected["sha256"])):
        raise ValueError("invalid scoped authoring independently reviewed selected domain")
    root = expected["cache_root"]
    if (type(root) is not str or not root.startswith("/") or root.startswith("//")
            or len(root) > 480 or root == "/" or posixpath.normpath(root) != root
            or any(not re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]*", part)
                   for part in root[1:].split("/"))):
        raise ValueError("scoped authoring requires an independently reviewed normalized absolute POSIX cache root")
    prefix = root + "/"
    paths = expected["source_receipts"]
    if (type(paths) is not list or not 1 <= len(paths) <= 8
            or any(type(p) is not str or not p.startswith(prefix)
                   or len(p) > 512 or not p.endswith(".json") or posixpath.normpath(p) != p
                   or any(not re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]*", part)
                          for part in p[len(prefix):].split("/")) for p in paths)
            or len({posixpath.basename(p).casefold() for p in paths}) != len(paths)):
        raise ValueError("unsafe or duplicate scoped authoring receipt paths")
    commands = expected["commands"]
    if type(commands) is not dict or set(commands) not in (set(), {"next", "slice"}):
        raise ValueError("scoped authoring requires explicit next/slice pair or neither")
    stages = {}
    for command, step in sorted(commands.items()):
        if (type(step) is not dict or set(step) != {"name", "prefix", "options"}
                or not _scoped_authoring_text(step["name"], 128)
                or type(step["prefix"]) is not list or not 1 <= len(step["prefix"]) <= 8
                or type(step["options"]) is not list or len(step["options"]) > 16
                or not all(_scoped_authoring_text(arg, 32768) for arg in step["prefix"] + step["options"])):
            raise ValueError("invalid scoped authoring explicit command vector")
        prefix = step["prefix"]
        if (not re.fullmatch(r"python(?:3(?:\.\d{1,2})?)?", prefix[0])
                or len(prefix) < 3
                or not (prefix[-1].endswith("/scripts/mmc_port.py")
                        and all(flag in {"-I", "-B", "-S"} for flag in prefix[1:-1])
                        or len(prefix) >= 4 and prefix[-2] == "-c"
                        and all(flag in {"-I", "-B", "-S"} for flag in prefix[1:-2]))):
            raise ValueError("scoped authoring requires the reviewed mmc_port Python prefix")
        stages[command] = dict(name=step["name"], argv=[
            *step["prefix"], command, expected["module"], expected["topic"], *step["options"],
        ])
    if len({step["name"] for step in stages.values()}) != len(stages):
        raise ValueError("duplicate scoped authoring stage names")
    return canonical_scoped_metadata(dict(
        version=1, repo=expected["repo"], expected_declaration_sha256=expected_sha256,
        module=expected["module"], topic=expected["topic"], donor_head=expected["donor_head"],
        donor_tree=expected["donor_tree"], donor_plan=expected["donor_plan"], donor_rows=len(donor["rows"]),
        source_head=expected["source_head"], source_tree=expected["source_tree"],
        selected_domain_name=expected["selected_domain_name"], selected_domain=selected,
        cache_root=root, source_receipts=paths,
        source_readbacks=["source-" + posixpath.basename(p) for p in paths],
        stages=stages, metadata_only=True, admission=False, content_verified=False,
        runtime_verified=False, provisioned=False,
    ))


def _scoped_authoring_ref(node, root):
    # Only literal subscript chains on the named object. No evaluation,
    # attributes, dynamic selections, aliases, or inferred Python values.
    import ast

    keys = []
    while isinstance(node, ast.Subscript):
        if not isinstance(node.slice, ast.Constant) or type(node.slice.value) not in (str, int):
            return None
        keys.append(node.slice.value)
        node = node.value
    return tuple(reversed(keys)) if isinstance(node, ast.Name) and node.id == root else None


def _scoped_authoring_equalities(tree):
    import ast

    def asserted(test):
        if isinstance(test, ast.BoolOp) and isinstance(test.op, ast.And):
            for item in test.values:
                yield from asserted(item)
        elif isinstance(test, ast.Compare):
            operands = [test.left, *test.comparators]
            for left, op, right in zip(operands, test.ops, operands[1:]):
                if isinstance(op, ast.Eq):
                    yield left, right

    for node in ast.walk(tree):
        if isinstance(node, ast.Assert):
            yield from asserted(node.test)


def _scoped_authoring_role(raw, binding_raw, binding, role):
    import ast

    try:
        tree = ast.parse(raw.decode("utf-8"), mode="exec")
    except (UnicodeError, SyntaxError, ValueError, RecursionError) as error:
        raise ValueError("invalid scoped authoring role source: " + role) from error
    nodes = list(ast.walk(tree))
    if len(nodes) > 100_000:
        raise ValueError("scoped authoring role AST exceeds bound: " + role)
    assignments = [node for node in tree.body if isinstance(node, ast.Assign)
                   and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name)
                   and node.targets[0].id == _SCOPED_AUTHORING_NAME]
    if len(assignments) != 1:
        raise ValueError("scoped authoring requires one top-level literal binding: " + role)
    assignment = assignments[0]
    value = assignment.value
    if (not isinstance(value, ast.Call) or not isinstance(value.func, ast.Attribute)
            or not isinstance(value.func.value, ast.Name) or value.func.value.id != "json"
            or value.func.attr != "loads" or len(value.args) != 1 or value.keywords
            or not isinstance(value.args[0], ast.Constant) or type(value.args[0].value) is not str
            or value.args[0].value != binding_raw.decode("ascii")):
        raise ValueError("scoped authoring role literal binding changed: " + role)
    parents = {id(child): node for node in nodes for child in ast.iter_child_nodes(node)}
    for node in nodes:
        if ((isinstance(node, ast.arg) and node.arg == _SCOPED_AUTHORING_NAME)
                or (isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.ExceptHandler,
                                     ast.MatchAs, ast.MatchStar, ast.MatchMapping))
                    and getattr(node, "name", getattr(node, "rest", None)) == _SCOPED_AUTHORING_NAME)
                or (isinstance(node, ast.alias) and (node.asname or node.name.split(".")[0]) == _SCOPED_AUTHORING_NAME)
                or (isinstance(node, (ast.Global, ast.Nonlocal)) and _SCOPED_AUTHORING_NAME in node.names)):
            raise ValueError("scoped authoring role binding may not be shadowed: " + role)
        if isinstance(node, ast.Name) and node.id == _SCOPED_AUTHORING_NAME and node is not assignment.targets[0]:
            parent = parents.get(id(node))
            if (not isinstance(node.ctx, ast.Load) or not isinstance(parent, ast.Subscript)
                    or parent.value is not node):
                raise ValueError("scoped authoring role binding used ambiguously: " + role)
        if isinstance(node, ast.Subscript):
            base = node
            while isinstance(base, ast.Subscript):
                base = base.value
            if not isinstance(base, ast.Name) or base.id != _SCOPED_AUTHORING_NAME:
                continue
            keys = _scoped_authoring_ref(node, _SCOPED_AUTHORING_NAME)
            if not isinstance(node.ctx, ast.Load) or keys is None or isinstance(parents.get(id(node)), ast.Attribute):
                raise ValueError("scoped authoring role binding requires literal read-only fields: " + role)
            item = binding
            for key in keys:
                if type(item) is dict and type(key) is str and key in item:
                    item = item[key]
                elif type(item) is list and type(key) is int and 0 <= key < len(item):
                    item = item[key]
                else:
                    raise ValueError("scoped authoring role binding field unknown: " + role)

    equalities = list(_scoped_authoring_equalities(tree))

    def binds(node, keys):
        return _scoped_authoring_ref(node, _SCOPED_AUTHORING_NAME) == keys

    def paired(predicate, keys):
        return any((predicate(a) and binds(b, keys)) or (predicate(b) and binds(a, keys))
                   for a, b in equalities)

    def plan_rows(node):
        return (isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
                and node.func.id == "len" and len(node.args) == 1 and not node.keywords
                and _scoped_authoring_ref(node.args[0], "plan") == ("rows",))

    def plan_receipts(node):
        return _scoped_authoring_ref(node, "plan") == ("source_receipts",)

    # Preserve one actual direct source row-count guard and prevent a stale
    # copied literal from surviving beside the new named assertion.
    if role == "source":
        for key, field in (("head", "donor_head"), ("rootTree", "donor_tree")):
            if not paired(lambda node: _scoped_authoring_ref(node, "plan") == (key,), (field,)):
                raise ValueError("scoped authoring source donor identity must use the named field: " + key)
        if not paired(plan_rows, ("donor_rows",)) or any(
                (plan_rows(a) and not binds(b, ("donor_rows",)))
                or (plan_rows(b) and not binds(a, ("donor_rows",))) for a, b in equalities):
            raise ValueError("scoped authoring source donor row guard must use the bound count")
        for index in range(len(binding["source_receipts"])):
            key = ("source_receipts", index)
            outputs = [node.targets[0].id for node in nodes if isinstance(node, ast.Assign)
                       and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name)
                       and isinstance(node.value, ast.Call) and len(node.value.args) == 1
                       and not node.value.keywords and binds(node.value.args[0], key)
                       and ((isinstance(node.value.func, ast.Name) and node.value.func.id in {"Path", "P"})
                            or (isinstance(node.value.func, ast.Attribute)
                                and isinstance(node.value.func.value, ast.Name)
                                and node.value.func.value.id == "pathlib" and node.value.func.attr == "Path"))]
            if len(outputs) != 1 or sum(isinstance(node, ast.Name) and node.id == outputs[0]
                                       and isinstance(node.ctx, (ast.Store, ast.Del)) for node in nodes) != 1:
                raise ValueError("scoped authoring source output path must use the named receipt")
            if not any(isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)
                       and isinstance(node.func.value, ast.Name) and node.func.value.id == outputs[0]
                       and node.func.attr == "open" and node.args and isinstance(node.args[0], ast.Constant)
                       and node.args[0].value in {"x", "xb"} for node in nodes):
                raise ValueError("scoped authoring source receipt must retain its exclusive write")
    elif role in {"controller", "runner"}:
        if not paired(plan_receipts, ("source_receipts",)) or any(
                (plan_receipts(a) and not binds(b, ("source_receipts",)))
                or (plan_receipts(b) and not binds(a, ("source_receipts",))) for a, b in equalities):
            raise ValueError("scoped authoring role source receipt guard must use the named paths: " + role)
    else:
        for index in range(len(binding["source_readbacks"])):
            key = ("source_readbacks", index)
            aliases = {node.targets[0].id for node in nodes if isinstance(node, ast.Assign)
                       and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name) and binds(node.value, key)}
            if any(sum(isinstance(node, ast.Name) and node.id == name
                       and isinstance(node.ctx, (ast.Store, ast.Del)) for node in nodes) != 1 for name in aliases):
                raise ValueError("scoped authoring status readback name is ambiguous")

            def readback_ref(node):
                return binds(node, key) or isinstance(node, ast.Name) and node.id in aliases

            # Existing status reads D + basename and retains the same name.
            if not any(isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
                       and node.func.id == "get" and node.args and isinstance(node.args[0], ast.BinOp)
                       and isinstance(node.args[0].op, ast.Add)
                       and isinstance(node.args[0].left, ast.Name) and node.args[0].left.id == "D"
                       and readback_ref(node.args[0].right) for node in nodes) or not any(
                           isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
                           and node.func.id == "retain" and node.args and readback_ref(node.args[0])
                           for node in nodes):
                raise ValueError("scoped authoring status readback path must use the named receipt")
    def field_asserted(keys):
        found = False
        for left, right in equalities:
            if binds(right, keys):
                left, right = right, left
            if not binds(left, keys) or _scoped_authoring_ref(right, _SCOPED_AUTHORING_NAME) is not None:
                continue
            # A copied literal is never needed: compare the named value to
            # the actual observed source/plan/receipt or reviewed config.
            if isinstance(right, (ast.Constant, ast.Dict, ast.List, ast.Tuple, ast.Set)):
                raise ValueError("scoped authoring role copied a bound metadata literal: " + role)
            found = True
        return found

    # The materializer owns actual selected-row identity. Other roles keep
    # their independently pinned #5914/current source receipt assertions;
    # do not require re-computing a different row domain in every role.
    for field in ("source_head", "source_tree", "donor_rows"):
        found = field_asserted((field,))
        if role == "source" and not found:
            raise ValueError("scoped authoring source missing named identity/count assertion: " + field)
    domain = field_asserted(("selected_domain",))
    domain_fields = [field_asserted(("selected_domain", key)) for key in ("rows", "bytes", "sha256")]
    if role == "source" and not (domain or all(domain_fields)):
        raise ValueError("scoped authoring source missing named selected domain assertion")


def verify_scoped_controller_authoring_plan(
    expected: dict[str, Any], *, expected_sha256: str, donor_plan_bytes: bytes,
    outer_plan_bytes: bytes, source_bytes: bytes, plan_pin: dict, source_pin: dict,
) -> bytes:
    """Check named authored outer plan fields and exact source pin, no execution.

    The existing local queue may use just this plan check. It is not a
    four-role verification or qualification; actual strict gates still run.
    """
    binding_raw = scoped_controller_authoring_binding(
        expected, expected_sha256=expected_sha256, donor_plan_bytes=donor_plan_bytes)
    binding = json.loads(binding_raw)
    _scoped_authoring_pin(outer_plan_bytes, plan_pin, "outer plan")
    _scoped_authoring_pin(source_bytes, source_pin, "source")
    plan = _scoped_metadata_document(outer_plan_bytes, "authoring outer plan")
    if (plan.get("schema") != 1 or type(plan.get("schema")) is not int
            or plan.get("source_receipts") != binding["source_receipts"]
            or type(plan.get("source")) is not dict
            or plan["source"].get("expected_tree") != binding["source_tree"]
            or {k: plan["source"].get(k) for k in ("bytes", "sha256")} != source_pin
            or type(plan.get("stages")) is not list
            or not 1 <= len(plan["stages"]) <= 100
            or any(type(step) is not dict or type(step.get("name")) is not str for step in plan["stages"])
            or len({step["name"] for step in plan["stages"]}) != len(plan["stages"])):
        raise ValueError("scoped authoring outer plan source identity or receipt paths changed")
    actual = {step["name"]: step for step in plan["stages"]}
    for step in binding["stages"].values():
        if actual.get(step["name"], {}).get("argv") != step["argv"]:
            raise ValueError("scoped authoring outer plan named command argv changed: " + step["name"])
    return binding_raw


def verify_scoped_controller_authoring(
    expected: dict[str, Any], *, expected_sha256: str, donor_plan_bytes: bytes,
    outer_plan_bytes: bytes, role_sources: dict[str, bytes], file_pins: dict[str, dict],
) -> bytes:
    """Check exact reviewed plan and four new literal-only authored role sources.

    This is a deliberately small opt-in syntax contract, not a general Python
    verifier or a substitute for actual source/fixture/strict/package gates.
    Syntactic assertions and references do not prove execution or reachability.
    Generate the binding first, then use it directly in each role; ambiguous
    guard expressions fail closed. No source execution or file writes.
    """
    if (type(role_sources) is not dict or set(role_sources) != set(_SCOPED_AUTHORING_ROLES)
            or type(file_pins) is not dict or set(file_pins) != {"plan", *_SCOPED_AUTHORING_ROLES}):
        raise ValueError("scoped authoring requires exact plan and all four role pins")
    binding_raw = verify_scoped_controller_authoring_plan(
        expected, expected_sha256=expected_sha256, donor_plan_bytes=donor_plan_bytes,
        outer_plan_bytes=outer_plan_bytes, source_bytes=role_sources["source"],
        plan_pin=file_pins["plan"], source_pin=file_pins["source"])
    binding = json.loads(binding_raw)
    for role in _SCOPED_AUTHORING_ROLES:
        _scoped_authoring_pin(role_sources[role], file_pins[role], role)
        _scoped_authoring_role(role_sources[role], binding_raw, binding, role)
    return binding_raw


def prepare_public_check_manifest(checkout_root: Path, head: str, package: str, *,
                                  compile_data: list[str]) -> dict[str, Any]:
    """Draft exact source rows for one fixed check; no provider invocation or approval."""
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,79}", package):
        raise ValueError("invalid public Cargo package")
    if (len(compile_data) > 64 or len(set(compile_data)) != len(compile_data)
            or any(not _public_compile_data_path(path, package) for path in compile_data)):
        raise ValueError("unsafe, duplicate or excessive explicit public compile inputs")
    root = Path(checkout_root).resolve(strict=True)
    tree = public_check_git_tree(root, head)
    top = _public_tree_entries(root, head, sorted(_PUBLIC_ROOT_FILES))
    cargo_row = _public_manifest_row(top, "Cargo.toml")
    (_, cargo_body), = _public_blob_bodies(root, [cargo_row])
    cargo = tomllib.loads(cargo_body.decode("utf-8"))
    members = _public_members(root, head, cargo)
    manifest_entries = _public_tree_entries(root, head, [member + "/Cargo.toml" for member in members])
    manifest_rows = [_public_manifest_row(manifest_entries, member + "/Cargo.toml") for member in members]
    if sum(row["bytes"] for row in manifest_rows) > DEFAULT_MAX_PLAN_BYTES:
        raise ValueError("public Cargo workspace manifests exceed metadata size limit")
    manifests = {
        posixpath.dirname(row["path"]): tomllib.loads(body.decode("utf-8"))
        for row, body in _public_blob_bodies(root, manifest_rows)
    }
    names = {}
    for member, manifest in manifests.items():
        name = manifest.get("package", {}).get("name")
        if (not isinstance(name, str) or name in names or "workspace" in manifest
                or "workspace" in manifest.get("package", {})):
            raise ValueError("ambiguous public Cargo workspace package")
        names[name] = member
    if package not in names:
        raise ValueError("selected public package is not a workspace member")
    selected = names[package]
    roots = _public_dependency_roots(manifests, cargo["workspace"], selected)
    explicit = {member: _public_explicit_targets(member, manifest) for member, manifest in manifests.items()}
    auto_dirs = ("src/bin", "tests", "examples", "benches")
    paths = set(compile_data)
    for member in members:
        paths.update(explicit[member])
        paths.update(f"{member}/{name}" for name in ("src/lib.rs", "src/main.rs", "build.rs", *auto_dirs))
        build = manifests[member]["package"].get("build")
        if isinstance(build, str):
            paths.add(_public_relative(member, build))
        elif build is not None and type(build) is not bool:
            raise ValueError("review public Cargo build target")
        if member in roots:
            paths.update(f"{member}/{name}" for name in ("src", "LICENSE", "LICENSE.md", "NOTICE.md"))
    entries = _public_tree_entries(root, head, sorted(paths), recursive=True)
    targets, source_paths = set(), set()
    for member, manifest in manifests.items():
        pkg = manifest["package"]
        prefix = member + "/"
        found = set(explicit[member])
        build = pkg.get("build")
        if build is not False:
            build_path = _public_relative(member, build) if isinstance(build, str) else prefix + "build.rs"
            if build_path in entries:
                if member in roots or not build_path.startswith(prefix):
                    raise ValueError("review selected public Cargo build script")
                found.add(build_path)
            elif build is not None:
                raise ValueError("missing explicit public Cargo build script")
        auto = {"src/lib.rs": "autolib", "src/main.rs": "autobins"}
        auto.update({directory: flag for directory, flag in zip(
            auto_dirs, ("autobins", "autotests", "autoexamples", "autobenches"), strict=True)})
        for flag in auto.values():
            if flag in pkg and type(pkg[flag]) is not bool:
                raise ValueError("invalid public Cargo auto-target setting")
        for path in entries:
            if not path.startswith(prefix):
                continue
            rel = path[len(prefix):]
            if rel in {"src/lib.rs", "src/main.rs"} and pkg.get(auto[rel], True):
                found.add(path)
            for directory in auto_dirs:
                if (pkg.get(auto[directory], True) and re.fullmatch(
                        re.escape(directory) + r"/[^/]+(?:\.rs|/main\.rs)", rel)):
                    found.add(path)
            if member in roots and (rel in {"LICENSE", "LICENSE.md", "NOTICE.md"}
                    or rel.endswith(".rs") and rel.startswith(("src/", "tests/", "examples/", "benches/"))):
                source_paths.add(path)
        if not any(path.endswith(".rs") and not path.endswith("/build.rs") for path in found):
            raise ValueError(f"missing real public Cargo target for {member}")
        targets.update(found)
        if member in roots:
            source_paths.update(found)
    for member in roots:
        license_path = _public_declared_license(member, manifests[member], cargo["workspace"])
        if license_path not in {None, "LICENSE"} and license_path not in source_paths:
            raise ValueError("missing exact declared public Cargo license-file")
    source_rows = [_public_manifest_row(entries, path) for path in sorted(source_paths | targets)]
    selected_code = [row for row in source_rows if row["path"] in source_paths and row["path"].endswith(".rs")]
    selected_bytes = sum(row["bytes"] for row in selected_code)
    if selected_bytes > DEFAULT_MAX_DELTA_BYTES:
        raise ValueError("public source draft exceeds size limit")
    included, pending_shared, shared_owners = set(), [], {}

    def references(member: str, raw: set[str], modules: set[str]) -> None:
        included.update((path, member) for path in raw)
        for referenced in sorted(modules):
            if referenced in shared_owners:
                if shared_owners[referenced] != member:
                    raise ValueError("ambiguous public shared module owner")
                continue
            if referenced in source_paths:
                if not referenced.startswith(member + "/"):
                    raise ValueError("public module path outside its owning Rust closure")
                continue
            if not _PUBLIC_SHARED_SOURCE.fullmatch(referenced):
                raise ValueError("public module path outside selected Rust closure")
            if len(shared_owners) >= 64:
                raise ValueError("too many public shared module paths")
            shared_owners[referenced] = member
            pending_shared.append(referenced)

    for row, body in _public_blob_bodies(root, selected_code):
        path = row["path"]
        member = next(member for member in roots if path.startswith(member + "/"))
        references(member, *_public_source_references(path, member, body))
    while pending_shared:
        path = pending_shared.pop()
        row = _public_manifest_row(_public_tree_entries(root, head, [path]), path)
        selected_bytes += row["bytes"]
        if selected_bytes > DEFAULT_MAX_DELTA_BYTES:
            raise ValueError("public source draft exceeds size limit")
        (_, body), = _public_blob_bodies(root, [row])
        # Standalone shared modules have no implicit external submodules.
        # Require any external module to have the explicit admitted literal path.
        raw, declared = _public_source_references(path, shared_owners[path], body)
        _public_standalone_module_declarations(body.decode("utf-8"), declared)
        source_paths.add(path)
        source_rows.append(row)
        references(shared_owners[path], raw, declared)
    observed_data = set()
    for path, member in included:
        if path.endswith(".rs"):
            if (path not in source_paths
                    or not (path.startswith(member + "/") or shared_owners.get(path) == member)):
                raise ValueError("public Rust include outside its owning source closure")
        else:
            observed_data.add(path)
    if observed_data != set(compile_data):
        raise ValueError("explicit public compile input paths do not match reviewed literal includes")
    data_rows = [_public_manifest_row(entries, path) for path in sorted(compile_data)]
    rows = sorted([*(_public_manifest_row(top, path) for path in sorted(_PUBLIC_ROOT_FILES)),
                   *manifest_rows, *source_rows, *data_rows], key=lambda row: row["path"])
    plan = {"repo": "devmogged/moddedMC-rust", "public": True, "head": head, "rootTree": tree,
            "command": f"cargo check --locked --tests -p {package} --message-format=json",
            "toolchain": "1.100.0", "rows": rows, "rowsSHA": _public_rows_sha(rows),
            "compileDataSHA": _public_rows_sha(data_rows) if data_rows else None,
            "selected": sorted(roots), "blobBytes": sum(row["bytes"] for row in rows)}
    # Reuse the exact existing bounds, source/data allowlist and lock/toolchain
    # verification; the draft itself is neither a reviewed authorization nor a job.
    pack_public_check(root, plan, compile_data_sha=plan["compileDataSHA"])
    return plan


def pack_public_check(checkout_root: Path, plan: dict[str, Any], *,
                      compile_data_sha: str | None = None) -> dict[str, Any]:
    """Build a bounded exact Git-blob archive, never a dirty worktree delta."""
    if (plan.get("repo") != "devmogged/moddedMC-rust" or plan.get("public") is not True
            or plan.get("toolchain") != "1.100.0"):
        raise ValueError("public check requires the reviewed public project and pinned toolchain")
    head, tree = plan.get("head"), plan.get("rootTree")
    if not all(isinstance(v, str) and re.fullmatch(r"[0-9a-f]{40}", v) for v in (head, tree)):
        raise ValueError("public check needs exact commit and tree hashes")
    match = re.fullmatch(r"cargo check --locked --tests -p ([a-z][a-z0-9_-]{0,79}) --message-format=json",
                         str(plan.get("command", "")))
    if match is None:
        raise ValueError("public check only accepts the fixed locked scoped Cargo test check")
    package = match[1]
    raw_rows = plan.get("rows")
    if not isinstance(raw_rows, list) or not 1 <= len(raw_rows) <= 1024:
        raise ValueError("public check needs 1..1024 reviewed source rows")
    rows, data = [], []
    total, previous = 0, ""
    allowed_roots = ("api/", "mods/", "shared/", "host/", "agent/", "packer/", "recompiler/fabric-host/")
    root_files = _PUBLIC_ROOT_FILES
    for item in raw_rows:
        if not isinstance(item, dict) or set(item) != {"path", "mode", "git_blob", "bytes"}:
            raise ValueError("invalid public source row")
        path, mode, blob, size = (item[k] for k in ("path", "mode", "git_blob", "bytes"))
        if (not isinstance(path, str) or path <= previous or mode != "100644"
                or not re.fullmatch(r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", path)
                or any(v in {".", ".."} for v in path.split("/"))
                or any(v.startswith(".") for v in path.split("/")) and path != ".cargo/config.toml"
                or not isinstance(blob, str) or not re.fullmatch(r"[0-9a-f]{40}", blob)
                or type(size) is not int or not 0 <= size <= DEFAULT_MAX_FILE_BYTES):
            raise ValueError("unsafe, unsorted, duplicated or oversized public source row")
        previous = path
        row = {"path": path, "mode": mode, "git_blob": blob, "bytes": size}
        name = path.rsplit("/", 1)[-1]
        ordinary_source = path.startswith(allowed_roots) and (
            name.endswith(".rs") or name in {"Cargo.toml", "LICENSE", "LICENSE.md", "NOTICE.md"})
        if path not in root_files and not ordinary_source:
            # No arbitrary media, archives, game assets or additional binary types. These
            # two compile data types need an independently reviewed exact row digest.
            if not _public_compile_data_path(path, package):
                raise ValueError(f"not a public Rust source or reviewed compile data path: {path}")
            data.append(row)
        total += size
        if total > DEFAULT_MAX_DELTA_BYTES:
            raise ValueError("public source archive exceeds bounded source size")
        rows.append(row)
    if not root_files.issubset({r["path"] for r in rows}):
        raise ValueError("public check is missing exact workspace root inputs")
    if _public_rows_sha(rows) != plan.get("rowsSHA"):
        raise ValueError("public check source row digest mismatch")
    if (data and _public_rows_sha(data) != compile_data_sha) or (not data and compile_data_sha is not None):
        raise ValueError("public compile data requires its own exact approved row digest")
    root = _public_checkout_root(checkout_root)
    actual_commit = _public_git(root, "rev-parse", "--verify", f"{head}^{{commit}}")
    actual_tree = _public_git(root, "rev-parse", "--verify", f"{head}^{{tree}}")
    if (actual_commit.returncode or actual_commit.stdout.strip().decode("ascii") != head
            or actual_tree.returncode or actual_tree.stdout.strip().decode("ascii") != tree):
        raise ValueError("public Git commit/tree not available exactly")
    # Read only the chosen paths in the pinned commit, not working files or submodule contents.
    for first in range(0, len(rows), 32):
        chunk = rows[first:first + 32]
        found = _public_git(root, "--literal-pathspecs", "ls-tree", "-z", "-l", head,
                     "--", *(r["path"] for r in chunk))
        if found.returncode:
            raise ValueError("cannot inspect exact public Git source paths")
        reported = {}
        for line in found.stdout.split(b"\0"):
            if not line:
                continue
            meta, path = line.split(b"\t", 1)
            found_mode, kind, oid, size = meta.decode("ascii").split()
            if kind != "blob":
                raise ValueError("public check cannot include a non-blob Git entry")
            reported[path.decode("ascii")] = (found_mode, oid, int(size))
        if reported != {r["path"]: (r["mode"], r["git_blob"], r["bytes"]) for r in chunk}:
            raise ValueError("public source rows disagree with the pinned Git tree")
    archive, checksums, root_data, package_manifests = io.BytesIO(), [], {}, []
    with tarfile.open(fileobj=archive, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for r, body in _public_blob_bodies(root, rows):
            if r["path"].endswith(".json"):
                json.loads(body.decode("utf-8"))
            if r["path"] in root_files:
                root_data[r["path"]] = body
            if r["path"].endswith("Cargo.toml"):
                manifest = tomllib.loads(body.decode("utf-8"))
                if manifest.get("package", {}).get("name") == package:
                    package_manifests.append(r["path"])
            member = tarfile.TarInfo(r["path"])
            member.size, member.mode = len(body), 0o644
            tar.addfile(member, io.BytesIO(body))
            checksums.append(f'{hashlib.sha256(body).hexdigest()}  {r["path"]}\n')
    if len(package_manifests) != 1:
        raise ValueError("public check needs one exact selected Cargo workspace manifest")
    lock = tomllib.loads(root_data["Cargo.lock"].decode("utf-8"))
    for entry in lock.get("package", []):
        if "source" in entry and (entry["source"] != "registry+https://github.com/rust-lang/crates.io-index"
                                  or not re.fullmatch(r"[0-9a-f]{64}", str(entry.get("checksum", "")))):
            raise ValueError("public check requires only checksum-locked crates.io dependencies")
    if not lock.get("package"):
        raise ValueError("public check requires a real Cargo lockfile")
    if (tomllib.loads(root_data["rust-toolchain.toml"].decode())["toolchain"]["channel"] != "1.100.0"
            or tomllib.loads(root_data[".cargo/config.toml"].decode()) != {"build": {"target-dir": "target"}}):
        raise ValueError("unsupported public toolchain or Cargo configuration")
    payload, checksums_bytes = archive.getvalue(), "".join(checksums).encode("ascii")
    return {"archive": payload, "checksums": checksums_bytes,
            "archive_sha256": hashlib.sha256(payload).hexdigest(),
            "checksums_sha256": hashlib.sha256(checksums_bytes).hexdigest(),
            "rows_sha256": plan["rowsSHA"], "compile_data_sha256": compile_data_sha,
            "blob_bytes": total, "file_count": len(rows), "commit": head, "tree": tree,
            "package": package, "package_manifest": package_manifests[0],
            "lock_sha256": hashlib.sha256(root_data["Cargo.lock"]).hexdigest()}


def _is_safe_staged_plan(rel_posix: str) -> bool:
    norm = rel_posix.replace("\\", "/")
    while norm.startswith("./"):
        norm = norm[2:]
    if not norm or norm.startswith("/") or ".." in norm.split("/"):
        return False
    if not norm.startswith("cache/") or not norm.lower().endswith(".json"):
        return False
    if _EXCLUDED_NAME_RE.search(norm):
        return False
    return True


def _delta_source(root: Path, rel: str, *, explicit: bool = False):
    # Stable custody for bytes selected for the delta payload, not the
    # earlier Git identity or tracked diff. Do not follow a linked parent.
    relative = _validate_rel_path(rel)
    candidate = root
    for index, part in enumerate(relative.parts):
        candidate = candidate / part
        try:
            info = candidate.lstat()
        except FileNotFoundError:
            return None
        leaf = index == len(relative.parts) - 1
        if leaf and not explicit and stat.S_ISLNK(info.st_mode):
            # Keep the untracked link-leaf skip policy in pack_delta.
            return candidate, info
        reparse = getattr(info, "st_file_attributes", 0) & getattr(
            stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
        if (reparse or stat.S_ISLNK(info.st_mode)
                or (not leaf and not stat.S_ISDIR(info.st_mode))
                or (leaf and stat.S_ISREG(info.st_mode) and info.st_nlink != 1)):
            raise ValueError(f"ambiguous delta source custody: {rel}")
        if leaf:
            return candidate, info
    return None


def pack_delta(
    checkout_root: Path | str,
    *,
    max_bytes: int = DEFAULT_MAX_DELTA_BYTES,
    max_file_bytes: int = DEFAULT_MAX_FILE_BYTES,
    plan_sha256: str | None = None,
    extra_stage_paths: list[str] | tuple[str, ...] = (),
) -> dict[str, Any]:
    """Capture base commit, tracked git diff, untracked non-ignored files, dirty submodule diffs, and reviewed plans."""
    # Public read-only source and cofit receipts do not need the queue
    # dependency graph. Keep the ordinary delta identity call unchanged.
    import port_queue

    root = Path(checkout_root).resolve(strict=True)
    head, input_sig = port_queue._worktree_identity(root, plan_sha256=plan_sha256)
    if head == "no-git" or head.startswith("unborn:"):
        raise ValueError(f"delta sync requires a committed Git checkout (got {head})")

    diff_res = _git(root, "diff", "--binary", "HEAD")
    if diff_res.returncode != 0:
        raise RuntimeError(f"git diff HEAD failed (exit {diff_res.returncode}): {diff_res.stderr.decode(errors='replace')[:300]}")
    diff_bytes = diff_res.stdout
    total_bytes = len(diff_bytes)
    if total_bytes > max_bytes:
        raise ValueError(f"tracked diff ({total_bytes} bytes) exceeds delta limit ({max_bytes} bytes)")

    # Enumerate untracked non-ignored files only.
    untracked_res = _git(root, "ls-files", "--others", "--exclude-standard", "-z")
    if untracked_res.returncode != 0:
        raise RuntimeError(f"git ls-files --others failed (exit {untracked_res.returncode})")

    untracked_entries: list[dict[str, Any]] = []
    skipped_untracked: list[str] = []
    for raw_name in sorted(n for n in untracked_res.stdout.split(b"\0") if n):
        rel = os.fsdecode(raw_name).replace("\\", "/")
        if _is_excluded_untracked(rel):
            skipped_untracked.append(rel)
            continue
        source = _delta_source(root, rel)
        if source is None:
            continue
        target, st = source
        if not stat.S_ISREG(st.st_mode):
            skipped_untracked.append(rel)
            continue
        if st.st_size > max_file_bytes:
            raise ValueError(f"untracked file {rel} ({st.st_size} bytes) exceeds per-file delta cap ({max_file_bytes})")
        data = target.read_bytes()
        total_bytes += len(data)
        if total_bytes > max_bytes:
            raise ValueError(f"worktree delta exceeds total cap ({max_bytes} bytes) at {rel}")
        is_exec = bool(st.st_mode & 0o111) if os.name != "nt" else False
        untracked_entries.append({
            "path": rel,
            "executable": is_exec,
            "sha256": hashlib.sha256(data).hexdigest(),
            "data_b64": base64.b64encode(gzip.compress(data, compresslevel=6)).decode("ascii"),
        })

    # Stage explicitly requested reviewed cohort/manifest JSONs under cache/ (never jars/secrets/binaries).
    staged_plans: list[dict[str, Any]] = []
    seen_staged: set[str] = set()
    for raw_rel in extra_stage_paths or ():
        norm = str(raw_rel).replace("\\", "/")
        while norm.startswith("./"):
            norm = norm[2:]
        if norm in seen_staged or not _is_safe_staged_plan(norm):
            continue
        source = _delta_source(root, norm, explicit=True)
        if source is None:
            continue
        target, st = source
        if not stat.S_ISREG(st.st_mode) or st.st_size > DEFAULT_MAX_PLAN_BYTES:
            continue
        data = target.read_bytes()
        total_bytes += len(data)
        if total_bytes > max_bytes:
            raise ValueError(f"worktree delta exceeds total cap ({max_bytes} bytes) at staged plan {norm}")
        seen_staged.add(norm)
        staged_plans.append({
            "path": norm,
            "sha256": hashlib.sha256(data).hexdigest(),
            "data_b64": base64.b64encode(gzip.compress(data, compresslevel=6)).decode("ascii"),
        })

    # Record initialized submodule HEAD commits and any dirty tracked submodule diffs.
    submodules: dict[str, str] = {}
    submodule_diffs: dict[str, dict[str, Any]] = {}
    stage_res = _git(root, "ls-files", "--stage", "-z")
    if stage_res.returncode == 0:
        for rec in stage_res.stdout.split(b"\0"):
            if not rec:
                continue
            meta, name_b = rec.split(b"\t", 1)
            parts = meta.split()
            if parts and parts[0] == b"160000":
                sub_rel = os.fsdecode(name_b).replace("\\", "/")
                sub_dir = root / sub_rel
                if (sub_dir / ".git").exists():
                    sub_head = _git(sub_dir, "rev-parse", "--verify", "HEAD")
                    if sub_head.returncode == 0:
                        submodules[sub_rel] = sub_head.stdout.decode("ascii").strip()
                    sub_diff = _git(sub_dir, "diff", "--binary", "HEAD")
                    if sub_diff.returncode == 0 and sub_diff.stdout:
                        s_bytes = sub_diff.stdout
                        total_bytes += len(s_bytes)
                        if total_bytes > max_bytes:
                            raise ValueError(f"submodule diff {sub_rel} exceeds delta cap ({max_bytes} bytes)")
                        submodule_diffs[sub_rel] = {
                            "diff_sha256": hashlib.sha256(s_bytes).hexdigest(),
                            "diff_bytes": len(s_bytes),
                            "diff_gz_b64": base64.b64encode(gzip.compress(s_bytes, compresslevel=6)).decode("ascii"),
                        }

    diff_gz = gzip.compress(diff_bytes, compresslevel=6) if diff_bytes else b""
    payload = {
        "schema": 1,
        "base_commit": head,
        "input_sig": input_sig,
        "diff_sha256": hashlib.sha256(diff_bytes).hexdigest(),
        "diff_bytes": len(diff_bytes),
        "diff_gz_b64": base64.b64encode(diff_gz).decode("ascii"),
        "untracked": untracked_entries,
        "staged_plans": staged_plans,
        "skipped_untracked_count": len(skipped_untracked),
        "submodules": submodules,
        "submodule_diffs": submodule_diffs,
        "uncompressed_bytes": total_bytes,
    }
    encoded_size = len(json.dumps(payload, separators=(",", ":")).encode("utf-8"))
    payload["wire_bytes"] = encoded_size
    return payload


def _bounded_delta_payload(encoded, limit: int, label: str) -> bytes:
    """Materialize at most the expanded default delta budget plus one byte."""
    with gzip.GzipFile(fileobj=io.BytesIO(base64.b64decode(encoded)), mode="rb") as archive:
        data = archive.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"expanded delta exceeds byte limit: {label}")
    return data


def apply_delta(worktree_dir: Path | str, delta: dict[str, Any]) -> dict[str, Any]:
    """Apply a packed delta onto an ephemeral worktree checked out at `base_commit`."""
    if not isinstance(delta, dict) or delta.get("schema") != 1:
        raise ValueError("unsupported delta schema")
    wt = Path(worktree_dir).resolve(strict=True)
    head_res = _git(wt, "rev-parse", "--verify", "HEAD")
    if head_res.returncode != 0:
        raise RuntimeError("target worktree is not a valid Git checkout")
    actual_head = head_res.stdout.decode("ascii").strip()
    if actual_head != delta["base_commit"]:
        raise ValueError(f"worktree HEAD {actual_head} does not match delta base_commit {delta['base_commit']}")

    # The production sender uses the default root/submodule, per-file and
    # staged-plan budget. Check actual expanded bytes at the receiver too.
    # This does not bound encoded input or the effects of a Git patch.
    diff_gz_b64 = delta.get("diff_gz_b64") or ""
    diff_bytes = (_bounded_delta_payload(diff_gz_b64, DEFAULT_MAX_DELTA_BYTES, "root diff")
                  if diff_gz_b64 else b"")
    total = len(diff_bytes)
    if hashlib.sha256(diff_bytes).hexdigest() != delta.get("diff_sha256"):
        raise ValueError("delta diff SHA-256 mismatch")

    if diff_bytes:
        apply_res = _git(wt, "apply", "--binary", "--whitespace=nowarn", input_bytes=diff_bytes)
        if apply_res.returncode != 0:
            raise RuntimeError(
                f"git apply failed on remote worktree (exit {apply_res.returncode}): "
                f"{apply_res.stderr.decode(errors='replace')[:500]}"
            )

    written = 0
    for entry in delta.get("untracked", ()):
        rel = entry["path"]
        if _is_excluded_untracked(rel):
            raise ValueError(f"refusing excluded untracked file in delta: {rel}")
        dest = _write_destination(wt, rel, context="delta", single_link=True)
        limit = min(DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_DELTA_BYTES - total)
        data = _bounded_delta_payload(entry["data_b64"], limit, f"untracked file {rel}")
        if hashlib.sha256(data).hexdigest() != entry["sha256"]:
            raise ValueError(f"untracked file SHA-256 mismatch: {rel}")
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
        if entry.get("executable") and os.name != "nt":
            dest.chmod(0o755)
        total += len(data)
        written += 1

    staged_written = 0
    for entry in delta.get("staged_plans", ()):
        rel = entry["path"]
        if not _is_safe_staged_plan(rel):
            raise ValueError(f"refusing unsafe staged plan path in delta: {rel}")
        dest = _write_destination(wt, rel, context="staged plan", single_link=True)
        limit = min(DEFAULT_MAX_PLAN_BYTES, DEFAULT_MAX_DELTA_BYTES - total)
        data = _bounded_delta_payload(entry["data_b64"], limit, f"staged plan {rel}")
        if hashlib.sha256(data).hexdigest() != entry["sha256"]:
            raise ValueError(f"staged plan SHA-256 mismatch: {rel}")
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
        total += len(data)
        staged_written += 1

    sub_applied = 0
    for sub_rel, sdiff in (delta.get("submodule_diffs") or {}).items():
        sub_dir = wt / _validate_rel_path(sub_rel)
        if not (sub_dir / ".git").exists():
            continue
        s_gz = sdiff.get("diff_gz_b64") or ""
        s_bytes = (_bounded_delta_payload(s_gz, DEFAULT_MAX_DELTA_BYTES - total, f"submodule diff {sub_rel}")
                   if s_gz else b"")
        if hashlib.sha256(s_bytes).hexdigest() != sdiff.get("diff_sha256"):
            raise ValueError(f"submodule diff SHA-256 mismatch: {sub_rel}")
        if s_bytes:
            res = _git(sub_dir, "apply", "--binary", "--whitespace=nowarn", input_bytes=s_bytes)
            if res.returncode != 0:
                raise RuntimeError(
                    f"git apply failed on submodule {sub_rel}: {res.stderr.decode(errors='replace')[:400]}"
                )
            sub_applied += 1
        total += len(s_bytes)

    return {
        "base_commit": actual_head,
        "applied_diff_bytes": len(diff_bytes),
        "untracked_written": written,
        "staged_plans_written": staged_written,
        "submodule_diffs_applied": sub_applied,
    }


_SCOPED_PHASE_PREFIX = "MMC_SCOPED_PHASE_V1 "
_SCOPED_PHASE_MAX_LINE = 1024
_SCOPED_PHASE_MAX_STREAM = 256 << 10


class _ScopedPhaseFrames:
    """Bounded incremental projection of explicitly emitted metadata frames."""

    def __init__(self, job, sandbox, process, intent_sha256, phases):
        name = self._NAME
        matches = self._matches
        if (
            not matches(job, r"[a-z0-9][a-z0-9-]{0,127}")
            or not matches(sandbox, r"sb-[A-Za-z0-9]{1,64}")
            or not matches(process, r"ex-[A-Za-z0-9]{1,64}")
            or not matches(intent_sha256, r"[0-9a-f]{64}")
            or not isinstance(phases, (tuple, list)) or not 1 <= len(phases) <= 128
            or any(not matches(phase, name) for phase in phases)
            or len(set(phases)) != len(phases)
        ):
            raise ValueError("invalid scoped phase authority")
        self.order = {phase: index for index, phase in enumerate(phases, 1)}
        self.identity = dict(job=job, sandbox=sandbox, process=process, intent_sha256=intent_sha256)
        self.pending = ""
        self.discard = False
        self.last = 0
        self.active = None
        self.stream_bytes = 0

    _NAME = r"[a-z0-9][a-z0-9-]{0,95}"

    @staticmethod
    def _matches(value, pattern):
        return isinstance(value, str) and re.fullmatch(pattern, value) is not None

    @staticmethod
    def _unique_object(pairs):
        obj = {}
        for key, value in pairs:
            if key in obj:
                raise ValueError("duplicate scoped phase key")
            obj[key] = value
        return obj

    @staticmethod
    def _reject_constant(_value):
        raise ValueError("invalid scoped phase number")

    @classmethod
    def _log_pin(cls, value):
        return (
            isinstance(value, dict) and set(value) == {"bytes", "sha256"}
            and type(value["bytes"]) is int and 0 <= value["bytes"] < 1 << 63
            and cls._matches(value["sha256"], r"[0-9a-f]{64}")
            and (value["bytes"] != 0 or value["sha256"] == hashlib.sha256(b"").hexdigest())
        )

    def feed(self, chunk):
        if not isinstance(chunk, str):
            raise ValueError("scoped phase stream is not text")
        # Bound by UTF-8 bytes, including unrelated output. Do not retain whole
        # stdout or interpret an incomplete line on EOF/timeout.
        if len(chunk) > _SCOPED_PHASE_MAX_STREAM - self.stream_bytes:
            raise OverflowError("scoped phase stream exceeds bound")
        self.stream_bytes += len(chunk.encode("utf-8"))
        if self.stream_bytes > _SCOPED_PHASE_MAX_STREAM:
            raise OverflowError("scoped phase stream exceeds bound")
        while chunk:
            part, newline, chunk = chunk.partition("\n")
            if self.discard:
                self.discard = not newline
                continue
            if len(self.pending) + len(part) > _SCOPED_PHASE_MAX_LINE:
                if (self.pending + part[:len(_SCOPED_PHASE_PREFIX)]).startswith(_SCOPED_PHASE_PREFIX):
                    raise ValueError("scoped phase frame exceeds bound")
                self.pending = ""
                self.discard = not newline
                continue
            self.pending += part
            if not newline:
                continue
            line, self.pending = self.pending, ""
            if line.startswith(_SCOPED_PHASE_PREFIX):
                yield self._frame(line)

    def _frame(self, line):
        try:
            if not line.isascii():
                raise ValueError("non-ASCII frame")
            row = json.loads(
                line[len(_SCOPED_PHASE_PREFIX):],
                object_pairs_hook=self._unique_object, parse_constant=self._reject_constant,
            )
        except (ValueError, RecursionError):
            raise ValueError("invalid scoped phase JSON") from None
        if not isinstance(row, dict):
            raise ValueError("invalid scoped phase frame")
        name, event = row.get("name"), row.get("event")
        if not self._matches(name, self._NAME) or name not in self.order:
            raise ValueError("scoped phase not in reviewed plan")
        index = self.order[name]
        receipt = {
            "schema": "mmc-scoped-phase-progress-v1", **self.identity,
            "phase": name, "phase_index": index, "event": event,
            "diagnostic_only": True, "raw_logs_durably_verified": False,
            "terminal_verified": False, "qualification": False,
        }
        if event == "start":
            if set(row) != {"name", "event"} or self.active is not None or index <= self.last:
                raise ValueError("invalid scoped phase start order")
            self.active = index
        elif event == "completed":
            if (
                set(row) != {"name", "event", "rc", "seconds", "stdout", "stderr"}
                or self.active != index or type(row["rc"]) is not int or not -255 <= row["rc"] <= 255
                or type(row["seconds"]) not in (int, float) or not 0 <= row["seconds"] <= 86400
                or not self._log_pin(row["stdout"]) or not self._log_pin(row["stderr"])
            ):
                raise ValueError("invalid scoped phase completion")
            receipt.update(rc=row["rc"], seconds=row["seconds"],
                           stdout=row["stdout"], stderr=row["stderr"])
            self.last, self.active = index, None
        else:
            raise ValueError("invalid scoped phase event")
        return f"phase-progress-{index:03d}-{event}.json", receipt


async def read_scoped_phase_progress(
    stream, *, job: str, sandbox: str, process: str, intent_sha256: str,
    phases: tuple[str, ...] | list[str], timeout_seconds: float,
) -> dict[str, Any]:
    """Best-effort snapshot of an already authenticated named process stdout.

    Use only in an existing bounded status invocation, outside the admission
    lock, with the independently reviewed intent/ordered phases and original
    recovered process's text stream. Only an increasing observed subset of
    the reviewed phases is emitted; skipped/unseen steps are not inferred.
    No exec, wait, poll, filesystem read,
    publication or assertion of job completion occurs here. The caller must
    publish only these fixed diagnostic names (compare exact prior receipts
    on replay, create missing exclusively) and retain the ordinary terminal
    and raw-log readback/admission gates separately.
    """
    import asyncio

    if type(timeout_seconds) not in (int, float) or not 0 < timeout_seconds <= 3:
        raise ValueError("invalid scoped phase status timeout")
    frames = _ScopedPhaseFrames(job, sandbox, process, intent_sha256, phases)
    receipts = []
    observation = "eof"
    chunks_seen = 0
    try:
        async with asyncio.timeout(timeout_seconds):
            async for chunk in stream:
                chunks_seen += 1
                if chunks_seen > 4096:
                    observation = "chunk-limit"
                    break
                receipts.extend(frames.feed(chunk))
    except TimeoutError:
        observation = "read-timeout"
    except OverflowError:
        observation = "byte-limit"
    except ValueError:
        observation = "invalid-frame"
    except Exception:
        # SDK failures are diagnostic-only; never expose arbitrary transport
        # exception text or conclude anything about the original job.
        observation = "stream-error"
    finally:
        try:
            async with asyncio.timeout(1):
                await stream.aclose()
            closed = True
        except Exception:
            closed = False
    return {
        "observation": observation, "reader_closed": closed,
        "receipts": receipts, "diagnostic_only": True,
        "raw_logs_durably_verified": False, "terminal_verified": False, "qualification": False,
    }


def _receipt_lstat(path: Path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    if getattr(info, "st_file_attributes", 0) & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0):
        return None
    return info


def read_exact_receipt(
    root: Path | str, relative: str, *, expected_bytes: int,
    expected_sha256: str, max_bytes: int,
) -> bytes:
    """Read a caller-pinned complete local receipt, never a tail or an inferred pin.

    The caller must independently establish the trusted root, relative receipt
    path and expected metadata. The explicit byte budget may permit a pinned
    empty stderr or a larger exact source receipt; neither is implicitly
    selected or authorized by this reader. The existing receipt collector and
    remote metadata comparison are separate contracts.
    """
    if (
        type(expected_bytes) is not int or type(max_bytes) is not int
        or not 0 <= expected_bytes <= max_bytes <= DEFAULT_MAX_RECEIPT_BYTES
        or not isinstance(expected_sha256, str)
        or re.fullmatch(r"[0-9a-f]{64}", expected_sha256) is None
    ):
        raise ValueError("invalid exact receipt byte/hash pin")
    if (
        not isinstance(relative, str) or "\\" in relative
        or any(ord(ch) < 32 or ord(ch) == 127 for ch in relative)
    ):
        raise ValueError("invalid exact receipt relative path")
    rel = _validate_rel_path(relative)
    if any(part.endswith((" ", ".")) for part in rel.parts):
        raise ValueError("aliased exact receipt relative path")

    root = Path(root)
    path = root / rel
    directories = [root, *root.parents]
    directories.extend(p for p in path.parents if p != root and root in p.parents)

    def directory_identity(directory: Path):
        info = _receipt_lstat(directory)
        if info is None or not stat.S_ISDIR(info.st_mode) or not info.st_ino:
            raise ValueError("exact receipt directory is not canonical and ordinary")
        return info.st_dev, info.st_ino, info.st_mode

    def file_identity(info):
        if (
            info is None or not stat.S_ISREG(info.st_mode)
            or info.st_nlink != 1 or not info.st_ino
            or info.st_size != expected_bytes
        ):
            raise ValueError("exact receipt is not an ordinary pinned-size file")
        return (
            info.st_dev, info.st_ino, info.st_mode, info.st_nlink,
            info.st_size, info.st_mtime_ns, info.st_ctime_ns,
            getattr(info, "st_birthtime_ns", None) if _RECEIPT_WINDOWS else None,
        )

    def same_opened_file(by_path, by_fd):
        if by_path == by_fd:
            return True
        # CPython on Windows can report birth time through lstat and change
        # time through fstat (python/cpython#157671). Only permit this exact
        # cross-API distinction when both expose matching nonzero birth time.
        # Each API must still retain its complete identity during the read.
        birth = by_path[7]
        return (
            _RECEIPT_WINDOWS and type(birth) is int and birth != 0
            and by_path[6] == birth and by_fd[7] == birth
            and by_path[:6] == by_fd[:6]
        )

    try:
        if not root.is_absolute() or str(root.resolve(strict=True)) != str(root):
            raise ValueError("exact receipt root is not canonical")
        directory_pins = [directory_identity(p) for p in directories]
        identity = file_identity(_receipt_lstat(path))
        if str(path.resolve(strict=True)) != str(path):
            raise ValueError("exact receipt path is not canonical")

        # Bind the read to one descriptor and reject stable aliases, size and
        # identity changes. This is not a general concurrent filesystem sandbox.
        flags = (
            os.O_RDONLY | getattr(os, "O_BINARY", 0)
            | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
        )
        fd = os.open(path, flags)
        try:
            with os.fdopen(fd, "rb", closefd=False) as stream:
                opened_identity = file_identity(os.fstat(fd))
                if not same_opened_file(identity, opened_identity):
                    raise ValueError("exact receipt identity changed before read")
                raw = stream.read(expected_bytes + 1)
                if file_identity(os.fstat(fd)) != opened_identity:
                    raise ValueError("exact receipt identity changed during read")
        finally:
            os.close(fd)

        if (
            file_identity(_receipt_lstat(path)) != identity
            or [directory_identity(p) for p in directories] != directory_pins
            or str(path.resolve(strict=True)) != str(path)
        ):
            raise ValueError("exact receipt path identity changed during read")
    except (OSError, RuntimeError) as exc:
        raise ValueError("exact receipt could not be read from its pinned path") from exc

    if len(raw) != expected_bytes or hashlib.sha256(raw).hexdigest() != expected_sha256:
        raise ValueError("exact receipt content pin mismatch")
    return raw


def _receipt_files(root: Path, prefix: str):
    # The resolved worktree is the custody boundary. Never enumerate a
    # linked/reparse ancestor or child directory or read an aliased leaf.
    # These are stable-path checks, not concurrent replacement protection.
    base = root
    for part in Path(prefix).parts:
        base = base / part
        info = _receipt_lstat(base)
        if info is None or not stat.S_ISDIR(info.st_mode):
            return
    pending = [base]
    while pending:
        for path in pending.pop().iterdir():
            info = _receipt_lstat(path)
            if info is None:
                continue
            if stat.S_ISDIR(info.st_mode):
                pending.append(path)
            elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
                yield path, info


def snapshot_receipt_mtimes(worktree_dir: Path | str) -> dict[str, tuple[int, int]]:
    """Record existing ordinary receipt file (size, mtime_ns) before running a remote command."""
    wt = Path(worktree_dir).resolve()
    snap: dict[str, tuple[int, int]] = {}
    for prefix in _ALLOWED_RECEIPT_PREFIXES:
        for path, st in _receipt_files(wt, prefix):
            rel = path.relative_to(wt).as_posix()
            snap[rel] = (st.st_size, st.st_mtime_ns)
    return snap


def _is_collectible_receipt(rel_posix: str) -> bool:
    if not any(rel_posix.startswith(p) for p in _ALLOWED_RECEIPT_PREFIXES):
        return False
    name = rel_posix.rsplit("/", 1)[-1]
    if name in _RECEIPT_JSON_NAMES or name.endswith((".result.json", ".start.json")):
        return True
    if name.endswith(".log"):
        return True
    return False


def _read_receipt(path: Path, *, log: bool, remaining: int, tail: int):
    # Read the chosen bytes from one descriptor. Size and offsets are for
    # this stable file, and the read itself never exceeds the given budget
    # (one extra byte for a non-log overflow check). This is not a promise
    # about concurrent replacement, growth, or all process memory.
    with path.open("rb") as stream:
        size = stream.seek(0, os.SEEK_END)
        wanted = min(size, tail) if log else size
        if wanted > remaining:
            return None
        stream.seek(size - wanted, os.SEEK_SET)
        raw = stream.read(wanted if log else remaining + 1)
    if len(raw) > remaining:
        return None
    return raw, log and wanted < size


def collect_receipts_with_stats(
    worktree_dir: Path | str,
    before_snapshot: dict[str, tuple[int, int]] | None = None,
    *,
    max_total_bytes: int = DEFAULT_MAX_RECEIPT_BYTES,
    max_log_tail_bytes: int = DEFAULT_MAX_LOG_TAIL_BYTES,
) -> tuple[list[dict[str, Any]], int]:
    """Collect new/updated receipt JSON and bounded log tails, returning (receipts, dropped_count)."""
    if any(type(limit) is not int or limit < 0 for limit in (max_total_bytes, max_log_tail_bytes)):
        raise ValueError("receipt byte limits must be nonnegative integers")
    wt = Path(worktree_dir).resolve()
    before = before_snapshot or {}
    receipts: list[dict[str, Any]] = []
    dropped = 0
    total = 0

    for prefix in _ALLOWED_RECEIPT_PREFIXES:
        for path, st in sorted(_receipt_files(wt, prefix), key=lambda row: row[0]):
            rel = path.relative_to(wt).as_posix()
            if not _is_collectible_receipt(rel):
                continue
            if before.get(rel) == (st.st_size, st.st_mtime_ns):
                continue
            result = _read_receipt(path, log=rel.endswith(".log"),
                                   remaining=max_total_bytes - total, tail=max_log_tail_bytes)
            if result is None:
                dropped += 1
                continue
            raw, truncated = result
            total += len(raw)
            receipts.append({
                "path": rel,
                "sha256": hashlib.sha256(raw).hexdigest(),
                "truncated": truncated,
                "data_b64": base64.b64encode(gzip.compress(raw, compresslevel=6)).decode("ascii"),
            })
    return receipts, dropped


def collect_receipts(
    worktree_dir: Path | str,
    before_snapshot: dict[str, tuple[int, int]] | None = None,
    *,
    max_total_bytes: int = DEFAULT_MAX_RECEIPT_BYTES,
    max_log_tail_bytes: int = DEFAULT_MAX_LOG_TAIL_BYTES,
) -> list[dict[str, Any]]:
    """Collect new/updated receipt JSON and bounded log tails produced during remote execution."""
    receipts, _ = collect_receipts_with_stats(
        worktree_dir, before_snapshot,
        max_total_bytes=max_total_bytes, max_log_tail_bytes=max_log_tail_bytes,
    )
    return receipts


def _write_destination(root: Path, rel: str, *, context: str, single_link: bool) -> Path:
    relative = _validate_rel_path(rel)
    # Walk outward from the selected root before any decoding or mutation.
    # In particular, Windows directory junctions need not be symbolic links.
    # Missing children of a verified directory may be created normally.
    # This checks stable paths, not concurrent replacement.
    candidate = root
    for index, part in enumerate(relative.parts):
        candidate = candidate / part
        try:
            info = candidate.lstat()
        except FileNotFoundError:
            break
        reparse = getattr(info, "st_file_attributes", 0) & getattr(
            stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
        if reparse or stat.S_ISLNK(info.st_mode):
            raise ValueError(f"symlink or reparse in {context} path: {rel}")
        leaf = index == len(relative.parts) - 1
        if not leaf and not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"non-directory in {context} path: {rel}")
        if leaf and not stat.S_ISREG(info.st_mode):
            raise ValueError(f"nonregular {context} destination: {rel}")
        if leaf and single_link and info.st_nlink != 1:
            # Direct write_bytes would modify every alias. The atomic
            # receipt name replacement below does not write that inode.
            raise ValueError(f"multiply-linked {context} destination: {rel}")
    return root / relative


def writeback_receipts(local_checkout_root: Path | str, receipts: list[dict[str, Any]]) -> list[str]:
    """Atomically write validated remote receipt files into the caller's local `run/` tree."""
    root = Path(local_checkout_root).resolve(strict=True)
    written: list[str] = []
    total = 0
    for entry in receipts or ():
        rel = str(entry.get("path", "")).replace("\\", "/")
        if not _is_collectible_receipt(rel):
            raise ValueError(f"refusing remote writeback outside allowed receipt paths: {rel}")
        dest = _write_destination(root, rel, context="local receipt writeback", single_link=False)
        # Match the worker's default expanded-byte contract locally: a
        # returned entry is not yet trusted just because it has a digest.
        # Bound the materialized bytes, not the encoded response itself.
        remaining = DEFAULT_MAX_RECEIPT_BYTES - total
        limit = min(remaining, DEFAULT_MAX_LOG_TAIL_BYTES) if rel.endswith(".log") else remaining
        with gzip.GzipFile(fileobj=io.BytesIO(base64.b64decode(entry["data_b64"])), mode="rb") as archive:
            data = archive.read(limit + 1)
        if len(data) > limit:
            raise ValueError(f"expanded receipt exceeds writeback byte limit: {rel}")
        if hashlib.sha256(data).hexdigest() != entry.get("sha256"):
            raise ValueError(f"receipt SHA-256 mismatch on writeback: {rel}")
        dest.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp_name = tempfile.mkstemp(prefix=".rcpt-", dir=dest.parent)
        tmp_path = Path(tmp_name)
        try:
            with os.fdopen(fd, "wb") as f:
                f.write(data)
            os.replace(tmp_path, dest)
        finally:
            tmp_path.unlink(missing_ok=True)
        total += len(data)
        written.append(rel)
    return written
