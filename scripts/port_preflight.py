#!/usr/bin/env python3
"""Synchronous <2s pre-flight validator for native/stock cohorts and scenario fixtures.

Catches bad fixtures, impossible matchers, teleport-centering contradictions, UUID
shape errors, kit mismatches, and missing screen art BEFORE a job enters the VM queue
and burns 60-110s on a worker slot. An explicitly pinned public donor plan can
also check selected source objects before a cofit, with an opt-in bounded fetch.
"""

from __future__ import annotations

import argparse
import ast
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
from typing import Any

import fast_scenario as fs
import importer_cohort as cohort
import native_batch as nb
import port_clients
import port_screen_art
from port_jar import safe_path

_HASH_CACHE: dict[tuple[str, int, int, int], str] = {}


def _cached_sha256(path: Path) -> str:
    resolved = path.resolve(strict=True)
    st = resolved.stat()
    key = (str(resolved), st.st_size, st.st_mtime_ns, st.st_ino)
    hit = _HASH_CACHE.get(key)
    if hit is not None:
        return hit
    with resolved.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    _HASH_CACHE[key] = digest
    return digest


def preflight_native_scenario(
    path: Path,
    *,
    root: Path | None = None,
    packages: dict[str, str] | list[str] | None = None,
    strict_v3: bool = True,
) -> list[dict[str, Any]]:
    """Validate one native scenario fixture synchronously (<50ms)."""
    issues: list[dict[str, Any]] = []
    scenario_path = Path(path)
    if not scenario_path.is_file():
        return [{"kind": "native", "case": scenario_path.stem, "error": f"missing scenario fixture: {scenario_path}"}]

    try:
        raw_lines = scenario_path.read_text(encoding="utf-8-sig").splitlines()
    except (OSError, UnicodeDecodeError) as exc:
        return [{"kind": "native", "case": scenario_path.stem, "error": f"unreadable UTF-8 fixture: {exc}"}]

    # Diagnose each known impossible literal await-cmd independently. The
    # full strict reader below still fails closed on structural/grammar errors.
    for lineno, line in enumerate(raw_lines, 1):
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if stripped.startswith("await-cmd "):
            try:
                nb.check_uuid_assertion(stripped, scenario_path.name, lineno)
            except ValueError as exc:
                issues.append({"kind": "native", "case": scenario_path.stem, "line": lineno, "error": str(exc)})
            try:
                _, _, command, patterns, _ = fs.parse_assertion("await-cmd", stripped[len("await-cmd "):])
            except ValueError:
                # The ordinary strict reader owns unsupported grammar; this
                # supplemental pass only recognizes valid parsed literal pairs.
                continue
            problem = fs.item_replace_feedback_issue(command, patterns[0])
            if problem:
                issues.append({"kind": "native", "case": scenario_path.stem, "line": lineno,
                               "error": f"{scenario_path.name}:{lineno}: {problem}"})

    # Full v3 strict syntax, matcher, botstart, config, and sprint-wait validation.
    if strict_v3:
        prev_root = fs.ROOT
        if root is not None:
            fs.ROOT = Path(root).resolve()
        try:
            fs.read_strict_scenario(scenario_path)
        except fs.OtherProfile:
            # Crash/datapack fixtures need v2/scenario.ps1 rather than v3; not a syntax failure.
            pass
        except (OSError, ValueError) as exc:
            # The full reader can independently report the same exact
            # diagnostic first. Keep all distinct errors, even at one line.
            if not any(issue["error"] == str(exc) for issue in issues):
                issues.append({"kind": "native", "case": scenario_path.stem, "error": str(exc)})
        finally:
            fs.ROOT = prev_root

    # Declared kit sanity check when packages are supplied.
    if packages is not None:
        pkg_set = set(packages.keys() if isinstance(packages, dict) else packages)
        declared: set[str] = set()
        for lineno, line in enumerate(raw_lines, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            words = stripped.split()
            if words[0].lower() == "mods":
                for tok in words[1:]:
                    m = re.fullmatch(r"target/mods/([^/]+)", tok.replace("\\", "/"))
                    if not m or m[1] not in pkg_set:
                        issues.append({
                            "kind": "native", "case": scenario_path.stem, "line": lineno,
                            "error": f"package not in kit: {tok}",
                        })
                    else:
                        declared.add(m[1])
        if declared and declared != pkg_set:
            missing = sorted(pkg_set - declared)
            issues.append({
                "kind": "native", "case": scenario_path.stem,
                "error": f"declared mods omit kit package(s): {', '.join(missing)}",
            })

    return issues


def preflight_stock_scenario(
    path: Path,
    *,
    root: Path,
    packages: dict[str, str] | list[str] | None = None,
    mods_dir: Path | None = None,
    harness: Path | None = None,
) -> list[dict[str, Any]]:
    """Validate one stock client scenario synchronously (<100ms, or <1s with harness)."""
    issues: list[dict[str, Any]] = []
    scenario_path = Path(path)
    if not scenario_path.is_file():
        return [{"kind": "stock", "case": scenario_path.stem, "error": f"missing stock fixture: {scenario_path}"}]

    try:
        lines = scenario_path.read_text(encoding="utf-8-sig").splitlines()
    except (OSError, UnicodeDecodeError) as exc:
        return [{"kind": "stock", "case": scenario_path.stem, "error": f"unreadable UTF-8 fixture: {exc}"}]

    # Require at least one real client interaction.
    if not any(re.match(r"^\s*client(?:-step)?\s+", line) for line in lines):
        issues.append({
            "kind": "stock", "case": scenario_path.stem,
            "error": "stock scenario requires at least one client or client-step action",
        })

    # Deterministic client action, teleport-centering, slot bounds, held-key, and item-replace checks.
    for ref, msg in port_clients.client_action_issues(lines):
        issues.append({"kind": "stock", "case": scenario_path.stem, "line": ref, "error": msg})

    # Package declaration & fixture path bounds.
    try:
        cohort.stock_fixture_sources(root, scenario_path, packages, lines=lines)
    except ValueError as exc:
        issues.append({"kind": "stock", "case": scenario_path.stem, "error": str(exc)})

    # Required packaged screen art check when mods_dir is available.
    if mods_dir is not None and Path(mods_dir).is_dir():
        screens = port_screen_art.required_screens(lines)
        if screens:
            mmc_files = sorted(p for p in Path(mods_dir).iterdir() if p.suffix.lower() == ".mmc")
            try:
                port_screen_art.check_screens(screens, mmc_files)
            except ValueError as exc:
                issues.append({"kind": "stock", "case": scenario_path.stem, "error": str(exc)})

    # Optional fast harness grammar preflight (no game launch).
    if harness is not None and Path(harness).is_file() and os.access(harness, os.X_OK):
        try:
            cohort.stock_syntax(Path(harness), [scenario_path], root)
        except (OSError, ValueError, Exception) as exc:
            issues.append({"kind": "stock", "case": scenario_path.stem, "error": str(exc)[:400]})

    return issues


def preflight_cohort(
    root: Path,
    plan: dict[str, Any],
    *,
    require_files: bool = False,
    check_pins: bool = False,
    check_harness: bool = False,
) -> dict[str, Any]:
    """Run fast synchronous preflight across all tasks in a cohort plan before queuing.

    When `require_files=False` (used during queue admission to stay compatible with
    synthetic queue unit tests), fixtures that exist on disk are strictly validated while
    absent synthetic fixtures are left to the runner's admission checks.
    When `require_files=True` (used by `mmc_port.py preflight`), every referenced fixture,
    manifest, and Cargo crate must exist and pass all static checks.
    """
    t0 = time.monotonic()
    root = Path(root).resolve()
    issues: list[dict[str, Any]] = []
    checked_tasks = 0
    checked_cases = 0

    try:
        tasks, _ = cohort.precheck(plan, "auto")
    except (ValueError, KeyError, TypeError) as exc:
        return dict(
            ok=False, elapsed_s=round(time.monotonic() - t0, 3),
            checked_tasks=0, checked_cases=0,
            issues=[{"kind": "cohort", "error": str(exc)}],
        )

    for task_id, row in tasks.items():
        checked_tasks += 1
        kind = row["kind"]
        if kind == "native":
            manifest_rec = row["manifest"]
            manifest_path = Path(manifest_rec["path"])
            if not manifest_path.is_file():
                if require_files:
                    issues.append({"task": task_id, "kind": "native", "error": f"missing manifest: {manifest_path}"})
                continue
            try:
                manifest = cohort.read_json(safe_path(manifest_path), manifest_rec["sha256"])
                nb.validate(manifest)
            except (OSError, ValueError, KeyError, TypeError) as exc:
                issues.append({"task": task_id, "kind": "native", "error": str(exc)})
                continue
            strict_v3 = manifest["version"] == 3
            packages = manifest["packages"]
            for case in manifest["cases"]:
                sc_path = root / "tests" / "scenarios" / f"{case['name']}.txt"
                if not sc_path.is_file():
                    if require_files:
                        issues.append({
                            "task": task_id, "kind": "native", "case": case["name"],
                            "error": f"missing scenario fixture: tests/scenarios/{case['name']}.txt",
                        })
                    continue
                checked_cases += 1
                for issue in preflight_native_scenario(sc_path, root=root, packages=packages, strict_v3=strict_v3):
                    issues.append({"task": task_id, **issue})
            if check_pins:
                for label, rec in (("server", manifest["server"]), ("bot", manifest["bot"])):
                    p = Path(rec["path"])
                    if not p.is_file():
                        issues.append({"task": task_id, "kind": "native", "error": f"missing pinned {label}: {p}"})
                    elif _cached_sha256(p) != rec["sha256"]:
                        issues.append({"task": task_id, "kind": "native", "error": f"pinned {label} SHA-256 mismatch: {p}"})

        elif kind == "stock":
            kit = row.get("kit") or {}
            packages = kit.get("packages") if isinstance(kit.get("packages"), dict) else None
            mods_dir_raw = kit.get("mods_directory")
            mods_dir = Path(mods_dir_raw) if isinstance(mods_dir_raw, str) and mods_dir_raw else None
            harness_rec = row.get("harness") or {}
            harness_path = Path(harness_rec["path"]) if check_harness and isinstance(harness_rec.get("path"), str) else None
            names = row.get("scenarios") or [row["scenario"]]
            for name in names:
                sc_path = root / "tests" / "client" / f"{name}.txt"
                if not sc_path.is_file():
                    if require_files:
                        issues.append({
                            "task": task_id, "kind": "stock", "case": name,
                            "error": f"missing stock fixture: tests/client/{name}.txt",
                        })
                    continue
                checked_cases += 1
                for issue in preflight_stock_scenario(
                    sc_path, root=root, packages=packages, mods_dir=mods_dir, harness=harness_path,
                ):
                    issues.append({"task": task_id, **issue})

        elif kind in ("check", "modules"):
            cargo_toml = root / "mods" / row["package"] / "Cargo.toml"
            if require_files and not cargo_toml.is_file():
                issues.append({
                    "task": task_id, "kind": kind,
                    "error": f"missing crate manifest: mods/{row['package']}/Cargo.toml",
                })

    return dict(
        ok=not issues,
        elapsed_s=round(time.monotonic() - t0, 3),
        checked_tasks=checked_tasks,
        checked_cases=checked_cases,
        issues=issues[:32],
        omitted_issues=max(0, len(issues) - 32),
    )


# These are selected, independently reviewed public app donor files, not
# release archives, media, private inputs, or a recipe for applying a cofit.
_PUBLIC_SOURCE_REPO = "devmogged/moddedMC-rust"
_PUBLIC_SOURCE_ORIGINS = (
    b"https://github.com/devmogged/moddedMC-rust\n",
    b"https://github.com/devmogged/moddedMC-rust.git\n",
)
_PUBLIC_SOURCE_HEX = re.compile(r"[0-9a-f]{40}")
_PUBLIC_SOURCE_SHA = re.compile(r"[0-9a-f]{64}")
_PUBLIC_SOURCE_PATH = re.compile(
    r"(?:mods/[a-z0-9_.-]+/src/(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.rs"
    r"|tests/(?:scenarios|client)/(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.txt"
    r"|tests/fixtures/(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.(?:json|txt)"
    r"|tests/fixtures/(?:[A-Za-z0-9_.-]+/)+pack\.mcmeta"
    r"|docs/MECHANICS\.md)"
)


def _public_source_rows(plan: dict) -> list[dict]:
    import port_delta as delta

    if (not isinstance(plan, dict) or set(plan) != {"version", "repo", "head", "rootTree", "rows"}
            or type(plan["version"]) is not int or plan["version"] != 1
            or plan["repo"] != _PUBLIC_SOURCE_REPO
            or not all(isinstance(plan[key], str) and _PUBLIC_SOURCE_HEX.fullmatch(plan[key])
                       for key in ("head", "rootTree"))):
        raise ValueError("expected exact public app donor plan")
    rows = plan["rows"]
    if not isinstance(rows, list) or not 1 <= len(rows) <= 128:
        raise ValueError("public source donor requires 1..128 reviewed rows")
    previous, total, pins = "", 0, {}
    for row in rows:
        if not isinstance(row, dict) or set(row) != {"path", "mode", "git_blob", "bytes", "sha256"}:
            raise ValueError("invalid reviewed public source row")
        path, mode, oid, size, digest = (row[k] for k in ("path", "mode", "git_blob", "bytes", "sha256"))
        if (not isinstance(path, str) or path <= previous or not _PUBLIC_SOURCE_PATH.fullmatch(path)
                or any(part.startswith(".") for part in path.split("/")) or mode != "100644"
                or not isinstance(oid, str) or not _PUBLIC_SOURCE_HEX.fullmatch(oid)
                or type(size) is not int or not 0 <= size <= delta.DEFAULT_MAX_FILE_BYTES
                or not isinstance(digest, str) or not _PUBLIC_SOURCE_SHA.fullmatch(digest)):
            raise ValueError("unsafe or unordered reviewed public source row")
        if pins.setdefault(oid, (size, digest)) != (size, digest):
            raise ValueError("conflicting reviewed public source blob identity")
        previous = path
        total += size
        if total > delta.DEFAULT_MAX_DELTA_BYTES:
            raise ValueError("reviewed public source bytes exceed the existing delta bound")
    return rows


def canonical_public_source_draft(candidate: dict) -> bytes:
    """Sort an explicitly selected candidate into the exact standard plan.

    This does not create review authority: the existing independently pinned
    strict preflight must still verify its commit, tree, path and blob bodies.
    """
    if (not isinstance(candidate, dict) or set(candidate) != {"version", "repo", "head", "rootTree", "rows"}
            or not isinstance(candidate["rows"], list) or not 1 <= len(candidate["rows"]) <= 128):
        raise ValueError("expected explicit public source draft candidate")
    keys = ("path", "mode", "git_blob", "bytes", "sha256")
    if any(not isinstance(row, dict) or set(row) != set(keys) or not isinstance(row["path"], str)
           or len(row["path"]) > 512 for row in candidate["rows"]):
        raise ValueError("invalid explicit public source draft row")
    rows = [{key: row[key] for key in keys}
            for row in sorted(candidate["rows"], key=lambda row: row["path"])]
    if len({row["path"].lower() for row in rows}) != len(rows):
        raise ValueError("duplicate or case-aliased public source draft path")
    plan = dict(version=candidate["version"], repo=candidate["repo"], head=candidate["head"],
                rootTree=candidate["rootTree"], rows=rows)
    _public_source_rows(plan)
    return json.dumps(plan, separators=(",", ":"), ensure_ascii=True).encode("ascii")


def write_public_source_draft(candidate_path: Path, candidate_sha256: str, output: Path, *,
                              inventory_path: Path | None = None,
                              inventory_sha256: str | None = None,
                              scope_path: Path | None = None,
                              scope_sha256: str | None = None,
                              scope_root: Path | None = None) -> dict[str, Any]:
    """Publish a new explicit draft; only an explicit scope may read local Git."""
    import port_delta as delta
    from port_jar import write_files

    if (not isinstance(candidate_sha256, str) or not _PUBLIC_SOURCE_SHA.fullmatch(candidate_sha256)
            or (inventory_path is None) != (inventory_sha256 is None)
            or inventory_sha256 is not None and (not isinstance(inventory_sha256, str)
                or not _PUBLIC_SOURCE_SHA.fullmatch(inventory_sha256))):
        raise ValueError("draft inputs require explicit raw JSON SHA-256 pins")
    scope_inputs = (scope_path, scope_sha256, scope_root)
    if (any(value is not None for value in scope_inputs)
            and (not all(value is not None for value in scope_inputs)
                 or not isinstance(scope_sha256, str) or not _PUBLIC_SOURCE_SHA.fullmatch(scope_sha256))):
        raise ValueError("cofit scope requires an explicit local checkout and exact raw scope JSON pin")
    candidate_path = safe_path(candidate_path.absolute())
    output = safe_path(output.absolute())
    if (candidate_path.suffix.lower() != ".json" or output.suffix.lower() != ".json"
            or not candidate_path.is_file() or not safe_path(output.parent, directory=True).is_dir()
            or output.exists()):
        raise ValueError("draft requires a regular JSON candidate and a new JSON output in an existing directory")
    candidate, input_digest = cohort.read_pinned_json(candidate_path, candidate_sha256)
    raw = canonical_public_source_draft(candidate)
    paths = [row["path"] for row in candidate["rows"]]
    report = dict(ok=True, draft=True, admission=False, git_membership_verified=False,
                  content_verified=False, provisioned=False, candidate_raw_sha256=input_digest,
                  canonical_plan_raw_sha256=hashlib.sha256(raw).hexdigest(), canonical_plan_bytes=len(raw),
                  rows=len(paths), rows_reordered=paths != sorted(paths), output=str(output))
    inventory = None
    if inventory_path is not None:
        inventory_path = safe_path(inventory_path.absolute())
        if inventory_path.suffix.lower() != ".json" or not inventory_path.is_file():
            raise ValueError("cofit inventory requires one pinned regular JSON row array")
        inventory, inventory_digest = cohort.read_pinned_json(inventory_path, inventory_sha256)
        report["expected_cofit_inventory"] = dict(input_raw_sha256=inventory_digest,
                                                  **delta.cofit_git_row_digests(inventory))
    if scope_path is not None:
        scope_path = safe_path(scope_path.absolute())
        if scope_path.suffix.lower() != ".json" or not scope_path.is_file():
            raise ValueError("cofit scope requires one pinned regular JSON object")
        root = safe_path(scope_root.absolute(), directory=True)
        scope, scope_digest = cohort.read_pinned_json(scope_path, scope_sha256)
        if isinstance(scope, dict) and "selected_product_ledger" in scope:
            ledger = scope["selected_product_ledger"]
            # The optional selected ledger must also be the explicitly
            # reviewed same-donor candidate row, not a mutable C exception.
            if (not isinstance(ledger, dict) or scope.get("head") != candidate["head"]
                    or scope.get("rootTree") != candidate["rootTree"]
                    or dict(path=ledger.get("path"), mode=ledger.get("mode"), git_blob=ledger.get("oid"),
                            bytes=ledger.get("bytes"), sha256=ledger.get("sha256")) not in candidate["rows"]):
                raise ValueError("cofit selected product ledger must match the explicit candidate donor row")
        report["expected_cofit_scope"] = dict(input_raw_sha256=scope_digest,
                                              **delta.cofit_scope_receipt(root, scope, inventory=inventory))
    # All validation precedes publication. Existing atomic missing-only
    # writer cannot overwrite a concurrently created different file.
    write_files({output: raw}, missing_only=True)
    _, readback = cohort.read_pinned_json(safe_path(output), report["canonical_plan_raw_sha256"])
    report["canonical_plan_raw_sha256"] = readback
    return report


def _public_source_headers(root: Path, oids: list[str]) -> dict[str, tuple[str, int] | None]:
    """Read only selected original object headers. A partial store can stop at one absent OID."""
    import port_delta as delta

    pending, headers = sorted(set(oids)), {}
    while pending:
        result = delta._public_git(root, "cat-file", "--batch-check=%(objectname) %(objecttype) %(objectsize)",
                                   input_bytes=("".join(oid + "\n" for oid in pending)).encode("ascii"))
        lines = result.stdout.splitlines()
        if (len(lines) > len(pending) or (result.stdout and not result.stdout.endswith(b"\n"))):
            raise ValueError("ambiguous selected public Git object headers")
        missing_row = False
        for oid, line in zip(pending, lines):
            if line == (oid + " missing").encode("ascii"):
                headers[oid] = None
                missing_row = True
                continue
            match = re.fullmatch(rb"([0-9a-f]{40}) (commit|tree|blob|tag) (0|[1-9][0-9]{0,19})", line)
            if not match or match[1].decode("ascii") != oid:
                raise ValueError("unexpected selected public Git object header")
            headers[oid] = (match[2].decode("ascii"), int(match[3]))
        pending = pending[len(lines):]
        if not result.returncode:
            # Git 2.43 can report an exact missing row with rc=0 and this
            # one no-lazy warning, instead of the rc=128 suffix below.
            # Accept only the complete canonical LF rows from this call;
            # a warning without an actual missing row is still ambiguous.
            no_lazy_missing = (missing_row and
                result.stderr == b"warning: lazy fetching disabled; some objects may not be available\n" and
                result.stdout == b"\n".join(lines) + b"\n")
            if pending or (result.stderr and not no_lazy_missing):
                raise ValueError("incomplete selected public Git object headers")
            break
        # Git's original no-lazy reader in a promisor store can return the
        # complete prefix and fail at the first missing object, not "missing".
        # Only that exact observed absent-OID error admits the remaining suffix.
        error = result.stderr.splitlines()
        fatal = ("fatal: could not fetch " + pending[0] + " from promisor remote").encode("ascii") if pending else b""
        if (result.returncode != 128 or not pending
                or error not in ([fatal], [b"warning: lazy fetching disabled; some objects may not be available", fatal])):
            raise ValueError("unreadable selected public Git object headers")
        headers[pending.pop(0)] = None
    return headers


def _public_source_membership(root: Path, plan: dict, rows: list[dict]) -> None:
    import port_delta as delta

    if delta.public_check_git_tree(root, plan["head"]) != plan["rootTree"]:
        raise ValueError("reviewed public donor tree mismatch")
    tree = _public_source_headers(root, [plan["rootTree"]])[plan["rootTree"]]
    if tree is None or tree[0] != "tree":
        raise ValueError("reviewed donor tree metadata is unavailable; no blob fetch")
    # No -l: size queries on a partial store can implicitly require bodies.
    result = delta._public_git(root, "--literal-pathspecs", "ls-tree", "-z", "--full-tree",
                               plan["head"], "--", *(row["path"] for row in rows))
    expected = sorted((row["mode"] + " blob " + row["git_blob"] + "\t" + row["path"]).encode("ascii")
                      for row in rows)
    if (result.returncode or result.stderr or not result.stdout.endswith(b"\0")
            or sorted(result.stdout[:-1].split(b"\0")) != expected):
        raise ValueError("reviewed public selected path/blob membership mismatch")


def _public_source_fetch(root: Path, oids: list[str], *, commit: bool) -> None:
    """Explicit allowance for the verified canonical public partial origin only."""
    import port_delta as delta

    if (not oids or len(oids) > 128 or oids != sorted(set(oids))
            or any(not _PUBLIC_SOURCE_HEX.fullmatch(oid) for oid in oids) or (commit and len(oids) != 1)):
        raise ValueError("invalid exact public source fetch selection")

    def config(*args: str) -> bytes:
        result = delta._public_git(root, *args)
        if result.returncode or result.stderr:
            raise ValueError("cannot verify canonical public origin configuration")
        return result.stdout

    # A legitimate linked worktree has a regular .git file. Bind object writes
    # to its actual plain Git directories rather than an ambient or linked path.
    marker = root / ".git"
    if marker.is_symlink() or not (marker.is_file() or marker.is_dir()):
        raise ValueError("unverified public source checkout marker")
    git_dirs = [Path(config("rev-parse", "--path-format=absolute", flag).decode("utf-8").rstrip("\r\n"))
                for flag in ("--git-dir", "--git-common-dir")]
    if any(not path.is_absolute() or not path.is_dir() for path in git_dirs):
        raise ValueError("unverified public source object store")
    _, common = (safe_path(path, directory=True) for path in git_dirs)
    safe_path(common / "objects", directory=True)
    safe_path(common / "objects/pack", directory=True)
    safe_path(common / "config")
    if commit:
        safe_path(common / "shallow")

    # Query only configuration key names, never unrelated values or credentials.
    unsafe = (r"^(include\.|includeif\.|url\.|http\.|credential\.|protocol\.|trace2\."
              r"|fetch\.bundleuri$|core\.(askpass|gitproxy|sshcommand|hookspath|alternaterefscommand|fsmonitor)$)")
    nearby = delta._public_git(root, "config", "--name-only", "--get-regexp", unsafe)
    if nearby.returncode != 1 or nearby.stdout or nearby.stderr:
        raise ValueError("ambiguous public origin configuration; no exact fetch")
    allowed_origin = {"remote.origin.url", "remote.origin.fetch", "remote.origin.promisor",
                      "remote.origin.partialclonefilter", "remote.origin.tagopt"}
    keys = config("config", "--name-only", "--get-regexp", r"^remote\.origin\.").decode("utf-8").splitlines()
    if set(keys) - allowed_origin:
        raise ValueError("ambiguous public origin configuration; no exact fetch")
    origin = config("config", "--get-all", "remote.origin.url")
    if (origin not in _PUBLIC_SOURCE_ORIGINS
            or config("remote", "get-url", "--all", "origin") != origin
            or config("config", "--get-all", "remote.origin.promisor") != b"true\n"
            or config("config", "--get-all", "remote.origin.partialclonefilter") != b"blob:none\n"):
        raise ValueError("expected canonical public blob-filtered promisor origin")
    if commit and config("rev-parse", "--is-shallow-repository") != b"true\n":
        raise ValueError("missing donor commit requires the reviewed shallow source store")

    # Explicit network phase only. No credential helper, ambient Git/proxy
    # settings, alternate protocol, ref mapping, tags, FETCH_HEAD, maintenance
    # or submodule fetch. A missing commit can add shallow/tree metadata; never
    # checkout, reset, cherry-pick, restore, apply, or update a reference.
    inherited = {"PATH", "SYSTEMROOT", "WINDIR", "TMP", "TEMP", "TMPDIR"}
    with tempfile.TemporaryDirectory(prefix="mmc-public-source-fetch-") as home:
        env = {k: v for k, v in os.environ.items() if k.upper() in inherited}
        env.update(HOME=home, USERPROFILE=home, XDG_CONFIG_HOME=home,
                   LC_ALL="C", LANG="C", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                   GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0",
                   GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL="https", GIT_PROTOCOL_FROM_USER="0")
        args = ["git", "--no-optional-locks", "--no-replace-objects",
                "-c", "fetch.negotiationAlgorithm=noop", "-c", "fetch.writeCommitGraph=false",
                "-c", "credential.helper=",
                "-c", "http.extraHeader=", "-c", "http.proxy=", "-c", "http.followRedirects=false",
                "-c", "http.sslVerify=true", "fetch", "--quiet", "--no-tags", "--no-write-fetch-head",
                "--no-prune", "--no-prune-tags", "--recurse-submodules=no",
                "--no-auto-maintenance", "--filter=blob:none", "--refmap="]
        if commit:
            args.append("--depth=1")
        result = subprocess.run([*args, "origin", *oids], cwd=root, env=env, capture_output=True,
                                check=False, timeout=90)
        if result.returncode:
            raise ValueError("exact public donor object provision failed; inspect before another attempt")


def preflight_public_source(root: Path, plan: dict, *, provision: bool = False) -> dict[str, Any]:
    """Check selected donor objects without source application; optionally provision exact missing OIDs."""
    import port_delta as delta

    rows = _public_source_rows(plan)
    root = delta._public_checkout_root(safe_path(root.absolute(), directory=True))
    oids = sorted({row["git_blob"] for row in rows})
    verified_public, fetched_commit, fetched_blobs = False, False, []

    def authorize_fetch() -> None:
        nonlocal verified_public
        if not verified_public:
            from modal_proxy import _verify_public_git
            _verify_public_git(plan)
            verified_public = True

    head = plan["head"]
    header = _public_source_headers(root, [head])[head]
    if header is None and provision:
        authorize_fetch()
        _public_source_fetch(root, [head], commit=True)
        fetched_commit = True
        header = _public_source_headers(root, [head])[head]
        if header is None:
            raise ValueError("approved donor commit still absent after exact fetch")
    if header is None:
        return dict(ok=False, head=head, rootTree=plan["rootTree"], rows=len(rows),
                    missing_commit=True, missing_blobs=None, verified_rows=0,
                    fetched_commit=False, fetched_blobs=[])
    if header[0] != "commit":
        raise ValueError("reviewed public donor is not a commit")
    _public_source_membership(root, plan, rows)

    def verify_present(headers: dict) -> tuple[list[str], int]:
        missing = [oid for oid in oids if headers[oid] is None]
        present = []
        for row in rows:
            entry = headers[row["git_blob"]]
            if entry is None:
                continue
            if entry != ("blob", row["bytes"]):
                raise ValueError("reviewed public source blob type or size mismatch")
            present.append(row)
        # Reuse exact original-object byte/SHA-1 reader; the independently
        # reviewed SHA-256 is required too, not the worktree or a same-name file.
        if present:
            for row, body in delta._public_blob_bodies(root, present):
                if hashlib.sha256(body).hexdigest() != row["sha256"]:
                    raise ValueError("reviewed public source blob SHA-256 mismatch")
        return missing, len(present)

    missing, count = verify_present(_public_source_headers(root, oids))
    if missing and provision:
        authorize_fetch()
        _public_source_fetch(root, missing, commit=False)
        fetched_blobs = missing
        missing, count = verify_present(_public_source_headers(root, oids))
        if missing:
            raise ValueError("reviewed source blobs still absent after exact fetch")
    return dict(ok=not missing, head=head, rootTree=plan["rootTree"], rows=len(rows),
                missing_commit=False, missing_blobs=missing, verified_rows=count,
                fetched_commit=fetched_commit, fetched_blobs=fetched_blobs)


# Source-only compatibility for the original, explicitly selected 26.4.1
# Stock runtime. Read the already reviewed reference commit from the local
# object store; never import or execute the product checkout's old controls.
_STOCK_CONTROL_SEEDS = ("port_batch", "importer_cohort", "port_prune")
_STOCK_CONTROL_FLAGS = ("--pf-emi-mirror", "--original-minecraft-metadata")
_STOCK_CONTROL_REMEDIATION = (
    "Select one reviewed compatible Stock control revision and materialize only its reported tracked "
    "controls in a separate clean source cofit; keep product and fixtures unchanged. "
    "Run this preflight again before the ordinary offline Stock helper and both explicit flags."
)


def _stock_control_tree(root, revision, paths):
    import port_delta as delta

    result = delta._public_git(root, "--literal-pathspecs", "ls-tree", "-r", "-z",
                               "--full-tree", revision, "--", *paths)
    if result.returncode or result.stderr or (result.stdout and not result.stdout.endswith(b"\0")):
        raise ValueError("Stock control source metadata unavailable; no lazy fetch")
    rows = {}
    for raw in result.stdout.split(b"\0")[:-1]:
        match = re.fullmatch(rb"([0-7]{6}) (blob|tree|commit) ([0-9a-f]{40})\t([A-Za-z0-9_./-]+)", raw)
        if not match:
            raise ValueError("unsafe Stock control source metadata")
        mode, kind, oid, name = (piece.decode("ascii") for piece in match.groups())
        if name in rows or any(part in ("", ".", "..") for part in name.split("/")):
            raise ValueError("ambiguous Stock control source metadata")
        rows[name] = (mode, kind, oid)
    return rows


def _stock_control_reference_body(root, path, row):
    import port_delta as delta

    if row is None or row[0] not in ("100644", "100755") or row[1] != "blob":
        raise ValueError("missing or nonregular reviewed Stock control: " + path)
    oid = row[2]
    header = _public_source_headers(root, [oid])[oid]
    if header is None or header[0] != "blob" or not 0 < header[1] <= 2 << 20:
        raise ValueError("missing or oversized local reviewed Stock control object: " + path)
    result = delta._public_git(root, "cat-file", "blob", oid)
    raw = result.stdout
    if (result.returncode or result.stderr or len(raw) != header[1]
            or hashlib.sha1(b"blob " + str(len(raw)).encode("ascii") + b"\0" + raw).hexdigest() != oid):
        raise ValueError("changed reviewed Stock control object: " + path)
    return raw


def _stock_control_imports(tree):
    """Startup imports, including module-level conditionals, but not unrelated lazy CLI features."""
    names, pending = set(), list(tree.body)
    while pending:
        node = pending.pop()
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            pending.extend(node.decorator_list)
            pending.extend(ast.iter_child_nodes(node.args))
            if node.returns is not None:
                pending.append(node.returns)
            continue
        if isinstance(node, ast.Lambda):
            continue
        if isinstance(node, ast.Import):
            names.update(alias.name.split(".")[0] for alias in node.names)
        elif isinstance(node, ast.ImportFrom):
            if node.level or not node.module:
                raise ValueError("review relative Stock control import")
            names.add(node.module.split(".")[0])
        elif isinstance(node, ast.Call):
            f = node.func
            if ((isinstance(f, ast.Name) and f.id in ("__import__", "import_module"))
                    or (isinstance(f, ast.Attribute) and f.attr in ("import_module", "spec_from_file_location"))):
                raise ValueError("review dynamic Stock startup import")
        pending.extend(ast.iter_child_nodes(node))
    if any(not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name) for name in names):
        raise ValueError("unsupported Stock control import name")
    return names


def _stock_control_contract(batch, importer):
    # Check the actual delegated entrypoint and option-to-rig contract, not
    # a help substring or an invocation of either script in the old checkout.
    def function(tree, name):
        found = [node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == name]
        if len(found) != 1:
            raise ValueError("review missing or ambiguous Stock control function: " + name)
        return found[0]

    def shape(node):
        return ast.dump(node, include_attributes=False)

    delegations = ast.parse(
        'if argv[:1] == ["--prepare-stock"]:\n'
        '    from importer_cohort import prepare_stock\n'
        '    return prepare_stock(argv[1:])\n'
        'if argv[:1] == ["--run-cohort"]:\n'
        '    from importer_cohort import main as cohort\n'
        '    return cohort(argv[1:])\n').body
    if any(sum(shape(node) == shape(expected) for node in function(batch, "main").body) != 1
           for expected in delegations):
        raise ValueError("review Stock preparation/run delegation in scripts/port_batch.py")
    prep = function(importer, "prepare_stock")
    for option, keywords in (
            (_STOCK_CONTROL_FLAGS[0], {"type": ast.Name(id="Path", ctx=ast.Load()), "default": ast.Constant(None)}),
            (_STOCK_CONTROL_FLAGS[1], {"action": ast.Constant("store_true")})):
        calls = [stmt.value for stmt in prep.body if isinstance(stmt, ast.Expr)
                 and isinstance(node := stmt.value, ast.Call)
                 and isinstance(node.func, ast.Attribute) and node.func.attr == "add_argument"
                 and isinstance(node.func.value, ast.Name) and node.func.value.id == "parser"
                 and node.args and isinstance(node.args[0], ast.Constant) and node.args[0].value == option]
        if len(calls) != 1:
            raise ValueError("review missing or ambiguous exact Stock preparation option: " + option)
        actual = {kw.arg: shape(kw.value) for kw in calls[0].keywords}
        if any(actual.get(key) != shape(value) for key, value in keywords.items()):
            raise ValueError("review changed exact Stock preparation option: " + option)
    statements = ast.parse(
        'if args.pf_emi_mirror is not None:\n'
        '    rig["pf_emi_mirror"] = dict(path=str(args.pf_emi_mirror.absolute()), sha256=PF_EMI_MIRROR_SHA256)\n'
        'if args.original_minecraft_metadata:\n'
        '    rig["original_minecraft_metadata_sha256"] = ORIGINAL_MINECRAFT_METADATA_SHA256\n').body
    bodies = [stmt.body for stmt in prep.body if isinstance(stmt, ast.Try)]
    if not any(all(shape(node) in {shape(item) for item in body} for node in statements) for body in bodies):
        raise ValueError("review changed explicit PF-EMI or original metadata rig binding")
    for name in ("PF_EMI_MIRROR_SHA256", "PF_EMI_MIRROR_VARS", "ORIGINAL_MINECRAFT_METADATA_SHA256",
                 "ORIGINAL_MINECRAFT_METADATA_ENV", "ORIGINAL_MINECRAFT_METADATA_PATH"):
        assignments = [node.value for node in importer.body if isinstance(node, ast.Assign)
                       and any(isinstance(target, ast.Name) and target.id == name for target in node.targets)]
        trusted = getattr(cohort, name, None)
        if (trusted is None or len(assignments) != 1
                or shape(assignments[0]) != shape(ast.parse(repr(trusted), mode="eval").body)):
            raise ValueError("review changed literal Stock runtime pin/context: " + name)


def _stock_control_worktree_file(path, size, digest, oid):
    import stat

    path = safe_path(path)
    before = path.lstat()
    if not stat.S_ISREG(before.st_mode) or before.st_nlink != 1 or before.st_size != size:
        return False
    with path.open("rb") as stream:
        opened = os.fstat(stream.fileno())
        raw = stream.read(size + 1)
        after = os.fstat(stream.fileno())
    identity = lambda info: (info.st_dev, info.st_ino, info.st_size, info.st_mode, info.st_nlink,
                             info.st_mtime_ns, info.st_ctime_ns)
    return (identity(before) == identity(opened) == identity(after) == identity(path.lstat())
            and len(raw) == size and hashlib.sha256(raw).hexdigest() == digest
            and hashlib.sha1(b"blob " + str(size).encode("ascii") + b"\0" + raw).hexdigest() == oid)


def preflight_stock_controls(root: Path, reference_revision: str) -> dict[str, Any]:
    """Check exact original-runtime controls for explicit named Stock scenarios, without a build."""
    import port_delta as delta

    if not isinstance(reference_revision, str) or not _PUBLIC_SOURCE_HEX.fullmatch(reference_revision):
        raise ValueError("an exact reviewed Stock control commit is required")
    root = safe_path(Path(root).absolute(), directory=True)
    origin = delta._public_git(root, "remote", "get-url", "origin")
    if origin.returncode or origin.stderr or origin.stdout not in _PUBLIC_SOURCE_ORIGINS:
        raise ValueError("Stock control preflight requires the canonical public source origin")
    top = delta._public_git(root, "rev-parse", "--show-toplevel")
    head = delta._public_git(root, "rev-parse", "--verify", "HEAD")
    if (top.returncode or top.stderr or Path(top.stdout.decode("utf-8").rstrip("\r\n")).resolve() != root
            or head.returncode or head.stderr or not re.fullmatch(rb"[0-9a-f]{40}\n", head.stdout)):
        raise ValueError("canonical selected Stock worktree and exact HEAD required")
    source_head = head.stdout.decode("ascii").strip()
    delta.public_check_git_tree(root, reference_revision)
    delta.public_check_git_tree(root, source_head)
    original = cohort.port_stock_inputs._RUNTIME_PROOF_CONTROLS
    reference = _stock_control_tree(root, reference_revision, ["scripts", *sorted(original)])
    modules = {path[8:-3]: path for path in reference
               if re.fullmatch(r"scripts/[A-Za-z_][A-Za-z0-9_]*\.py", path)}
    if any(name not in modules for name in _STOCK_CONTROL_SEEDS):
        raise ValueError("missing reviewed Stock control entrypoint")
    pins, trees, imports = {}, {}, set()
    pending = set(_STOCK_CONTROL_SEEDS)
    total = 0
    while pending:
        name = min(pending)
        pending.remove(name)
        if name in trees:
            continue
        path = modules[name]
        if len(trees) >= 128:
            raise ValueError("Stock startup import closure exceeds the reviewed bound")
        raw = _stock_control_reference_body(root, path, reference[path])
        total += len(raw)
        if total > 16 << 20:
            raise ValueError("Stock startup control bytes exceed the reviewed bound")
        pins[path] = (len(raw), hashlib.sha256(raw).hexdigest())
        try:
            tree = ast.parse(raw, filename=path)
        except (SyntaxError, ValueError) as exc:
            raise ValueError("unreadable reviewed Stock control syntax: " + path) from exc
        trees[name] = tree
        names = _stock_control_imports(tree)
        for child in names:
            if any(p.startswith("scripts/" + child + "/") and p.endswith(".py") for p in reference):
                raise ValueError("review nested Stock startup import: " + child)
        imports.update(names)
        pending.update(names.intersection(modules).difference(trees))
    _stock_control_contract(trees["port_batch"], trees["importer_cohort"])
    for path, expected in sorted(original.items()):
        raw = _stock_control_reference_body(root, path, reference.get(path))
        if (len(raw), hashlib.sha256(raw).hexdigest()) != expected:
            raise ValueError("incompatible original Stock reference control: " + path)
        pins[path] = expected

    paths = sorted(pins)
    actual = _stock_control_tree(root, source_head, paths)
    idx = delta._public_git(root, "-c", "core.fsmonitor=false", "--literal-pathspecs",
                             "ls-files", "-v", "--stage", "-z", "--", *paths)
    if idx.returncode or idx.stderr or (idx.stdout and not idx.stdout.endswith(b"\0")):
        raise ValueError("unreadable selected Stock control index")
    index = {}
    for raw in idx.stdout.split(b"\0")[:-1]:
        match = re.fullmatch(rb"([A-Za-z]) ([0-7]{6}) ([0-9a-f]{40}) ([0-3])\t([A-Za-z0-9_./-]+)", raw)
        if not match:
            raise ValueError("ambiguous selected Stock control index")
        mark, mode, oid, stage, path = (piece.decode("ascii") for piece in match.groups())
        if path in index:
            raise ValueError("duplicate or conflicted selected Stock control index")
        index[path] = (mark, mode, oid, stage)
    issues = []
    for path in paths:
        expected = reference[path]
        if actual.get(path) != expected:
            issues.append({"path": path, "reason": "tracked control differs from reviewed reference",
                           "expected_blob": expected[2], "actual_blob": (actual[path][2] if path in actual else None)})
            continue
        if index.get(path) != ("H", expected[0], expected[2], "0"):
            issues.append({"path": path, "reason": "control index is missing, hidden, staged or changed"})
            continue
        try:
            valid = _stock_control_worktree_file(root / path, *pins[path], expected[2])
        except (OSError, ValueError):
            valid = False
        if not valid:
            issues.append({"path": path, "reason": "missing, linked or changed working control bytes"})
    # The named scenario entrypoint imports from scripts/. Refuse a local
    # shadow of any startup import, rather than hashing/reading that shadow.
    script_dir = safe_path(root / "scripts", directory=True)
    names = imports | set(trees)
    for child in sorted(script_dir.iterdir()):
        name = child.name
        stem = name.split(".")[0]
        if stem not in names:
            continue
        if name == stem + ".py" and modules.get(stem) in pins:
            continue
        if name == stem or re.fullmatch(re.escape(stem) + r"(?:\.[A-Za-z0-9_-]+)*\.(?:py|pyc|pyo|so|pyd)", name):
            issues.append({"path": "scripts/" + name, "reason": "unexpected local Stock import shadow"})
    pycache = script_dir / "__pycache__"
    if pycache.is_symlink():
        issues.append({"path": "scripts/__pycache__", "reason": "linked Stock import cache"})
    elif pycache.is_dir():
        for child in sorted(pycache.iterdir()):
            if child.suffix == ".pyc" and child.name.split(".")[0] in names:
                issues.append({"path": "scripts/__pycache__/" + child.name, "reason": "unverified compiled Stock control"})
    end = delta._public_git(root, "rev-parse", "--verify", "HEAD")
    if end.returncode or end.stderr or end.stdout != head.stdout:
        raise ValueError("selected Stock source HEAD changed during preflight")
    return {"ok": not issues, "source_head": source_head, "stock_control_revision": reference_revision,
            "required_flags": list(_STOCK_CONTROL_FLAGS), "startup_modules": len(trees),
            "control_files": len(pins), "issues": issues, "remediation": _STOCK_CONTROL_REMEDIATION,
            "runtime_ready": False, "gameplay": "not_run"}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("targets", nargs="*", type=Path, help="cohort JSON, scenario text, or one pinned public donor JSON")
    parser.add_argument("--root", type=Path, default=None, help="checkout root (defaults to repo root)")
    parser.add_argument("--harness", type=Path, default=None, help="optional moddedmc-harness for stock syntax check")
    parser.add_argument("--check-pins", action="store_true", help="verify pinned binary/mod SHA-256 digests")
    parser.add_argument("--public-source-plan-sha256",
                        help="Read one independently reviewed public donor JSON plan by exact SHA-256")
    parser.add_argument("--provision-public-source", action="store_true",
                        help="Explicitly fetch only exact missing approved public donor objects")
    parser.add_argument("--draft-public-source-plan", type=Path,
                        help="Write a new canonical draft from explicitly selected donor rows; not admission")
    parser.add_argument("--draft-input-sha256", help="Exact raw candidate JSON SHA-256 for draft authoring")
    parser.add_argument("--cofit-inventory", type=Path,
                        help="Optional separate explicitly selected mod Git row inventory for named draft digest domains")
    parser.add_argument("--cofit-inventory-sha256", help="Exact raw inventory JSON SHA-256 for draft authoring")
    parser.add_argument("--cofit-scope", type=Path,
                        help="Optional explicitly selected public cofit scope JSON for named source receipt domains")
    parser.add_argument("--cofit-scope-sha256", help="Exact raw scope JSON SHA-256 for draft authoring")
    parser.add_argument("--cofit-scope-root", type=Path,
                        help="Exact local Git checkout for read-only scoped source analysis; no provision")
    parser.add_argument("--stock-controls", action="store_true",
                        help="Read-only original Stock source-control preflight for explicit named scenarios")
    parser.add_argument("--stock-control-revision",
                        help="Exact already reviewed local Git commit for the compatible Stock controls")
    args = parser.parse_args(argv)
    draft_inputs = (args.draft_public_source_plan, args.draft_input_sha256,
                    args.cofit_inventory, args.cofit_inventory_sha256,
                    args.cofit_scope, args.cofit_scope_sha256, args.cofit_scope_root)
    if any(value is not None for value in draft_inputs):
        if (args.draft_public_source_plan is None or args.draft_input_sha256 is None or len(args.targets) != 1
                or args.root is not None or args.harness is not None or args.check_pins
                or args.stock_controls or args.stock_control_revision is not None
                or args.public_source_plan_sha256 is not None or args.provision_public_source):
            parser.error("draft authoring requires one candidate, --draft-input-sha256, and --draft-public-source-plan; "
                         "no strict preflight or provision flags")
        try:
            report = write_public_source_draft(args.targets[0], args.draft_input_sha256, args.draft_public_source_plan,
                                               inventory_path=args.cofit_inventory,
                                               inventory_sha256=args.cofit_inventory_sha256,
                                               scope_path=args.cofit_scope, scope_sha256=args.cofit_scope_sha256,
                                               scope_root=args.cofit_scope_root)
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            report = dict(ok=False, draft=True, admission=False, git_membership_verified=False,
                          content_verified=False, provisioned=False, error=str(exc)[:400])
        print(json.dumps(report, indent=2))
        return 0 if report["ok"] else 1
    if args.stock_controls or args.stock_control_revision is not None:
        if (not args.stock_controls or args.root is None or not args.stock_control_revision
                or args.targets or args.harness is not None or args.check_pins
                or args.public_source_plan_sha256 is not None or args.provision_public_source):
            parser.error("Stock control preflight requires --stock-controls, --root and --stock-control-revision only")
        try:
            report = preflight_stock_controls(args.root, args.stock_control_revision)
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            report = {"ok": False, "error": str(exc)[:400], "remediation": _STOCK_CONTROL_REMEDIATION,
                      "runtime_ready": False, "gameplay": "not_run"}
        print(json.dumps(report, indent=2))
        return 0 if report["ok"] else 1
    if not args.targets:
        parser.error("one or more cohort, scenario or reviewed donor targets required")
    root = (args.root or nb.ROOT).resolve()

    if args.public_source_plan_sha256 is not None or args.provision_public_source:
        if (not args.public_source_plan_sha256 or not _PUBLIC_SOURCE_SHA.fullmatch(args.public_source_plan_sha256)
                or len(args.targets) != 1 or args.targets[0].suffix.lower() != ".json"
                or args.harness is not None or args.check_pins):
            parser.error("public source preflight requires one JSON target and its exact reviewed SHA-256")
        try:
            target = safe_path(args.targets[0].absolute())
            plan, digest = cohort.read_pinned_json(target, args.public_source_plan_sha256)
            report = preflight_public_source(args.root or nb.ROOT, plan, provision=args.provision_public_source)
            report["plan_sha256"] = digest
        except (ValueError, OSError, subprocess.SubprocessError) as exc:
            report = dict(ok=False, error=str(exc)[:400])
        print(json.dumps(report, indent=2))
        return 0 if report["ok"] else 1

    t0 = time.monotonic()
    all_issues: list[dict[str, Any]] = []
    checked = 0
    for target in args.targets:
        resolved = target if target.is_absolute() else (Path.cwd() / target)
        if resolved.suffix.lower() == ".json":
            plan = cohort.read_json(safe_path(resolved))
            res = preflight_cohort(
                root, plan, require_files=True, check_pins=args.check_pins, check_harness=args.harness is not None,
            )
            checked += res["checked_cases"]
            all_issues.extend(res["issues"])
        elif "tests/client" in resolved.as_posix() or "tests\\client" in str(resolved):
            checked += 1
            all_issues.extend(preflight_stock_scenario(resolved, root=root, harness=args.harness))
        else:
            checked += 1
            all_issues.extend(preflight_native_scenario(resolved, root=root))

    report = dict(
        ok=not all_issues,
        elapsed_s=round(time.monotonic() - t0, 3),
        checked_cases=checked,
        issues=all_issues[:32],
        omitted_issues=max(0, len(all_issues) - 32),
    )
    print(json.dumps(report, indent=2))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
