"""Run trusted client fixtures in isolated worlds against one pinned selection of native packages."""

import concurrent.futures
import hashlib
import json
import os
import queue
import re
import threading
import subprocess
import sys
import tempfile
import time
import zipfile
from collections import Counter
from fnmatch import fnmatchcase
from pathlib import Path

import port_actions
import port_art
import port_checks
import port_jar
import port_probe
import port_server
import port_trial

SHARED = {"minecraft", "moddedmc", "c", "forge", "neoforge"}
SETUP = re.compile(
    r"^cmd\s+(?:setblock(?:\s+\S+){3}|fill(?:\s+\S+){6}|give\s+\S+|summon|"
    r"item\s+replace\s+(?:entity\s+\S+|block(?:\s+\S+){3})\s+\S+\s+with)"
    r"\s+([a-z0-9_.-]+):([a-z0-9_./-]+)(?=[\s\[{]|$)")


def setup_resources(lines):
    """Find direct commands that depend on another package before starting the client."""
    needed = {}
    for number, line in enumerate(lines, 1):
        match = SETUP.match(line.strip())
        if match and match[1] not in SHARED:
            needed.setdefault(match[1], dict(line=number, resource=f"{match[1]}:{match[2]}"))
    return needed


def preflight(cases, selected, directory):
    """Only identify unambiguous workspace owners. Never enable a package on a fixture's behalf."""
    wanted = {ns for row in cases for ns in row["setup"]}
    if directory is not None:
        for name in selected:
            with zipfile.ZipFile(port_jar.safe_path(directory / f"{name}.mmc")) as archive:
                wanted.difference_update(port_art.namespaces(archive))
    if not wanted:
        return
    owners = {ns: set() for ns in wanted}
    for assets in (port_trial.ROOT / "mods").glob("*/resources/assets"):
        port = assets.parent.parent
        if not port_checks.valid_package(port.name) or not (port / "Cargo.toml").is_file():
            continue
        for folder in assets.iterdir():
            if folder.name in wanted and folder.is_dir():
                owners[folder.name].add(port.name)
    for row in cases:
        missing = {}
        for ns, evidence in row["setup"].items():
            if ns not in owners or len(owners[ns]) != 1:
                continue
            name, = owners[ns]
            if name not in selected and re.sub("[-_]", "", name) == re.sub("[-_]", "", ns):
                missing[name] = evidence
        if missing:
            reason = "; ".join(f"line {m['line']} uses {m['resource']}, add --with-package {name}"
                               for name, m in sorted(missing.items()))
            row.update(status="blocked", reason=reason, missing=missing)


def fixtures(patterns):
    """Only visit named directories. A bare * stays in tests/client."""
    if not patterns or any(not re.fullmatch(r"(?:[a-z0-9_-]+/)*[a-z0-9_*-]+", p) for p in patterns):
        raise ValueError("expected client scenario names or * patterns in a named directory")
    base = port_actions.TESTS / "client"
    for folder in sorted({p.rpartition("/")[0] for p in patterns}):
        directory = port_jar.safe_path(base / folder, directory=True)
        for path in sorted(directory.glob("*.txt")):
            name = path.relative_to(base).with_suffix("").as_posix()
            if not port_actions.CLIENT_SCENARIO.fullmatch(name):
                continue
            hits = {p for p in patterns if p.rpartition("/")[0] == folder and fnmatchcase(name, p)}
            if hits:
                yield name, path, hits


def scenes(patterns, namespaces):
    """Wildcards require an actual resource reference. Exact names also allow passive observations."""
    cases, matched = [], set()
    for name, path, hits in fixtures(patterns):
        raw = port_jar.safe_path(path).read_bytes()
        lines = raw.decode("utf-8-sig").splitlines()
        commands = "\n".join(line for line in lines if not line.lstrip().startswith("#"))
        used = namespaces.intersection(re.findall(r"(?<![\w.-])([a-z0-9_.-]+):[a-z0-9_./-]+", commands))
        if not used:
            if name not in patterns:
                continue
            hits = {name}
        if not re.search(r"(?m)^\s*client(?:-step)?\s+", commands):
            continue
        matched.update(hits)
        cases.append(dict(scenario=name, sha256=hashlib.sha256(raw).hexdigest(), namespaces=sorted(used),
                          setup=setup_resources(lines),
                          rigs=bool(re.search(r'"rig"\s*:\s*true\b', commands)), status="pending"))
    if missing := set(patterns) - matched:
        raise ValueError(f"no subject client scenario matches {sorted(missing)}")
    return cases


def select(entries, args):
    releases, namespaces = [], set()
    for entry in entries:
        if "against" in entry:
            raise ValueError("use current releases for explicit client scenarios")
        port = Path(entry["port"])
        for base in ("assets", "data"):
            root = port / "resources" / base
            if root.is_dir():
                namespaces.update(p.name for p in root.iterdir() if p.is_dir() and port_jar.identifier(p.name))
        jar = Path(entry["jar"]).resolve(strict=True)
        if os.pathsep in str(jar):
            raise ValueError("release path contains an asset search-path separator")
        releases.append(dict(package=port_probe.package_name(port), jar=str(jar), sha256=port_server.digest(jar)))
    names = sorted({r["package"] for r in releases} | set(args.with_package))
    if not names or not all(map(port_checks.valid_package, names)):
        raise ValueError("expected named native packages")
    cases = scenes(args.scenario, namespaces - SHARED)
    dependencies = (port_checks.workspace_dependencies(entries, names) if args.verify_client is None
                    else port_checks.boot_dependencies(args.verify_client, names))
    return dict(kind="client", releases=releases, dependencies=dependencies, client=[], cases=cases,
                packaged_only=not args.release_art, status="listed")


def outcome(data, code):
    """A launcher exit or a stray PASS line cannot stand in for an actual client interaction."""
    steps = data.get("steps") if isinstance(data, dict) else None
    if not isinstance(steps, list) or not all(isinstance(s, dict) and isinstance(s.get("step"), str) for s in steps):
        raise ValueError("invalid client harness report")
    completed = [s for s in steps if s.get("status") == "PASS"]
    played = any(s["step"].startswith(("client ", "client-step ")) for s in completed)
    passed = (not code and data.get("status") == "PASS" and played
              and len(completed) == len(steps) and not data.get("error"))
    result = dict(status="passed" if passed else "failed", steps=len(completed),
                  total_steps=len(steps), run=data.get("directory"))
    if not passed:
        step = next((s for s in steps if s.get("status") not in ("PASS", "NOT_RUN")), {})
        reason = step.get("detail") or data.get("error") or (
            f"client harness exited with {code}" if code else "incomplete client run")
        result["first"] = dict(line=step.get("line"), phase="client", step=step.get("step", "client launch"),
                               reason=str(reason)[:800])
    return result


def run(row, root, server, bot, harness, env, port):
    path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
    record = root / "reports" / (row["scenario"] + ".json")
    row["directory"] = str(record)
    start = time.monotonic()
    try:
        if port_server.digest(port_jar.safe_path(path)) != row["sha256"]:
            raise ValueError("client fixture changed after selection")
        port_jar.safe_path(record.parent, directory=True).mkdir(parents=True, exist_ok=True)
        command = port_server.client_command(harness, path, server, bot, root / "mods", port, root / "runs")
        with record.open("xb") as output, record.with_suffix(".log").open("xb") as stderr:
            result = subprocess.run(command, env=dict(env, MODDEDMC_TESTKIT_RIGS="1" if row["rigs"] else "0"),
                                    cwd=port_trial.ROOT, stdout=output, stderr=stderr)
        if port_server.digest(path) != row["sha256"]:
            raise ValueError("client fixture changed during run")
        row.update(outcome(json.loads(record.read_bytes()), result.returncode))
    except (OSError, ValueError, RuntimeError) as error:
        row.update(status="failed", first=dict(step="client harness", reason=f"{error}. See {record.with_suffix('.log')}"))
    row["seconds"] = round(time.monotonic() - start, 2)


def verify(entries, args):
    report = select(entries, args)
    port_checks.retry_cases(report, getattr(args, "retry_from", None))
    preflight(report["cases"], report["dependencies"], args.verify_client)
    if not args.json:
        port_checks.retry_scope(report)
    if args.list_scenarios:
        counts = Counter(r["status"] for r in report["cases"])
        report["counts"] = dict(counts)
        if args.json:
            print(json.dumps(report, sort_keys=True))
        else:
            for row in report["cases"]:
                print(row["scenario"], row.get("reason") or ", ".join(row["namespaces"]) or "explicit")
            print(f"{counts['pending']} available, {counts['blocked']} blocked with {', '.join(report['dependencies'])}")
        return int(bool(counts["blocked"]))
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="client-", dir=parent))
    path = root / "results.json"

    def save():
        path.write_text(json.dumps(report, sort_keys=True, indent=2) + "\n", encoding="utf-8")

    print(f"Client results: {path}", flush=True, file=sys.stderr if args.json else sys.stdout)
    if all(row["status"] == "blocked" for row in report["cases"]):
        report["status"] = "failed"
        save()
        if args.json:
            print(json.dumps(report, sort_keys=True))
        else:
            for row in report["cases"]:
                port_checks.show_case(row)
        return 1
    server, bot = port_trial.binaries(args)
    harness = server.with_name("moddedmc-harness" + server.suffix)
    files = [server, bot, harness, port_trial.ROOT / "scripts/client.ps1"]
    if args.verify_client is None:
        failures = port_trial.build_workspace_mods(root, report["dependencies"])
        if failures:
            raise RuntimeError("; ".join(f"{n}: {why}" for n, why in failures.items()))
        report["built"] = sorted(report["dependencies"])
    else:
        (root / "mods").mkdir()
        for name in report["dependencies"]:
            port_probe.stage_package(name, root, args.verify_client, None)
    files.extend(root / "mods" / f"{name}.mmc" for name in report["dependencies"])
    if port_checks.boot_dependencies(root / "mods", report["dependencies"]) != report["dependencies"]:
        raise ValueError("client package dependencies changed after preflight")
    report["inputs"] = {p.name: port_server.digest(p) for p in files}
    report["status"] = "pending"
    assets = [r["jar"] for r in report["releases"]] if args.release_art else []
    env = dict(os.environ, MODDEDMC_PACKAGED_ASSETS_ONLY="0" if assets else "1",
               MODDEDMC_ASSET_JARS=os.pathsep.join(assets), MMC_CLIENT_WAIT="block")
    save()
    jobs_raw = getattr(args, "jobs", None)
    if jobs_raw is None:
        jobs_raw = os.environ.get("MMC_PORT_JOBS", "").strip() or "1"
    jobs = int(jobs_raw)
    if jobs < 1:
        raise ValueError("jobs must be positive")
    runnable = [row for row in report["cases"] if row["status"] != "blocked"]
    if jobs == 1 or len(runnable) <= 1:
        for row in report["cases"]:
            if row["status"] != "blocked":
                run(row, root, server, bot, harness, env, args.port_number)
                save()
            if not args.json:
                port_checks.show_case(row)
    else:
        workers = min(jobs, len(runnable))
        if args.port_number + (workers - 1) * 2 + 1 > 65535:
            raise ValueError("port range exhausted for parallel --jobs")
        if not args.json:
            for row in report["cases"]:
                if row["status"] == "blocked":
                    port_checks.show_case(row)
        ports = queue.Queue()
        for slot in range(workers):
            ports.put(args.port_number + slot * 2)
        io_lock = threading.Lock()

        def run_one(row):
            port = ports.get()
            try:
                run(row, root, server, bot, harness, env, port)
            finally:
                ports.put(port)
            with io_lock:
                save()
                if not args.json:
                    port_checks.show_case(row)

        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            list(pool.map(run_one, runnable))
    if (any(port_server.digest(p) != report["inputs"][p.name] for p in files)
            or any(port_server.digest(Path(r["jar"])) != r["sha256"] for r in report["releases"])):
        report["reason"] = "client inputs changed during the batch"
    passed = all(r["status"] == "passed" for r in report["cases"]) and "reason" not in report
    report["status"] = "client checks passed" if passed else "failed"
    save()
    if args.json:
        print(json.dumps(report, sort_keys=True))
    else:
        print(report.get("reason", report["status"]))
    return int(not passed)
