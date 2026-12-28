"""Read-only Windows host/package handoff check from the repository root.

Usage: python scripts/verify_runtime_receipt.py handoff.json --base origin/main
The input receipt is an independently accepted digest record, not an attestation.
Host receipt fields: root, engine (engine/pumpkin gitlink), api, path, host, bot. Optional packages:
[{"mod":"slug","root":"build commit","tree":"mod tree","api":"SDK tree","engine":"gitlink",
  "path":"target/mods-name/slug.mmc","sha256":"archive digest","dll_sha256":"DLL digest",
  "id":"declared mod ID","version":"mod version","abi":1}].
Relative files stay in this checkout's target; an external package needs an
explicit --approved-package file. Run in the host artifact owner's
checkout. Launch from the verified versioned path, never rotating Cargo output.
The checker separately verifies the mode-160000 engine/pumpkin gitlink and
reports the mode-040000 engine source tree. Rerun on host-affecting base changes.

JSON phase artifact_preflight: ready (exit 0), stale_inputs (exit 1), or
blocked (exit 2). Gameplay is always not_run. Report setup timeouts and
gameplay failures separately. No fetching, launching, or runtime claim.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
from zipfile import BadZipFile, ZipFile


HOST_DIR = re.compile(r"host-(?:history-)?[0-9a-f]{8,40}")
MOD_DIR = re.compile(r"mods-[a-z0-9][a-z0-9-]*")
DOC_NAMES = {"AGENTS.md", "CLAUDE.md", "GEMINI.md", "README.md",
             "DESIGN.md", "PRODUCT.md", "CONTRIBUTING.md", "CODE_OF_CONDUCT.md"}


# These exact tools do not feed Cargo, the runtime resource pack, or the boot
# runner. Unknown scripts remain fail-closed. Importer changes can still affect
# generated package/fixture inputs and are reported for package review.
AUDITED_AUXILIARY_PATHS = {
    "scripts/ReadPortHooks.java",
    "scripts/ReadRegistrations.java",
    "scripts/verify_runtime_receipt.py",
    "scripts/test_verify_runtime_receipt.py",
}


def git_environment():
    # A digest receipt must read this checkout's actual Git objects, not
    # ambient repository/config overrides or a local replacement view.
    env = {key: value for key, value in os.environ.items()
           if not key.upper().startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
               GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1",
               GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0",
               GIT_ALLOW_PROTOCOL="")
    return env


def git(root, *args):
    return subprocess.check_output(["git", "--no-replace-objects", *args],
                                   cwd=root, env=git_environment()).decode("utf-8")


def note_changes(paths, *, host):
    docs, relevant, scoped, qa, outputs = [], [], [], [], []
    for path in paths:
        if (path.startswith("tests/fixtures/port-import/")
                or re.match(r"mods/[^/]+/resources/", path)):
            outputs.append(path)
        if path in DOC_NAMES or (path.startswith("docs/") and path.endswith(".md")):
            docs.append(path)
        elif host and path.startswith("mods/"):
            scoped.append(path)
        elif (path in AUDITED_AUXILIARY_PATHS
              or path.startswith(("tests/", "scripts/port_", "scripts/test_port_"))):
            qa.append(path)
        else:
            relevant.append(path)
    return {"docs": sorted(docs), "runtime_or_unclassified": sorted(relevant),
            "separately_packaged_mods": sorted(scoped), "qa_and_importer": sorted(qa),
            "package_or_fixture_outputs": sorted(outputs)}


def plain_artifact(path):
    # Stable local path custody before a read, not a concurrent replacement
    # guarantee. A path-only approval cannot distinguish an extra hardlink.
    info = path.lstat()
    reparse = getattr(info, "st_file_attributes", 0) & getattr(
        stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
    if reparse or not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise ValueError(f"artifact must be a regular single-link file: {path}")
    return path


def artifact_path(root, rel, *, host):
    posix = Path(rel)
    parts = posix.parts
    policy = HOST_DIR if host else MOD_DIR
    if (len(parts) != 3 or parts[0] != "target" or not policy.fullmatch(parts[1])
            or not (parts[2] in {"pack-dev.exe", "moddedmc-bot.exe"} if host
                    else re.fullmatch(r"[a-z0-9-]+\.mmc", parts[2]))):
        raise ValueError(f"mutable or unapproved artifact location: {rel}")
    candidate = root / posix
    if candidate.resolve(strict=True) != candidate:
        raise ValueError(f"redirected artifact location: {rel}")
    return plain_artifact(candidate)


def digest(root, path, expected, *, host):
    if not re.fullmatch(r"[0-9a-fA-F]{64}", expected):
        raise ValueError(f"invalid expected SHA-256 for {path}")
    with artifact_path(root, path, host=host).open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != expected.lower():
        raise ValueError(f"SHA-256 mismatch for {path}: {actual}")
    return actual


def package_identity(value):
    # Match the manifest's typed fields without Python's bool/int/float
    # equality or an unhandled non-object .get().
    if not isinstance(value, dict):
        raise ValueError("package identity must be a JSON object")
    ident = (value.get("id"), value.get("version"), value.get("abi"))
    if (not isinstance(ident[0], str) or not isinstance(ident[1], str)
            or type(ident[2]) is not int or not 0 <= ident[2] <= 0xFFFFFFFF):
        raise ValueError("package id/version/ABI must be strings and an unsigned 32-bit integer")
    return ident


def package_digest(value, label):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", value):
        raise ValueError(f"invalid expected {label} SHA-256")
    return value.lower()


def archive_receipt(path, pkg):
    want = package_identity(pkg)
    expected_archive = package_digest(pkg["sha256"], "package")
    expected_dll = package_digest(pkg["dll_sha256"], "embedded DLL")
    with path.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
        if actual != expected_archive:
            raise ValueError(f"package SHA-256 mismatch for {path}: {actual}")
        stream.seek(0)
        with ZipFile(stream) as archive:
            names = archive.namelist()
            if len(names) != len(set(names)):
                raise ValueError(f"duplicate archive member: {path}")
            meta = json.loads(archive.read("mod.json"), object_pairs_hook=unique_fields)
            got = package_identity(meta)
            if got != want:
                raise ValueError(f"package id/version/ABI mismatch for {path}: {got}")
            with archive.open("windows-x86_64.dll") as dll:
                dll_hash = hashlib.file_digest(dll, "sha256").hexdigest()
            if dll_hash != expected_dll:
                raise ValueError(f"embedded DLL SHA-256 mismatch for {path}: {dll_hash}")
    return {"sha256": actual, "dll_sha256": dll_hash, "entries": len(names),
            "id": got[0], "version": got[1], "abi": got[2]}


def package_path(root, name, approved):
    path = Path(name)
    if path.is_absolute():
        # Cross-owner reuse is explicit, one file at a time. No directory allowlist.
        canonical = path.resolve(strict=True)
        if path != canonical or canonical not in approved or path.suffix != ".mmc":
            raise ValueError(f"unapproved or redirected package: {name}")
        return plain_artifact(canonical)
    return artifact_path(root, name, host=False)


def object_id(root, ref):
    return git(root, "rev-parse", "--verify", "--end-of-options", ref).strip()


def unique_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON field: {key}")
        result[key] = value
    return result


def recorded_commit(root, ref):
    if not re.fullmatch(r"[0-9a-f]{40}", ref):
        raise ValueError("receipt build root must be a full Git commit SHA")
    return object_id(root, ref + "^{commit}")


def scope(root, old, new, *, host):
    paths = git(root, "diff", "--name-only", "-z", "--no-renames", "--ignore-submodules=none", old, new, "--")
    return note_changes(filter(None, paths.split("\0")), host=host)


def expect(root, ref, value):
    actual = object_id(root, ref)
    if actual != value:
        raise ValueError(f"Git fingerprint mismatch for {ref}: {actual}")


def engine_pin(root, ref):
    line = git(root, "ls-tree", ref, "--", "engine/pumpkin").strip()
    match = re.fullmatch(r"160000 commit ([0-9a-f]{40})\tengine/pumpkin", line)
    if not match:
        raise ValueError(f"no engine/pumpkin Git submodule pin at {ref}")
    return match[1]


def expect_engine(root, ref, value):
    actual = engine_pin(root, ref)
    if actual != value:
        raise ValueError(f"engine/pumpkin gitlink mismatch for {ref}: {actual}")


def check_engine_index(checkout):
    # A clean status alone can hide assume-unchanged, skip-worktree or
    # unresolved index entries. Require the ordinary visible tracked index.
    index = git(checkout, "-c", "core.fsmonitor=false", "ls-files", "-v", "--stage", "-z")
    if len(index) > 8 << 20 or (index and not index.endswith("\0")):
        raise ValueError("engine/pumpkin index cannot be safely reviewed")
    for record in index.split("\0")[:-1]:
        metadata, sep, name = record.partition("\t")
        fields = metadata.split(" ")
        if (not sep or not name or len(fields) != 4 or fields[0] != "H" or fields[3] != "0"
                or fields[1] not in ("100644", "100755", "120000", "160000")):
            raise ValueError("engine/pumpkin index has hidden or unresolved tracked paths")
        # The pinned engine has no nested gitlinks. A nested checkout would
        # have its own effective filter config; do not let status traverse it.
        if fields[1] == "160000":
            raise ValueError("engine/pumpkin nested submodule needs review")


def check_engine_filters(checkout):
    # Index refresh during status can execute a local clean/process filter.
    # Check the effective local/worktree config first; only a clean no-match
    # result is accepted. This assumes a stable, trusted checkout, not an
    # arbitrary repository configuration sandbox.
    filters = subprocess.run(
        ["git", "--no-replace-objects", "-c", "core.fsmonitor=false",
         "config", "--includes", "--get-regexp", r"^filter\..*\.(clean|process)$"],
        cwd=checkout, env=git_environment(), capture_output=True,
    )
    if filters.returncode != 1 or filters.stdout or filters.stderr:
        raise ValueError("engine/pumpkin clean/process filters need review")


def checkout_engine(root):
    engine = root / "engine"
    checkout = engine / "pumpkin"
    # The caller's root is already canonical. Inspect each lexical directory
    # before following it or asking Git to read another checkout.
    for directory in (engine, checkout):
        info = directory.lstat()
        reparse = getattr(info, "st_file_attributes", 0) & getattr(
            stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
        if reparse or not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"engine/pumpkin checkout location is redirected or not a plain directory: {directory}")
    if checkout.resolve(strict=True) != checkout:
        raise ValueError("engine/pumpkin checkout location is redirected")
    top = Path(git(checkout, "rev-parse", "--show-toplevel").strip()).resolve()
    if checkout != top:
        raise ValueError("engine/pumpkin is not its own initialized Git checkout")
    actual = object_id(checkout, "HEAD")
    head = object_id(root, "HEAD")
    expect_engine(root, head, actual)
    check_engine_filters(checkout)
    check_engine_index(checkout)
    if git(checkout, "-c", "core.fsmonitor=false", "status", "--porcelain", "--untracked-files=normal"):
        raise ValueError("engine/pumpkin checkout is dirty")
    return {"root_head": head, "nested_head": actual}


def recorded_host_abi(root, ref):
    # Read the exact immutable selected host's API source, not today's base
    # or the package's claimed value. Only the known top-level literal and
    # its reviewed header shape are supported; this is not a Rust parser.
    source = git(root, "cat-file", "blob", f"{ref}:api/src/abi.rs")
    declarations = re.findall(r"\bconst\s+ABI_VERSION\b", source)
    values = list(re.finditer(
        r"^pub const ABI_VERSION: u32 = ([0-9]{1,10});\r?$", source, re.MULTILINE))
    if (len(declarations) != 1 or len(values) != 1
            or any(line.strip() and not line.lstrip().startswith("//")
                   and line != "use std::ffi::c_void;"
                   for line in source[:values[0].start()].splitlines())
            or int(values[0].group(1)) > 0xFFFFFFFF):
        raise ValueError("selected host API has no unique supported ABI_VERSION literal")
    return int(values[0].group(1))


def package_inputs_match(changes):
    # Generated assets or fixtures may depend on an importer change.
    return not (changes["runtime_or_unclassified"] or changes["qa_and_importer"]
                or changes["package_or_fixture_outputs"])


def verify(root, receipt, base, approved=()):
    # An explicitly malformed empty object/string must not silently
    # become an empty package list and yield a ready host-only receipt.
    if not isinstance(receipt, dict):
        raise ValueError("receipt must be a JSON object")
    package_receipts = receipt.get("packages", [])
    if not isinstance(package_receipts, list):
        raise ValueError("receipt packages must be a JSON array")
    old = recorded_commit(root, receipt["root"])
    new = object_id(root, base + "^{commit}")
    expect_engine(root, old, receipt["engine"])
    expect(root, f"{old}:api", receipt["api"])
    if package_receipts:
        abi = recorded_host_abi(root, old)
        for pkg in package_receipts:
            package_abi = package_identity(pkg)[2]
            if package_abi != abi:
                raise ValueError(f"package ABI {package_abi} does not match selected host ABI {abi}")
    checkout = checkout_engine(root)
    changes = scope(root, old, new, host=True)
    host = {"build": old, "changes": changes,
            "engine": engine_pin(root, new),
            "engine_tree": object_id(root, f"{new}:engine"),
            "api": object_id(root, f"{new}:api"),
            "sha256": {key: digest(root, f"{receipt['path']}/{name}", receipt[key],
                                   host=True)
                       for key, name in (("host", "pack-dev.exe"),
                                         ("bot", "moddedmc-bot.exe"))}}
    host["input_match"] = not changes["runtime_or_unclassified"]
    host["status"] = "host_compatible" if host["input_match"] else "host_inputs_need_review"
    packages = []
    for pkg in package_receipts:
        mod = pkg["mod"]
        if not re.fullmatch(r"[a-z0-9-]+", mod):
            raise ValueError(f"invalid mod slug: {mod}")
        build = recorded_commit(root, pkg["root"])
        expect(root, f"{build}:mods/{mod}", pkg["tree"])
        expect(root, f"{build}:api", pkg["api"])
        expect_engine(root, build, pkg["engine"])
        changes = scope(root, build, new, host=False)
        matches = package_inputs_match(changes)
        packages.append({"mod": mod, "build": build, "changes": changes,
                         "input_match": matches,
                         "status": "package_matches" if matches else "package_needs_review",
                         "tree": pkg["tree"], "engine": pkg["engine"], "api": pkg["api"],
                         "archive": archive_receipt(package_path(root, pkg["path"], approved), pkg)})
    return {"base": new, "checkout": checkout, "host": host, "packages": packages}


def preflight_outcome(result):
    matches = (result["host"]["input_match"]
               and all(item["input_match"] for item in result["packages"]))
    return (dict(result, phase="artifact_preflight", gameplay="not_run",
                 outcome="ready" if matches else "stale_inputs"),
            0 if matches else 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("receipt", help="JSON path or - for standard input")
    parser.add_argument("--approved-package", action="append", type=Path, default=[],
                        help="one explicitly approved absolute canonical .mmc path")
    parser.add_argument("--base", default="HEAD")
    args = parser.parse_args()
    root = Path.cwd().resolve()
    try:
        if Path(git(root, "rev-parse", "--show-toplevel").strip()).resolve() != root:
            raise ValueError("run from the repository root")
        raw = sys.stdin.read() if args.receipt == "-" else Path(args.receipt).read_text(encoding="utf-8-sig")
        result = verify(root, json.loads(raw, object_pairs_hook=unique_fields), args.base, args.approved_package)
    except (KeyError, TypeError, ValueError, OSError, BadZipFile, subprocess.CalledProcessError) as exc:
        result = {"phase": "artifact_preflight", "outcome": "blocked",
                  "reason": str(exc), "gameplay": "not_run"}
        print(json.dumps(result, indent=2, sort_keys=True))
        return 2
    result, code = preflight_outcome(result)
    print(json.dumps(result, indent=2, sort_keys=True))
    return code


if __name__ == "__main__":
    sys.exit(main())
