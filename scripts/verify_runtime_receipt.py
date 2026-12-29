"""Windows host/package handoff check and explicit pinned Linux common restore.

Usage: python scripts/verify_runtime_receipt.py handoff.json --base origin/main
Linux: python scripts/verify_runtime_receipt.py external-readback.json --linux-common-archive PRIVATE.tar --linux-common-destination NEW_PRIVATE_DIR
Remote Linux: use '-' instead of a local receipt, --linux-common-destination and all four explicit --linux-common-modal-* identity options.
The Linux restore mode verifies exact bytes and ELF compatibility; it never marks gameplay ready.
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


def check_engine_filters(checkout, *, label="engine/pumpkin"):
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
        raise ValueError(f"{label} clean/process filters need review")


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


# Exact actual producer + independently read-back common kit. Private constants
# allow inert synthetic fixtures in unit tests; CLI accepts no replacement pins.
_LINUX_COMMON_JOB = "common-v2-bot-00573a71-d067-r3"
_LINUX_COMMON_NAME = "common-v2-bot-00573a71-d067.tar"
_LINUX_COMMON_ARCHIVE = (109690880,"84673f187e131d98ecb135c682a950315730746b96cba6e370771343124508d1")
_LINUX_COMMON_SIDE = (98,"84e10e16b9ea1cd4acd6af3a94e06496dec123bd833a775486a31189d2b02b8d")
_LINUX_COMMON_MANIFEST = (12248,"c068e444a01ddb730b4641ab2ec79558b5160cbdd862f9c966589238641fc1e6")
_LINUX_COMMON_EXTERNAL = (12733,"927c9cce1c6c3807dfc53480c4193d08a4a4a2d4f0699c6d1e516a6846ca30c5")
_LINUX_COMMON_EXPECTED = {"pack-dev":(84950568,"c234dc30b26bd986f54e4046aad41dbf82e00615ab14960ef28b22f5e18afe70"),"moddedmc-harness":(9853920,"3497f59414ddc7bbd25299afa71eeb36fcdf133dc225f03adb2b2528b4316ef5"),"moddedmc-bot":(14864984,"2648d80e64349fc0d8af183aa26aded155636b1ffd8e028ce4e69e8c1949f36c")}


# Second actual producer, commissioned by an independent non-overwrite
# full private copy of the exact three files. New profile is explicit only;
# the historical kit remains the default. No current gameplay/cross-host claim.
_LINUX_COMMON_CURRENT = {
    "job": "mmc-backlog-common-cooking-v2-1416-dec28-a4",
    "name": "common-cooking-v2-1416-8619917.tar",
    "archive": (110100480, "9836652bd4e57b08b3dbb1ef7e3d0890b631d4bca84e92aa5088ac877483b4e0"),
    "side": (101, "f5003117d88104df38049c712f006720c88a380609e4b4c0a393ae971d476721"),
    "manifest": (17218, "5fcb075dd82a3480810f22d3899255a82d19d601d2fa00339e50e7332953df32"),
    "external": (17608, "5e517954bd2bef3f8a1b51b2ed347f5eda7ef65fc096f34e476b65b56f1d0fdd"),
    "terminal": (18483, "703ddb34c4e2e5d872a7418358a5e179675205a398614d5883c1149e0ceef833"),
    "expected": {
        "moddedmc-bot": (14870296, "aa102c674f91f96d053c5f4b18b1ea2b9e9ac7662f6ec841f6c474ec3c71cefc"),
        "moddedmc-harness": (9853104, "ac67b2b2316699bbc2f8eb4731f2a31c6cfa27d9351a969c32101874d04bef88"),
        "pack-dev": (85354568, "6f4f6e261e4e97640a3ae430bf54f13b43746bfc21392e851fec84c5161a418e"),
    },
    "source_head": "315f324a156e35c3c06831c638caa9a215326388",
    "compiled_tree": "c5e48bd5433fed726991769da5226ac61b2d0d3f",
    "source_custody": (1190, 21867787, "eaaa067792f55b06f4f7772f867e7ee56ea29146fb749375e83582f78d8b45c0", "d77f1172f7e2035c1a2086cdbe3cc83bdedf534bce918904f7251b0fd7c7b343"),
    "owner": "8619917b0f2ba9c49119889b81b03e6a001c09d1",
    "owner_tree": "3370f48fdd2711d3822d6b84e53e3bf18ba9e18c",
    "owner_custody": (4238, 125737697, "4cdad7616f43aae6ad9477f75b936c34b04d8e5b5af26053d596d81498e52ff9", "d8fc84052fbd3b4291b82815667020c032c11af2b26c1e394458f8becaddc6b4"),
    "native_server": (64187408, "20079a472e74225dc17f924ae69eb7710b372f58", "ca9ff6a1b27e603d4abb3660eb00884019675471f8cfe99a4f4659d2c79ffa96"),
    "external_status": "DURABLE_CURRENT_COMMON_PREBUILT_SAME_IMAGE_COMPATIBLE_PRODUCT_QUALIFICATION_PENDING",
    "cross_host_status": "not-yet-proven for another runtime; actual product qualification required",
    "stages": (
        "rust-version",
        "cargo-version",
        "rustfmt-version",
        "clippy-version",
        "pinned-toolchain-components",
        "readelf-version",
        "root-api-strict",
        "moddedmc-host-fmt",
        "moddedmc-host-check",
        "moddedmc-host-clippy",
        "moddedmc-bot-fmt",
        "moddedmc-bot-check",
        "moddedmc-bot-clippy",
        "host-actual-current-unit-regressions",
        "bot-current-target-unit-regressions",
        "common-bot-optimized-build",
        "pack-dev-actual-elf-runtime-requirements",
        "pack-dev-actual-loader-verify",
        "pack-dev-actual-loader-list",
        "moddedmc-harness-actual-elf-runtime-requirements",
        "moddedmc-harness-actual-loader-verify",
        "moddedmc-harness-actual-loader-list",
        "moddedmc-bot-actual-elf-runtime-requirements",
        "moddedmc-bot-actual-loader-verify",
        "moddedmc-bot-actual-loader-list",
    ),
    "remote_volume": "mmc-stock-assets",
    "remote_prefix": "common-prebuilt/common-cooking-v2-1416-8619917/",
    "remote_external": "common-prebuilt/common-cooking-v2-1416-8619917/terminal-external-readback.json",
}


def _linux_common_profile(kit):
    if kit is None:
        prefix = "recovery-jobs/" + _LINUX_COMMON_JOB + "/"
        return {
            "job": _LINUX_COMMON_JOB, "name": _LINUX_COMMON_NAME, "archive": _LINUX_COMMON_ARCHIVE,
            "side": _LINUX_COMMON_SIDE, "manifest": _LINUX_COMMON_MANIFEST,
            "external": _LINUX_COMMON_EXTERNAL, "expected": _LINUX_COMMON_EXPECTED,
            "compiled_tree": "08e1bf2cbe2c170d7a6175c287c82112710d5f6f",
            "owner": "d06740ebd2739f98afb125ea2f076abf1cb89037",
            "external_status": "DURABLE_COMMON_PREBUILT_AWAIT_COLAB_CROSS_HOST_QUALIFICATION",
            "stages": None, "remote_volume": None, "remote_prefix": prefix + _LINUX_COMMON_JOB + "/",
            "remote_external": prefix + "sandbox-terminal-external-readback.json",
        }
    if kit != _LINUX_COMMON_CURRENT["job"]:
        raise ValueError("unknown explicit Linux common kit")
    return _LINUX_COMMON_CURRENT


def _verify_current_common_producer(profile, manifest, external):
    """Additional exact actual A4 source/stage/readback continuity for the explicit second kit."""
    source, owner, candidate = manifest["source"], manifest["owner"], external["candidate"]
    assert manifest["schema"] == 1
    assert source["head"] == source["cofit"] == profile["source_head"]
    assert source["head_tree"] == source["cofit_tree"] == profile["compiled_tree"]
    assert tuple(source[key] for key in ("rows", "bytes", "selected_metadata_sha256",
                                        "selected_manifest_sha256")) == profile["source_custody"]
    assert source["no_private_guarded_or_impulse_graft"] is True
    assert owner["owner"] == profile["owner"] and owner["owner_tree"] == profile["owner_tree"]
    assert tuple(owner[key] for key in ("rows", "bytes", "selected_metadata_sha256",
                                       "selected_manifest_sha256")) == profile["owner_custody"]
    native = manifest["native_server"]
    assert (native["bytes"], native["sha1"], native["sha256"]) == profile["native_server"]
    assert all(native[key] is True for key in ("actual_compiler_datapack_member_verified",
                "before_strict_server_pin_verified", "after_compiler_server_pin_verified",
                "local_server_env", "no_download_fallback", "owned_exact_copy", "private_pair_verified"))
    assert manifest["image_tools"]["no_tool_download"] is True
    assert manifest["same_immutable_image_loader_verified"] is True
    assert manifest["old_private_guarded_or_impulse_parity_claimed"] is False
    assert manifest["matched_product_gameplay_claimed"] is False
    assert manifest["cross_host_runtime_status"] == profile["cross_host_status"]
    assert all(row["elf"]["actual_loader_verify_rc"] == row["elf"]["actual_loader_list_rc"] == 0
               for row in manifest["artifacts"])
    assert external["manifest"] == dict(zip(("bytes", "sha256"), profile["manifest"]))
    assert external["terminal"] == dict(zip(("bytes", "sha256"), profile["terminal"]))
    assert candidate["archive"] == profile["name"] and candidate["independent_restore_verified"] is True
    assert (candidate["sidecar_bytes"], candidate["sidecar_sha256"]) == profile["side"]
    stages = manifest["strict_stages"]
    assert tuple(row["stage"] for row in stages) == profile["stages"]
    streams = {row["stage"] + "." + suffix: {"bytes": row[suffix + "_bytes"],
               "sha256": row[suffix + "_sha256"]} for row in stages for suffix in ("stdout", "stderr")}
    assert external["stage_raw"] == streams


def restore_verified_linux_common(root, archive, external_receipt, destination, *, source_base=None, kit=None):
    """Explicit restore of the independently verified current private common kit.
    No provider, build, fetch or gameplay; source compatibility is a separate
    checked result, never inferred from a restored ELF file.
    """
    import ctypes
    import pathlib
    import shutil
    import tarfile
    import tempfile
    from port_stock_inputs import _private_directory

    # The exact producer's tested member/ELF assertions below must never
    # disappear under an optimized Python invocation.
    if not __debug__ or sys.platform != "linux" or os.uname().machine != "x86_64":
        raise ValueError("ordinary non-optimized Linux x86-64 verification required")
    P = pathlib.Path
    selected = _linux_common_profile(kit)
    JOB, NAME, ARCHIVE, SIDE, MANIFEST, EXTERNAL, EXPECTED = (
        selected[key] for key in ("job", "name", "archive", "side", "manifest", "external", "expected"))
    archive = P(archive).absolute()
    external_receipt = P(external_receipt).absolute()
    destination = P(destination).absolute()
    if (archive.name != NAME or destination.parent.resolve(strict=True) != destination.parent
            or not destination.parent.is_dir() or os.path.lexists(destination)):
        raise ValueError("exact named archive and new canonical private output required")
    # Git-ignore custody alone does not establish owner-private permissions.
    # Use already-created canonical owner-private input/output parents; do not
    # chmod any pre-existing directory or select a different host implicitly.
    for parent in {archive.parent, external_receipt.parent, destination.parent}:
        st = parent.lstat()
        if (not stat.S_ISDIR(st.st_mode) or parent.resolve(strict=True) != parent
                or st.st_uid != os.geteuid() or st.st_mode & 0o077):
            raise ValueError("owner-private canonical Linux common parent required")
        _private_directory(parent)
    _private_directory(destination)
    STAGE = P(tempfile.mkdtemp(prefix=".common-restore-", dir=destination.parent))
    STAGE.chmod(0o700)
    def sha(raw):return hashlib.sha256(raw).hexdigest()
    def check(raw,pin):assert (len(raw),sha(raw))==pin;return raw
    def no_dupes(pairs):
     d={}
     for k,v in pairs:
      assert k not in d;d[k]=v
     return d
    def parsed(raw):return json.loads(raw,object_pairs_hook=no_dupes)
    def pin_file(p,pin,mode=None):
     s=p.lstat();assert stat.S_ISREG(s.st_mode) and s.st_nlink==1 and s.st_size==pin[0] and p.resolve(strict=True)==p
     if mode is not None:assert stat.S_IMODE(s.st_mode)==mode
     h=hashlib.sha256()
     with p.open("rb") as f:
      for b in iter(lambda:f.read(1<<20),b""):h.update(b)
     t=p.lstat();assert h.hexdigest()==pin[1] and (t.st_dev,t.st_ino,t.st_size,t.st_mode,t.st_nlink,t.st_mtime_ns,t.st_ctime_ns)==(s.st_dev,s.st_ino,s.st_size,s.st_mode,s.st_nlink,s.st_mtime_ns,s.st_ctime_ns)
     return s
    def save(name,raw,mode=0o600):
     p=STAGE/name
     with p.open("xb") as f:f.write(raw);f.flush();os.fsync(f.fileno())
     p.chmod(mode)
     return (len(raw),sha(raw))
    def command(name,argv):
     q=subprocess.run(argv,env={"PATH":"/usr/bin:/bin","LC_ALL":"C","LANG":"C","HOME":"/root"},cwd=STAGE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=30)
     assert len(q.stdout)<=2<<20 and len(q.stderr)<=2<<20
     row={"argv":argv,"rc":q.returncode,"stdout":save(name+".stdout",q.stdout),"stderr":save(name+".stderr",q.stderr)}
     assert q.returncode==0, name
     return q.stdout.decode("ascii"),row
    def defs(raw):
     lines=raw.splitlines();start=[]
     for i,l in enumerate(lines):
      m=re.match(r"^\s*Version definition section .* contains (\d+) entr(?:y|ies):\s*$",l)
      if m:start.append((i,int(m[1])))
     assert len(start)==1
     i,n=start[0];names=[]
     for l in lines[i+1:]:
      if re.match(r"^\s*Version (?:needs|symbols) section",l):break
      m=re.search(r"\bRev:\s+\d+\s+Flags:.*?\bIndex:\s+\d+\s+Cnt:\s+\d+\s+Name:\s+(\S+)\s*$",l)
      if m:names.append(m[1])
     assert len(names)==n and len(set(names))==n
     return set(names)
    def system_library(p):
     original=P(p);assert original.is_absolute()
     real=original.resolve(strict=True);s=real.stat()
     assert stat.S_ISREG(s.st_mode) and s.st_uid==0 and not (s.st_mode&0o022)
     assert real.is_relative_to(P("/usr/lib")) or real.is_relative_to(P("/lib")) or real.is_relative_to(P("/lib64"))
     return real

    result = {"phase": "linux_common_restore", "artifact_manifest_sha256": MANIFEST[1],
              "archive_sha256": ARCHIVE[1], "external_readback_sha256": EXTERNAL[1],
              "shared_ready": False, "runtime_ready": False, "gameplay": "not_run"}
    if kit is not None:
        result["linux_common_kit"] = kit
    phase = "private_archive"
    try:
        _private_directory(STAGE)
        pin_file(archive, ARCHIVE)
        pin_file(external_receipt, EXTERNAL)
        side_path = archive.with_name(NAME + ".sha256")
        pin_file(side_path, SIDE)
        eraw = check(external_receipt.read_bytes(), EXTERNAL)
        ext = parsed(eraw)
        assert ext["status"] == selected["external_status"]
        assert ext["job"] == JOB and ext["process_poll"] == 0 and ext["sandbox_terminal_poll"] == 137
        assert ext["private_archive_full_readback_verified"] is True
        assert ext["private_sidecar_verified"] is True and ext["all_four_tar_members_independently_verified"] is True
        assert ext["shared_ready"] is False
        cand = ext["candidate"]
        assert (cand["bytes"], cand["sha256"], cand["manifest_sha256"]) == (ARCHIVE[0], ARCHIVE[1], MANIFEST[1])
        save("source-external-readback.json", eraw)
        side = check(side_path.read_bytes(), SIDE)
        assert side == (ARCHIVE[1] + "  " + NAME + "\n").encode()
        save(NAME + ".sha256", side)

        phase = "exact_four_members"
        seen = set()
        manifest = None
        with tarfile.open(archive, "r:") as tar:
            for item in tar:
                n = item.name
                assert n not in seen and n in set(EXPECTED) | {"artifact-manifest.json"}
                assert item.type == tarfile.REGTYPE and item.isfile()
                seen.add(n)
                f = tar.extractfile(item)
                assert f is not None
                with f:
                    if n == "artifact-manifest.json":
                        assert item.mode == 0o600 and item.size == MANIFEST[0]
                        manifest = check(f.read(), MANIFEST)
                        save(n, manifest)
                    else:
                        pin = EXPECTED[n]
                        assert item.mode == 0o755 and item.size == pin[0]
                        p = STAGE / n
                        with os.fdopen(os.open(p, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o700), "wb") as out:
                            for b in iter(lambda: f.read(1 << 20), b""):
                                out.write(b)
                            out.flush()
                            os.fsync(out.fileno())
                        p.chmod(0o755)
                        pin_file(p, pin, 0o755)
        pin_file(archive, ARCHIVE)
        assert seen == set(EXPECTED) | {"artifact-manifest.json"} and manifest is not None
        m = parsed(manifest)
        assert m["job"] == JOB and all(m[k] == ext[k] for k in ("source", "owner", "native_server", "image_tools"))
        assert m["artifacts"] == cand["artifacts"]
        compiled_tree, owner = selected["compiled_tree"], selected["owner"]
        assert m["source"]["cofit_tree"] == compiled_tree and m["owner"]["owner"] == owner
        assert m["image_tools"]["toolchain"] == "1.100.0-x86_64-unknown-linux-gnu"
        stage_count = 19 if selected["stages"] is None else len(selected["stages"])
        assert all(r["rc"] == 0 for r in m["strict_stages"]) and len(m["strict_stages"]) == stage_count
        assert len(m["artifacts"]) == 3 and {a["name"] for a in m["artifacts"]} == set(EXPECTED)
        if kit is not None:
            _verify_current_common_producer(selected, m, ext)

        phase = "source_custody"
        result["source"] = {"source_compatible": False, "status": "not_checked"}
        if source_base is not None:
            # The compiled tree must be locally available; no fetch, no
            # default-to-newer source and no assumption about changed API.
            current = object_id(root, source_base + "^{commit}")
            assert object_id(root, "HEAD^{commit}") == current
            assert object_id(root, compiled_tree + "^{tree}") == compiled_tree
            names = ("engine", "api", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo")
            pins = {n: object_id(root, compiled_tree + ":" + n) for n in names}
            for n, pin in pins.items():
                expect(root, current + ":" + n, pin)
            expect_engine(root, current, owner)
            # Root status likewise refreshes its index and may invoke an
            # effective clean/process filter. Refuse before either status.
            check_engine_filters(root, label="root")
            nested = checkout_engine(root)
            assert nested == {"root_head": current, "nested_head": owner}
            extra = m["source"]["exact_external_compile_fixture_rows"]
            for row in extra:
                expect(root, current + ":" + row["path"], row["blob"])
            relevant = [*names, *(r["path"] for r in extra)]
            index = git(root, "-c", "core.fsmonitor=false", "ls-files", "-v", "--stage", "-z", "--", *relevant)
            assert index and index.endswith("\0") and len(index) <= 8 << 20
            for entry in index.split("\0")[:-1]:
                metadata, sep, name = entry.partition("\t")
                fields = metadata.split(" ")
                assert sep and name and len(fields) == 4 and fields[0] == "H" and fields[3] == "0"
            assert not git(root, "-c", "core.fsmonitor=false", "status", "--porcelain=v1",
                           "--ignore-submodules=none", "--untracked-files=all", "--", *relevant)
            result["source"] = {"source_compatible": True, "base": current,
                                "compiled_tree": compiled_tree, "pins": pins, "owner": owner}
        phase="cross_host_elf"
        readelf=P("/usr/bin/readelf").resolve(strict=True)
        assert readelf.is_file() and readelf.stat().st_uid==0 and not readelf.stat().st_mode&0o022 and readelf.is_relative_to(P("/usr/bin"))
        result["elf_checks"]={}
        for a in m["artifacts"]:
         n=a["name"];p=STAGE/n;pin=EXPECTED[n];assert (a["size"],a["sha256"])==pin;pin_file(p,pin,0o755)
         elf=a["elf"];assert elf["class"]=="ELF64" and elf["machine"]=="x86-64" and elf["interpreter"]=="/lib64/ld-linux-x86-64.so.2"
         loader=system_library(elf["interpreter"])
         rt,readrow=command(n+"-elf",[str(readelf),"-h","-l","-d","-V",str(p)])
         assert "ELF64" in rt and re.search(r"Machine:\s+Advanced Micro Devices X86-64",rt)
         assert re.search(r"Requesting program interpreter: "+re.escape(elf["interpreter"])+r"\]",rt)
         needed=re.findall(r"\(NEEDED\).*?\[(\S+)\]",rt);assert sorted(needed)==elf["needed"] and len(needed)==len(set(needed))
         assert "(RPATH)" not in rt and "(RUNPATH)" not in rt
         _,verify_row=command(n+"-loader-verify",[str(loader),"--verify",str(p)])
         listing,list_row=command(n+"-loader-list",[str(loader),"--list",str(p)])
         resolved={}
         for line in listing.splitlines():
          line=line.strip()
          if not line or line.startswith("linux-vdso.so.1 "):continue
          z=re.fullmatch(r"(\S+)\s+=>\s+(/\S+)\s+\(0x[0-9a-fA-F]+\)",line)
          if z:
           key,actual=z.groups()
           if key.startswith("/"):
            assert key==elf["interpreter"] and system_library(actual)==loader
            key=P(key).name
          else:
           z=re.fullmatch(r"(/\S+)\s+\(0x[0-9a-fA-F]+\)",line)
           assert z;actual=z[1];key=P(actual).name
          assert key in needed and key not in resolved
          resolved[key]=system_library(actual)
         assert set(resolved)==set(needed)
         req=elf["version_requirements_by_library"];assert set(req)<=set(resolved)
         librows={}
         for key,names in req.items():
          path=resolved[key];txt,row=command(n+"-lib-"+key,[str(readelf),"-V",str(path)])
          actual=defs(txt);assert set(names)<=actual
          librows[key]={"path":str(path),"required_versions":names,"all_required_versions_present":True,"readelf":row}
         pin_file(p,pin,0o755);result["elf_checks"][n]={"readelf":readrow,"loader_verify":verify_row,"loader_list":list_row,"libraries":librows}
    
        phase = "publish"
        result.update(outcome="restored_elf_compatible", destination=str(destination),
                      all_three_binary_pins=True, all_dependencies_resolved=True,
                      all_required_versions_present=True, shared_ready=False, runtime_ready=False)
        save("cross-host-restore-receipt.json", (json.dumps(result, sort_keys=True, separators=(",", ":")) + "\n").encode())
        # Same-filesystem atomic no-replace directory publication on Linux;
        # never fall back to replacing a preexisting empty output directory.
        libc = ctypes.CDLL(None, use_errno=True)
        try:
            rename = libc.renameat2
        except AttributeError as exc:
            raise ValueError("atomic Linux no-replace publication unavailable") from exc
        rename.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
        rename.restype = ctypes.c_int
        if rename(-100, os.fsencode(STAGE), -100, os.fsencode(destination), 1) != 0:
            raise OSError(ctypes.get_errno(), "atomic common no-replace publication failed")
        return result
    except (AssertionError, tarfile.TarError) as exc:
        raise ValueError("exact common restore failed: " + phase) from exc
    finally:
        if STAGE.exists():
            shutil.rmtree(STAGE)


def _linux_common_modal_child(stage, volume_name, workspace, volume_id, kit=None):
    """One isolated SDK process: hydrate intended workspace/volume, read exact three blobs."""
    from port_stock_inputs import _code_input_private_root, _code_input_remote_read, _stock_modal_volume

    selected = _linux_common_profile(kit)
    if selected["remote_volume"] is not None and volume_name != selected["remote_volume"]:
        raise ValueError("explicit common kit requires its exact existing private volume name")
    stage = _code_input_private_root(Path(stage))
    volume, _ = _stock_modal_volume(volume_name, workspace)
    if volume.object_id != volume_id:
        raise ValueError("exact authorized common volume identity not verified")
    prefix, name = selected["remote_prefix"], selected["name"]
    entries = [
        (selected["remote_external"], "external-readback.json", selected["external"]),
        (prefix + name + ".sha256", name + ".sha256", selected["side"]),
        (prefix + name, name, selected["archive"]),
    ]
    for remote, local, pin in entries:
        _code_input_remote_read(volume, remote, stage / local, *pin)
        if local.endswith(".sha256"):
            side = (selected["archive"][1] + "  " + name + "\n").encode("ascii")
            if (stage / local).read_bytes() != side:
                raise ValueError("exact common archive sidecar mismatch")
    return {"identity_verified": True, "exact_private_readback": True,
            "archive_sha256": selected["archive"][1], "external_sha256": selected["external"][1]}


def restore_verified_linux_common_modal(root, destination, *, volume, profile, workspace, volume_id,
                                       source_base=None, timeout_s=1200.0, kit=None):
    """Read only the exact already-published private common kit; restore and independently verify ELF."""
    import tempfile
    from port_stock_inputs import _MODAL_NAME_RE, _code_input_private_root, _private_directory, _stock_modal_env

    if not __debug__ or sys.platform != "linux" or os.uname().machine != "x86_64":
        raise ValueError("ordinary non-optimized Linux x86-64 verification required")
    if (not all(isinstance(x, str) and _MODAL_NAME_RE.fullmatch(x) for x in (volume, profile, workspace))
            or not isinstance(volume_id, str) or not re.fullmatch(r"vo-[A-Za-z0-9]{8,64}", volume_id)):
        raise ValueError("explicit common Modal volume, profile, expected workspace and volume ID required")
    selected = _linux_common_profile(kit)
    if selected["remote_volume"] is not None and volume != selected["remote_volume"]:
        raise ValueError("explicit common kit requires its exact existing private volume name")
    env = _stock_modal_env(profile)
    destination = Path(destination).absolute()
    parent = destination.parent
    st = parent.lstat()
    if (os.path.lexists(destination) or not stat.S_ISDIR(st.st_mode) or parent.resolve(strict=True) != parent
            or st.st_uid != os.geteuid() or st.st_mode & 0o077):
        raise ValueError("new owner-private canonical common destination required")
    _private_directory(parent)
    _private_directory(destination)
    expected = {"identity_verified": True, "exact_private_readback": True,
                "archive_sha256": selected["archive"][1], "external_sha256": selected["external"][1]}
    program = (
        "import json, sys\n"
        "sys.path.insert(0, sys.argv[1])\n"
        "from verify_runtime_receipt import _linux_common_modal_child\n"
        "try:\n"
        "    report = _linux_common_modal_child(*json.loads(sys.argv[2]))\n"
        "except Exception:\n"
        "    raise SystemExit(3) from None\n"
        "print(json.dumps(report, sort_keys=True))\n"
    )
    with tempfile.TemporaryDirectory(prefix=".common-remote-", dir=parent) as temp:
        stage = _code_input_private_root(Path(temp))
        args = [str(stage), volume, workspace, volume_id]
        if kit is not None:
            args.append(kit)
        try:
            proc = subprocess.run([sys.executable, "-I", "-B", "-c", program,
                                   str(Path(__file__).resolve().parent), json.dumps(args)],
                                  env=env, capture_output=True, timeout=timeout_s)
            if proc.returncode or len(proc.stdout) > 4096 or json.loads(proc.stdout) != expected:
                raise ValueError
        except (OSError, ValueError, subprocess.SubprocessError):
            raise RuntimeError("common archive readback refused; verify explicit identity and exact published kit") from None
        # Parent verifier rehashes the complete archive, sidecar, external
        # producer receipt and each artifact and verifies local ELF closure.
        result = restore_verified_linux_common(root, stage / selected["name"], stage / "external-readback.json",
                                               destination, source_base=source_base, kit=kit)
        return {**result, "remote_identity_verified": True, "remote_exact_readback": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("receipt", help="JSON path or - for standard input")
    parser.add_argument("--approved-package", action="append", type=Path, default=[],
                        help="one explicitly approved absolute canonical .mmc path")
    parser.add_argument("--base", default="HEAD")
    parser.add_argument("--linux-common-archive", type=Path,
                        help="explicit exact current privately backed common tar (requires its canonical sidecar)")
    parser.add_argument("--linux-common-modal-volume", help="explicit existing private common artifact volume")
    parser.add_argument("--linux-common-modal-profile", help="explicit Modal profile for common readback")
    parser.add_argument("--linux-common-modal-workspace", help="explicit expected hydrated workspace")
    parser.add_argument("--linux-common-modal-volume-id", help="explicit expected hydrated volume ID")
    parser.add_argument("--linux-common-destination", type=Path,
                        help="new private output directory for exact Linux common artifacts")
    parser.add_argument("--linux-common-kit", help="one explicitly pinned Linux common kit (historical kit is the default)")
    parser.add_argument("--linux-common-check-source", action="store_true",
                        help="also require selected target compiler inputs to match the locally present compiled tree")
    args = parser.parse_args()
    root = Path.cwd().resolve()
    remote = (args.linux_common_modal_volume, args.linux_common_modal_profile,
              args.linux_common_modal_workspace, args.linux_common_modal_volume_id)
    remote_requested = any(x is not None for x in remote)
    if (args.linux_common_archive is not None or args.linux_common_destination is not None
            or args.linux_common_check_source or args.linux_common_kit is not None or remote_requested):
        if args.linux_common_destination is None or args.approved_package:
            parser.error("Linux common mode requires one new private destination and no package options")
        if remote_requested:
            if not all(remote) or args.linux_common_archive is not None or args.receipt != "-":
                parser.error("remote Linux common requires - and all four explicit Modal identity options, without a local archive")
        elif args.linux_common_archive is None or args.receipt == "-":
            parser.error("local Linux common requires the exact external receipt file and archive")
        try:
            if Path(git(root, "rev-parse", "--show-toplevel").strip()).resolve() != root:
                raise ValueError("run from the repository root")
            if remote_requested:
                result = restore_verified_linux_common_modal(
                    root, args.linux_common_destination, volume=remote[0], profile=remote[1],
                    workspace=remote[2], volume_id=remote[3],
                    source_base=args.base if args.linux_common_check_source else None, kit=args.linux_common_kit)
            else:
                result = restore_verified_linux_common(root, args.linux_common_archive, Path(args.receipt),
                                                       args.linux_common_destination,
                                                       source_base=args.base if args.linux_common_check_source else None,
                                                       kit=args.linux_common_kit)
        except (KeyError, TypeError, ValueError, RuntimeError, OSError, subprocess.SubprocessError) as exc:
            result = {"phase": "linux_common_restore", "outcome": "blocked",
                      "reason": str(exc)[:300], "shared_ready": False, "runtime_ready": False, "gameplay": "not_run"}
            print(json.dumps(result, indent=2, sort_keys=True))
            return 2
        print(json.dumps(result, indent=2, sort_keys=True))
        return 0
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
