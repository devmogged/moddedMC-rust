#!/usr/bin/env python3
"""Synchronous <2s pre-flight validator for native/stock cohorts and scenario fixtures.

Catches bad fixtures, impossible matchers, teleport-centering contradictions, UUID
shape errors, kit mismatches, and missing screen art BEFORE a job enters the VM queue
and burns 60-110s on a worker slot.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys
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


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("targets", nargs="+", type=Path, help="cohort.json plan(s) or scenario .txt file(s)")
    parser.add_argument("--root", type=Path, default=None, help="checkout root (defaults to repo root)")
    parser.add_argument("--harness", type=Path, default=None, help="optional moddedmc-harness for stock syntax check")
    parser.add_argument("--check-pins", action="store_true", help="verify pinned binary/mod SHA-256 digests")
    args = parser.parse_args(argv)
    root = (args.root or nb.ROOT).resolve()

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
