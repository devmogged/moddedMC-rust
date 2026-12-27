"""Run trusted client fixtures in isolated worlds against one pinned selection of native packages."""

import concurrent.futures
import hashlib
import json
import os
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
import port_audit
import port_capacity
import port_checks
import port_jar
import port_probe
import port_prune
import port_screen_art
import port_server
import port_trial

SHARED = {"minecraft", "moddedmc", "c", "forge", "neoforge"}
SETUP = re.compile(
    r"^cmd\s+(?:setblock(?:\s+\S+){3}|fill(?:\s+\S+){6}|give\s+\S+|summon|"
    r"item\s+replace\s+(?:entity\s+\S+|block(?:\s+\S+){3})\s+\S+\s+with)"
    r"\s+([a-z0-9_.-]+):([a-z0-9_./-]+)(?=[\s\[{]|$)")


def check_client_actions(lines, name):
    """Catch deterministic runner and Testkit refusals that validate-client cannot see."""
    connected = False
    for number, raw in enumerate(lines, 1):
        step = raw.strip()
        if step == "restart" and connected:
            raise ValueError(f"{name}:{number}: client disconnect required before restart")
        match = re.match(r"^client(?:-step\s+[0-9]+)?\s+(\w+)(?:\s+|$)", step)
        if not match:
            continue
        action = match[1]
        if action in ("join", "reconnect", "disconnect"):
            connected = action != "disconnect"
        elif action == "slot_click":
            try:
                args = json.loads(step[match.end():] or "{}")
            except ValueError:
                continue  # The harness reports JSON syntax errors.
            if not isinstance(args, dict):
                continue
            # Testkit.slotClick reads button through Wire.integer even for SWAP.
            for field, maximum in (("slot", 2147483647), ("button", 1)):
                value = args.get(field)
                if type(value) not in (int, float) or not 0 <= value <= maximum or int(value) != value:
                    raise ValueError(f"{name}:{number}: slot_click needs integer {field} in 0..{maximum}")
            if args.get("mode", "pickup") not in ("pickup", "quick_move", "swap", "throw"):
                raise ValueError(f"{name}:{number}: unsupported slot_click mode")


def setup_resources(lines):
    """Find direct commands that depend on another package before starting the client."""
    needed = {}
    for number, line in enumerate(lines, 1):
        match = SETUP.match(line.strip())
        if match and match[1] not in SHARED:
            needed.setdefault(match[1], dict(line=number, resource=f"{match[1]}:{match[2]}"))
    return needed


def setup_packages(cases, selected=(), directory=None):
    """Yield unambiguous workspace owners of setup commands, without enabling packages."""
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
            yield row, missing


def preflight(cases, selected, directory):
    for row, missing in setup_packages(cases, selected, directory):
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
        if screens := port_screen_art.required_screens(lines):
            cases[-1]["required_screens"] = screens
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


def harness_report(record, stderr, code):
    """A parser or launcher error may prevent the harness from writing JSON at all."""
    try:
        return json.loads(record.read_bytes())
    except ValueError as error:
        with stderr.open("rb") as stream:
            size = stream.seek(0, os.SEEK_END)
            stream.seek(0)
            detail = stream.read(800)
            if size > 800:
                stream.seek(-400, os.SEEK_END)
                detail = detail[:400] + b" ... " + stream.read(400)
        message = detail.decode("utf-8", errors="replace").strip()
        raise ValueError(f"client harness exit {code}, invalid report: {message or error}") from error


def _trial_run(trial, directory):
    if trial is None or not isinstance(directory, str):
        return None
    run = Path(directory)
    if run.is_absolute() and run != trial and run.is_relative_to(trial) and ".." not in run.parts:
        return run


def launcher_signal(trial, directory):
    """Return only a known exception type from this run. Never copy launcher log text."""
    if not (run := _trial_run(trial, directory)):
        return None
    try:
        with port_jar.safe_path(run / "launcher.log").open("rb") as stream:
            size = stream.seek(0, os.SEEK_END)
            stream.seek(max(0, size - 256 * 1024))
            tail = stream.read(256 * 1024)
    except (OSError, ValueError, RuntimeError):
        return None
    # The terminal cause is more useful than an earlier warning from an optional integration.
    names = "|".join(port_audit.LAUNCH_ERRORS).encode("ascii")
    errors = re.findall(rb"(?m)^(?:Caused by: )?java\.lang\.(" + names + rb")\b", tail)
    return errors[-1].decode("ascii") if errors else None


# Match the native failure receipt and diagnose display budget.
_MAX_REPLIES = 3
_REPLY_CHARS = 240
_PRIVATE = re.compile(r"://|password|passwd|credential|authorization|bearer |secret|token|cookie|api[_-]?key", re.I)
_NUMBER = r"[-+]?\d+(?:\.\d+)?(?:[eE][-+]?\d+)?[bBsSlLfFdD]?"
_DATA = re.compile(r"(?<=has the )following (?:entity|block|storage) data: "
                   rf"(?:true|false|{_NUMBER}|\[{_NUMBER}, {_NUMBER}, {_NUMBER}\])\Z")
_FEEDBACK = re.compile(r"Test (?:passed|failed)(?:\. Count: \d+)?|The game time is \d+ tick\(s\)")
_REJECTIONS = ("No entity was found", "No player was found", "That position is not loaded",
               "Unknown command", "Unknown or incomplete command", "Incorrect argument",
               "Invalid argument", "Invalid NBT path element", "Could not set the block")


def _feedback(output):
    """Keep only known server feedback. Command output can also contain chat, arbitrary NBT or logs."""
    for line in reversed(output):
        if len(line) > _REPLY_CHARS or not line.isprintable() or _PRIVATE.search(line):
            continue
        if match := _DATA.search(line):
            yield match[0]
        elif _FEEDBACK.fullmatch(line):
            yield line
        elif prefix := next((p for p in _REJECTIONS if line.startswith(p)), None):
            yield prefix
        elif line.startswith("Found no elements matching ") and "harness_fence_" not in line:
            yield "Found no elements matching"
        elif line.startswith("Can't get ") and line.endswith("tag doesn't exist"):
            yield "tag doesn't exist"


def _output(row):
    result = row.get("result")
    lines = result.get("output") if isinstance(result, dict) else None
    if isinstance(lines, list) and all(isinstance(line, str) for line in lines):
        return lines


def _earlier_reads(steps, index):
    # Silent execute chains often follow explicit readbacks and a gametime fence.
    # Never carry an old observation across a write, client action, tick or restart.
    condition = steps[index]["step"].partition(" run ")[0]
    for i in range(index - 1, -1, -1):
        row = steps[i]
        text = row["step"]
        if row.get("status") != "PASS":
            break
        if re.match(r"expect\s", text) or text in ("cmd time query gametime", "probe time query gametime"):
            continue
        query = re.fullmatch(r"(?:cmd|probe) data get (entity \w+|block -?\d+ -?\d+ -?\d+) ([\w.]+)", text)
        if not query:
            break
        if len(text) > _REPLY_CHARS or _PRIVATE.search(text):
            continue
        field = rf"(?:if|unless) data {re.escape(query[1])} \{{?{re.escape(query[2])}(?:[:\[. ]|$)"
        if not re.search(field, condition):
            continue
        output = _output(row)
        if output and len(output) == 1:
            reply = next(_feedback(output), None)
            if reply and reply.startswith(f"following {query[1].split()[0]} data:"):
                yield f"Earlier {query[1]} {query[2]}: {reply}"


def _console_context(steps, index):
    failed = steps[index]
    if failed.get("status") != "FAIL":
        return {}
    if re.match(r"expect\s", failed["step"]):
        if (not index or steps[index - 1].get("status") != "PASS"
                or not str(failed.get("detail")).startswith("console did not match ")):
            return {}
        index -= 1
    source = steps[index]
    if not re.match(r"(?:cmd|probe)\s", source["step"]) or _PRIVATE.search(source["step"]):
        return {}
    output = _output(source)
    if output is None:
        return {}
    console = dict(output_lines=len(output))
    if type(source.get("line")) is int:
        console["line"] = source["line"]
    if re.match(r"start(?:\s|$)", steps[0]["step"]) and steps[0].get("status") == "PASS":
        console["boot"] = 1 + sum(1 for i in range(index) if steps[i].get("status") == "PASS"
                                  and re.match(r"restart(?:\s|$)", steps[i]["step"]))
    # A command's fenced output is narrower than the harness's entire expect window.
    samples = _feedback(output)
    if not output and re.match(r"(?:cmd|probe)\s+/?(?:minecraft:)?execute\s", source["step"]):
        samples = _earlier_reads(steps, index)
    replies = []
    for reply in samples:
        if len(reply) <= _REPLY_CHARS and reply not in replies:
            replies.append(reply)
            if len(replies) == _MAX_REPLIES:
                break
    return dict(console=console, replies=replies) if replies else dict(console=console)


def outcome(data, code, trial=None):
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
        index = next((i for i, s in enumerate(steps) if s.get("status") not in ("PASS", "NOT_RUN")), len(steps))
        step = steps[index] if index < len(steps) else {}
        reason = step.get("detail") or data.get("error") or (
            f"client harness exited with {code}" if code else "incomplete client run")
        result["first"] = dict(line=step.get("line"), phase="client", step=step.get("step", "client launch"),
                               reason=str(reason)[:800])
        if step:
            previous = next((s for s in reversed(steps[:index]) if s.get("status") == "PASS"), None)
            if previous and not _PRIVATE.search(previous["step"]) and previous["step"][:300].isprintable():
                result["first"]["previous"] = previous["step"][:300]
            result["first"].update(_console_context(steps, index))
        if not step or "client disconnected" in str(reason) or "client reply deadline" in str(reason):
            if signal := launcher_signal(trial, result["run"]):
                result["first"]["launcher_signal"] = signal
    return result


def prior_context(trial, directory, scene, first):
    """Recover only diagnostic fields from this case's retained report, without replaying it."""
    from importer_cohort import read_json
    run = _trial_run(trial, directory)
    if not run or not isinstance(first, dict):
        return {}
    try:
        report = read_json(port_jar.safe_path(run / "report.json"))
        if (type(first.get("line")) is not int or not first.get("step") or not first.get("reason")
                or not isinstance(report, dict) or report.get("directory") != directory
                or report.get("scenario") != str(scene) or report.get("status") not in ("FAIL", "BLOCKED")):
            return {}
        saved = outcome(report, 0, trial).get("first", {})
        if type(saved.get("line")) is not int or any(saved.get(k) != first[k] for k in ("step", "line", "reason")):
            return {}
        return {k: saved[k] for k in ("previous", "console", "replies", "launcher_signal") if k in saved}
    except FileNotFoundError:
        reason = str(first.get("reason"))
        if "client disconnected" in reason or "client reply deadline" in reason:
            if signal := launcher_signal(trial, directory):
                return dict(launcher_signal=signal)
        return {}
    except (OSError, ValueError, RuntimeError):
        return {}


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
        row.update(outcome(harness_report(record, record.with_suffix(".log"), result.returncode),
                           result.returncode, root / "runs"))
    except (OSError, ValueError, RuntimeError) as error:
        row.update(status="failed", first=dict(step="client harness", reason=f"{error}. See {record.with_suffix('.log')}"))
    row["seconds"] = round(time.monotonic() - start, 2)


def _uses_client_config(row):
    path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
    try:
        raw = port_jar.safe_path(path).read_bytes().decode("utf-8-sig")
    except OSError:
        return True
    return uses_client_config(raw)


def uses_client_config(raw):
    return bool(re.search(r"(?m)^\s*client-config(?:-file)?\s+", raw))


def run_batch(rows, root, server, bot, harness, env, port):
    """Retain diagnostic warm runs; final qualification needs authenticated per-case launch authority."""
    paths = []
    batch_record = root / "reports" / f"batch-{port}.json"
    start = time.monotonic()
    try:
        for row in rows:
            path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
            if port_server.digest(port_jar.safe_path(path)) != row["sha256"]:
                raise ValueError(f"{row['scenario']}: client fixture changed after selection")
            record = root / "reports" / (row["scenario"] + ".json")
            row["directory"] = str(record)
            port_jar.safe_path(record.parent, directory=True).mkdir(parents=True, exist_ok=True)
            paths.append(path)
        batch_record.parent.mkdir(parents=True, exist_ok=True)
        command = port_server.client_batch_command(harness, paths, server, bot, root / "mods", port, root / "runs")
        rigs_flag = "1" if rows[0]["rigs"] else "0"
        with batch_record.open("xb") as output, batch_record.with_suffix(".log").open("xb") as stderr:
            result = subprocess.run(command, env=dict(env, MODDEDMC_TESTKIT_RIGS=rigs_flag),
                                    cwd=port_trial.ROOT, stdout=output, stderr=stderr)
        reports = harness_report(batch_record, batch_record.with_suffix(".log"), result.returncode)
        if not isinstance(reports, list) or len(reports) != len(rows):
            raise ValueError("invalid client-batch harness report count")
        elapsed = round((time.monotonic() - start) / len(rows), 2)
        for row, path, data in zip(rows, paths, reports):
            if port_server.digest(path) != row["sha256"]:
                raise ValueError(f"{row['scenario']}: client fixture changed during run")
            record = root / "reports" / (row["scenario"] + ".json")
            record.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
            row.update(outcome(data, result.returncode, root / "runs"))
            row["warm_observation"] = dict(qualification="exploratory",
                                           aggregate_exit=result.returncode,
                                           reported_status=data.get("status"))
            if row["status"] == "passed":
                row.update(status="failed", first=dict(
                    step="warm client evidence",
                    reason="exploratory warm run; authenticated per-case launch and fresh equivalence required"))
            row["seconds"] = elapsed
    except (OSError, ValueError, RuntimeError) as error:
        elapsed = round((time.monotonic() - start) / max(1, len(rows)), 2)
        for row in rows:
            if row.get("status") == "pending":
                row.update(status="failed",
                           first=dict(step="client-batch harness",
                                      reason=f"{error}. See {batch_record.with_suffix('.log')}"),
                           seconds=elapsed)


def preflight_syntax(rows, harness):
    """A late parser error in client-batch discards the entire batch's stdout report."""
    from importer_cohort import stock_syntax
    selected = []
    for row in rows:
        path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
        try:
            if port_server.digest(port_jar.safe_path(path)) != row["sha256"]:
                raise ValueError("client fixture changed after selection")
            check_client_actions(path.read_text(encoding="utf-8-sig").splitlines(), row["scenario"])
            selected.append((row, path))
        except (OSError, ValueError, RuntimeError) as error:
            row.update(status="blocked", reason=str(error)[:800])

    def validate(group):
        try:
            stock_syntax(harness, [path for _, path in group], port_trial.ROOT)
        except PermissionError:
            raise
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            message = str(error).partition("\nmoddedmc-harness run ")[0]
            if message.endswith("unknown subcommand validate-client"):
                raise ValueError(f"update {harness} to support validate-client") from error
            # The parser stops at the first error. Split only rejected groups,
            # including command lines too long for the host, until each case is known.
            if len(group) > 1:
                middle = len(group) // 2
                validate(group[:middle])
                validate(group[middle:])
                return
            if _PRIVATE.search(message):
                message = "Check this fixture locally with moddedmc-harness validate-client"
            row, _ = group[0]
            row.update(status="blocked", reason=message[:800])

    if selected:
        validate(selected)


def check_packaged_screens(rows, packages):
    for row in rows:
        if row["status"] == "pending" and row.get("required_screens"):
            try:
                port_screen_art.check_screens(row["required_screens"], packages)
            except ValueError as error:
                row.update(status="blocked", reason=str(error)[:800])


def verify(entries, args):
    report = select(entries, args)
    port_checks.retry_cases(report, getattr(args, "retry_from", None))
    preflight(report["cases"], report["dependencies"], args.verify_client)
    if not args.release_art and args.verify_client is not None:
        check_packaged_screens(report["cases"], [args.verify_client / f"{name}.mmc" for name in report["dependencies"]])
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
    runnable = [row for row in report["cases"] if row["status"] != "blocked"]
    if runnable:
        server, bot = port_trial.binaries(args)
        harness = server.with_name("moddedmc-harness" + server.suffix)
        launcher = port_trial.ROOT / "scripts/client.ps1"
        for path in (harness, launcher):
            if not path.is_file():
                raise ValueError(f"missing client input {path}")
        if not 1024 <= args.port_number < 65535:
            raise ValueError("client harness requires --port-number from 1024 to 65534")
        preflight_syntax(runnable, harness)
        runnable = [row for row in runnable if row["status"] != "blocked"]
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="client-", dir=parent))
    path = root / "results.json"

    def save():
        path.write_text(json.dumps(report, sort_keys=True, indent=2) + "\n", encoding="utf-8")

    print(f"Client results: {path}", flush=True, file=sys.stderr if args.json else sys.stdout)
    if not runnable:
        report["status"] = "failed"
        save()
        if args.json:
            print(json.dumps(report, sort_keys=True))
        else:
            for row in report["cases"]:
                port_checks.show_case(row)
        return 1
    if args.verify_client is None:
        failures = port_trial.build_workspace_mods(root, report["dependencies"])
        if failures:
            raise RuntimeError("; ".join(f"{n}: {why}" for n, why in failures.items()))
        report["built"] = sorted(report["dependencies"])
    else:
        (root / "mods").mkdir()
        for name in report["dependencies"]:
            port_probe.stage_package(name, root, args.verify_client, None)
    packages = [root / "mods" / f"{name}.mmc" for name in report["dependencies"]]
    files = [server, bot, harness, launcher, *packages]
    if port_checks.boot_dependencies(root / "mods", report["dependencies"]) != report["dependencies"]:
        raise ValueError("client package dependencies changed after preflight")
    report["inputs"] = {p.name: port_server.digest(p) for p in files}
    report["status"] = "pending"
    assets = [r["jar"] for r in report["releases"]] if args.release_art else []
    env = dict(os.environ, MODDEDMC_PACKAGED_ASSETS_ONLY="0" if assets else "1",
               MODDEDMC_ASSET_JARS=os.pathsep.join(assets), MMC_CLIENT_WAIT="block")
    save()
    if not args.release_art:
        check_packaged_screens(runnable, packages)
        runnable = [row for row in runnable if row["status"] != "blocked"]
    if runnable:
        with port_capacity.batch_workers(args, len(runnable), "client", root, default=1) as jobs:
            _run_cases(report, args, root, server, bot, harness, env, runnable, jobs, save)
    if (any(port_server.digest(p) != report["inputs"][p.name] for p in files)
            or any(port_server.digest(Path(r["jar"])) != r["sha256"] for r in report["releases"])):
        report["reason"] = "client inputs changed during the batch"
    if any("warm_observation" in row for row in report["cases"]):
        report["qualification"] = "exploratory-warm"
    passed = all(row["status"] == "passed" for row in report["cases"]) and "reason" not in report
    report["status"] = "client checks passed" if passed else "failed"
    save()
    if passed:
        port_prune.prune_payloads(root / "runs")
    if args.json:
        print(json.dumps(report, sort_keys=True))
    else:
        print(report.get("reason", report["status"]))
    return int(not passed)


def _run_cases(report, args, root, server, bot, harness, env, runnable, jobs, save):
    if jobs > 1 and sys.platform.startswith("linux") and not env.get("MMC_CLIENT_SLOTS"):
        env["MMC_CLIENT_SLOTS"] = str(min(jobs, 16))
    warm_client = bool(getattr(args, "warm_client", False) or os.environ.get("MMC_PORT_WARM_CLIENT", "").strip() == "1")
    if warm_client and len(runnable) > 1:
        if not args.json:
            for row in report["cases"]:
                if row["status"] == "blocked":
                    port_checks.show_case(row)
        solo = []
        by_rigs = {False: [], True: []}
        for row in runnable:
            if _uses_client_config(row):
                solo.append(row)
            else:
                by_rigs[bool(row["rigs"])].append(row)
        tasks = []
        for rigs_flag in (False, True):
            group = by_rigs[rigs_flag]
            if len(group) == 1:
                solo.append(group[0])
            elif len(group) > 1:
                chunks = min(jobs, len(group))
                for idx in range(chunks):
                    chunk = group[idx::chunks]
                    if len(chunk) == 1:
                        solo.append(chunk[0])
                    else:
                        tasks.append(("batch", chunk))
        for row in solo:
            tasks.append(("solo", [row]))
        next_port = args.port_number
        scheduled = []
        for kind, items in tasks:
            stride = len(items) * 2
            if next_port + stride - 1 > 65535:
                raise ValueError("port range exhausted for warm client batches")
            scheduled.append((kind, items, next_port))
            next_port += stride
        io_lock = threading.Lock()

        def exec_task(spec):
            kind, items, base_port = spec
            if kind == "batch":
                run_batch(items, root, server, bot, harness, env, base_port)
            else:
                run(items[0], root, server, bot, harness, env, base_port)
            with io_lock:
                save()
                if not args.json:
                    for item in items:
                        port_checks.show_case(item)

        workers = min(jobs, len(scheduled))
        if workers <= 1:
            for spec in scheduled:
                exec_task(spec)
        else:
            with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
                list(pool.map(exec_task, scheduled))
    elif jobs == 1 or len(runnable) <= 1:
        for row in report["cases"]:
            if row["status"] != "blocked":
                run(row, root, server, bot, harness, env, args.port_number)
                save()
            if not args.json:
                port_checks.show_case(row)
    else:
        if not args.json:
            for row in report["cases"]:
                if row["status"] == "blocked":
                    port_checks.show_case(row)
        io_lock = threading.Lock()

        def run_one(row, port):
            run(row, root, server, bot, harness, env, port)
            with io_lock:
                save()
                if not args.json:
                    port_checks.show_case(row)

        port_capacity.run_on_ports(runnable, jobs, args.port_number, 2, run_one)
