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


# Warm reuse is intentionally narrower than the harness grammar. Unknown
# commands, persistent client settings and absolute prior-JVM observation
# clocks use the ordinary fresh-client path.
_WARM_COMMANDS = set("""
join reconnect disconnect wait_resource_pack wait_ticks wait_chunks wait_position
teleport camera look_at hotbar_select move jump sneak use attack key_press
open_screen close_screen read_screen screen_key screen_click screen_move type_text
slot_click slot_drag scroll screenshot assert_screenshot_pixels assert_result
assert_model assert_item_tint assert_display_cycle assert_block_part assert_map_waypoint
assert_item_context assert_item_mesh assert_held_model_animation held_item_state
assert_sound assert_particle assert_renderer entity_presentation assert_entity_effect
entity_bounds assert_pick assert_render_state_changes assert_no_render_errors
assert_break_stage assert_item_displays assert_item_display_interpolation assert_fluid_boxes
assert_display_mesh assert_private_mesh assert_world_mesh assert_timed_block_model
assert_placement_presentation assert_block_tooltip assert_measurement assert_world_text
assert_ponder_wires assert_ponder_parts read_tag predict_interaction
""".split())
_WARM_KEYS = {"key.drop", "key.inventory", "key.attack", "key.use", "key.jump", "key.sneak",
              "key.sophisticatedbackpacks.open_backpack"}
_WARM_SCREEN_KEYS = {"tab", "enter", "select_all", "key.keyboard.backspace",
                     "key.keyboard.delete", "key.keyboard.left", "key.keyboard.right"}
_LIFECYCLE = re.compile(r"^(start|restart|stop)(?:\s+#(?:\s.*)?|\s*)$")
_CLIENT_LINE = re.compile(r"^client(?:-step\s+\d+)?\s+([a-z_]+)(?:\s+(.*))?$")


def warm_fixture_reason(path):
    """Return a narrow prelaunch compatibility refusal, never reroute an executed case."""
    connected = ready = joined = clean = stopped = False
    for raw in port_jar.safe_path(path).read_text(encoding="utf-8-sig").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if re.match(r"^(?:client-config(?:-file)?|world-file|config-update|live|freeze|restart)(?:\s|$)", line):
            return "cold, persistent fixture or live timed window requires a fresh client"
        if (lifecycle := _LIFECYCLE.fullmatch(line)) and lifecycle[1] == "stop":
            stopped = True
        if line.split(maxsplit=1)[0] not in ("client", "client-step"):
            continue
        match = _CLIENT_LINE.fullmatch(line)
        if not match or match[1] not in _WARM_COMMANDS:
            return "unreviewed or persistent client command requires a fresh client"
        command, payload = match.groups()
        args = {}
        if payload and not payload.startswith("#"):
            try:
                args, end = json.JSONDecoder().raw_decode(payload)
            except ValueError:
                return "unreviewed client arguments require a fresh client"
            tail = payload[end:].strip()
            if not isinstance(args, dict) or tail and not tail.startswith("#"):
                return "unreviewed client arguments require a fresh client"
        if "since_tick" in args:
            return "absolute JVM observation history requires a fresh client"
        if command == "open_screen" and args.get("screen") != "inventory":
            return "unreviewed local GUI requires a fresh client"
        if command == "key_press" and (not isinstance(args.get("mapping"), str)
                                       or args["mapping"] not in _WARM_KEYS):
            return "unreviewed client key mapping requires a fresh client"
        if command == "screen_key" and (not isinstance(args.get("key"), str)
                                        or args["key"] not in _WARM_SCREEN_KEYS):
            return "unreviewed screen key requires a fresh client"
        if command in ("join", "reconnect"):
            if connected or command == "reconnect" and not joined:
                return "warm case needs its own first join and disconnected reconnect"
            connected, joined, ready, clean = True, True, False, False
            continue
        if command == "disconnect":
            if not connected:
                return "warm case must disconnect its current connection"
            connected = ready = False
            continue
        if command == "wait_resource_pack":
            if not connected or args.get("required", True) is not True or args.get("fixture_dead_http_offer"):
                return "warm case requires current active resource-pack readiness"
            ready = True
            continue
        if not connected or not ready:
            return "warm case must join and wait for its current pack before client actions"
        clean = command == "assert_no_render_errors"
    if not joined or connected or not clean or not stopped:
        return "warm case needs actual join, final render assertion, disconnect and normal stop"
    return None


def _stock_require(ok, message):
    if not ok:
        raise ValueError(message)


def stock_lifecycle(report, scene):
    """Match every authored boot/stop line to the real complete report."""
    authored = [(n, line.strip(), match[1]) for n, line in enumerate(
        port_jar.safe_path(scene).read_text(encoding="utf-8-sig").splitlines(), 1)
        if (match := _LIFECYCLE.fullmatch(line.strip()))]
    steps = report.get("steps", [])
    actual = [(step.get("line"), step.get("step"), match[1])
              for step in steps if isinstance(step, dict) and isinstance(step.get("step"), str)
              and (match := _LIFECYCLE.fullmatch(step["step"])) and step.get("status") == "PASS"]
    _stock_require(authored and authored[0][2] == "start" and authored[-1][2] == "stop"
                   and sum(verb == "start" for _, _, verb in authored) == 1
                   and sum(verb == "stop" for _, _, verb in authored) == 1
                   and actual == authored, "stock report did not prove every authored boot/stop")
    return len(authored) - 1


def stock_run_directory(report, trial, scene):
    directory = Path(report["directory"])
    run = port_jar.safe_path(directory, directory=True).resolve(strict=True)
    root = trial.resolve(strict=True)
    _stock_require(run != root and run.is_relative_to(root), "client report outside this fresh run")
    _stock_require(Path(report["scenario"]).resolve(strict=True) == scene.resolve(strict=True),
                   "stock fixture mismatch")
    with port_jar.safe_path(run / "report.json").open("rb") as f:
        _stock_require(json.load(f) == report, "stock stdout does not match the retained harness report")
    return run


def stock_companion_receipt(report, run, expected=None):
    receipt_path = port_jar.safe_path(run / "client" / "companion-build.json")
    artifacts = {str(p).replace(chr(92), "/") for p in report["artifacts"]}
    _stock_require("client/companion-build.json" in artifacts and receipt_path.is_file()
                   and receipt_path.stat().st_size <= 16384, "stock case missing actual Companion receipt")
    receipt = receipt_path.read_bytes()
    _stock_require(len(receipt) <= 16384, "oversized Companion receipt")
    proof = json.loads(receipt)
    _stock_require(isinstance(proof, dict) and re.fullmatch(r"[a-f0-9]{64}", str(proof.get("jar_sha256", "")))
                   and (expected is None or proof["jar_sha256"] == expected),
                   "stock case selected a different Companion")
    return receipt


def stock_native_mirror_receipt(log, spec):
    if spec is None:
        return
    marker = ("[stock-runtime] native-mirror-sha256=" + spec["sha256"] + " files=34").encode("ascii")
    with port_jar.safe_path(log).open("rb") as stream:
        marks = [line.strip() for line in stream if line.strip().startswith(b"[stock-runtime] native-mirror-sha256=")]
    _stock_require(marks and all(line == marker for line in marks), "stock launcher did not verify the planned Linux native mirror")


def stock_headless_audio_receipt(origin, mode, expected_pid=None):
    if mode is None:
        return
    _stock_require(mode == "pulse", "unreviewed software audio mode")
    # The reviewed launcher checks the live, fresh readiness protocol and
    # exact JVM PID before emitting this marker. The testkit removes that
    # transient readiness file on normal exit; do not require it afterwards.
    # Batch callers additionally have the authenticated retained launch PID.
    with port_jar.safe_path(origin / "launcher.log").open("rb") as stream:
        marks = [line.strip() for line in stream if line.strip().startswith(b"[stock-audio]")]
    match = re.fullmatch(
        rb"\[stock-audio\] backend=pulse sink=mmc_stock stream=[0-9]+ game-pid=([0-9]+) "
        rb"mixer=unmuted-uncorked capture=none", marks[0],
    ) if len(marks) == 1 else None
    _stock_require(match is not None and int(match[1]) > 0
                   and (expected_pid is None or (type(expected_pid) is int and int(match[1]) == expected_pid)),
                   "stock launcher did not verify the actual JVM software audio stream")


def stock_boots(report, trial, kit, scene, *, launcher_origin=None, companion_sha256=None,
                linux_natives=None, headless_audio=None):
    """Verify the current exact package set and normal lifecycle on every retained boot."""
    run = stock_run_directory(report, trial, scene)
    if companion_sha256 is not None:
        stock_companion_receipt(report, run, companion_sha256)
    origin = run if launcher_origin is None else launcher_origin
    _stock_require(port_jar.safe_path(origin / "launcher.log").is_file(), "actual stock launcher log missing")
    stock_native_mirror_receipt(origin / "launcher.log", linux_natives)
    if headless_audio is not None:
        launch = report.get("client_launch")
        if launch is None:
            # Ordinary fresh reports intentionally omit the batch-only launch
            # field. Only their own reviewed launcher log has live authority.
            _stock_require(origin == run, "missing authenticated reused audio launch")
            audio_pid = None
        else:
            _stock_require(isinstance(launch, dict) and type(launch.get("pid")) is int
                           and launch["pid"] > 0 and isinstance(launch.get("origin"), str)
                           and port_jar.safe_path(Path(launch["origin"]), directory=True).resolve(strict=True) == origin,
                           "invalid authenticated audio launch origin")
            audio_pid = launch["pid"]
        stock_headless_audio_receipt(origin, headless_audio, audio_pid)
    if origin == run:
        _stock_require("launcher.log" in report["artifacts"], "actual launcher log not in this report")
    else:
        _stock_require("launcher.log" not in report["artifacts"] and not (run / "launcher.log").exists(),
                       "reused client unexpectedly has another launcher")
    server = port_jar.safe_path(run / "server", directory=True)
    mods = port_jar.safe_path(server / "mods", directory=True)
    packages_origin = Path(kit["mods_directory"]).resolve(strict=True)
    staged = {}
    for p in mods.iterdir():
        if p.name.endswith(".mmc"):
            _stock_require(p.name in kit["packages"] and (not p.is_symlink()
                           or p.resolve() == (packages_origin / p.name).resolve()),
                           "redirected staged stock package")
            staged[p.name] = port_server.digest(p)
    _stock_require(staged == kit["packages"], "retained stock server did not stage the planned package bytes")
    logs = {p.name for p in server.iterdir() if re.fullmatch(r"console(?:-[1-9][0-9]*)?\.log", p.name)}
    reported = {Path(p).name for p in report.get("artifacts", ())
                if re.fullmatch(r"server/console(?:-[1-9][0-9]*)?\.log", str(p).replace(chr(92), "/"))}
    boots = stock_lifecycle(report, scene)
    _stock_require(logs == reported == {"console.log", *(f"console-{i}.log" for i in range(1, boots))},
                   "incomplete retained per-boot console reports")
    expected = sorted(kit["packages"])
    for name in sorted(logs):
        files, totals, ready, saved = [], [], False, False
        with port_jar.safe_path(server / name).open(encoding="utf-8-sig", errors="replace") as f:
            for line in f:
                _stock_require(not re.search(r"moddedmc: \S+(: registration failed| failed to register)", line),
                               "stock: late mod registration failure")
                _stock_require(not any(error in line for error in ("Failed to save", "Failed to flush",
                               "Failed to write chunk", "Failed to write region")), "stock: save/flush failure")
                if "Started server; took" in line:
                    ready = True
                if ready:
                    if line.rstrip().endswith("Completed save!"):
                        saved = True
                    continue
                hit = re.search(r"\bINFO\s+moddedmc: loaded \S+ \S+ from (.+?)\s*$", line)
                if hit:
                    files.append(hit[1].replace(chr(92), "/").rsplit("/", 1)[-1])
                total = re.search(r"\bINFO\s+moddedmc: loaded (\d+) mods in ", line)
                if total:
                    totals.append(int(total[1]))
        _stock_require(ready and sorted(files) == expected and totals == [len(expected)],
                       "stock boot kit mismatch: " + name)
        _stock_require(saved, "stock normal save completion missing: " + name)
    return boots


def warm_report_ready(report, scene):
    """Every current authored client command and real connection/pack receipt."""
    lines = port_jar.safe_path(scene).read_text(encoding="utf-8-sig").splitlines()
    authored = [(n, line.strip()) for n, line in enumerate(lines, 1)
                if _CLIENT_LINE.fullmatch(line.strip())]
    steps = [step for step in report["steps"] if _CLIENT_LINE.fullmatch(step["step"])]
    _stock_require([(step.get("line"), step["step"]) for step in steps] == authored,
                   "warm case missing an authored client command")
    for step in steps:
        command = _CLIENT_LINE.fullmatch(step["step"])[1]
        result = step.get("result")
        if command in ("join", "reconnect", "disconnect", "wait_resource_pack", "assert_no_render_errors"):
            _stock_require(isinstance(result, dict), "warm case missing actual client readiness receipt")
        if command in ("join", "reconnect"):
            _stock_require(result.get("connected") is True and result.get("username") == "TestClient"
                           and result.get("native_window_unfocused") is True,
                           "warm case did not join its current owned client")
        elif command == "disconnect":
            _stock_require(result.get("connected") is False, "warm case failed actual disconnect")
        elif command == "wait_resource_pack":
            _stock_require(result.get("loaded") is True and result.get("reload_completed") is True
                           and isinstance(result.get("pack_ids"), list) and bool(result["pack_ids"]),
                           "warm case did not prove current active resource pack")
        elif command == "assert_no_render_errors":
            _stock_require(result.get("errors") == [], "warm case missing clean renderer result")


_STATUS_EXIT = {"PASS": 0, "FAIL": 1, "BLOCKED": 2, "NOT_RUN": 2, "MANUAL_REVIEW": 2}


def batch_outcomes(reports, code, scenes, trial, kit, *, companion_sha256=None,
                   linux_natives=None, headless_audio=None):
    """Validate the complete harness envelope before crediting any case."""
    _stock_require(isinstance(reports, list) and len(reports) == len(scenes) > 0,
                   "stock batch did not return exactly one report per scenario")
    _stock_require(all(isinstance(item, dict) and isinstance(item.get("status"), str)
                       and item["status"] in _STATUS_EXIT for item in reports),
                   "stock batch returned invalid report status")
    _stock_require(code == max(_STATUS_EXIT[item["status"]] for item in reports),
                   "stock batch aggregate exit does not match completed per-case statuses")
    verified, seen_runs = [], set()
    previous_launch = None
    previous_receipt = None
    for item, scene in zip(reports, scenes, strict=True):
        data = outcome(item, _STATUS_EXIT[item["status"]])
        _stock_require(item["status"] != "PASS" or data["status"] == "passed",
                       "stock batch PASS is not a complete successful client report")
        run = stock_run_directory(item, trial, scene)
        _stock_require(run not in seen_runs, "stock batch reused a world/report directory")
        seen_runs.add(run)
        if data["status"] == "passed":
            warm_report_ready(item, scene)
            launch = item.get("client_launch")
            _stock_require(isinstance(launch, dict) and set(launch) == {"origin", "pid", "reused"}
                           and isinstance(launch["origin"], str) and type(launch["pid"]) is int
                           and launch["pid"] > 0 and type(launch["reused"]) is bool,
                           "stock batch has no actual per-case launch provenance")
            origin = port_jar.safe_path(Path(launch["origin"]), directory=True).resolve(strict=True)
            identity = (origin, launch["pid"])
            _stock_require((launch["reused"] and identity == previous_launch)
                           or (not launch["reused"] and origin == run),
                           "stock batch launch provenance did not follow actual previous case")
            receipt = stock_companion_receipt(item, run, companion_sha256)
            if launch["reused"]:
                _stock_require(receipt == previous_receipt, "warm JVM Companion receipt changed")
            data.update(verified_package_boots=stock_boots(item, trial, kit, scene, launcher_origin=origin,
                                                           linux_natives=linux_natives, headless_audio=headless_audio),
                        client_launch=dict(origin=str(origin), pid=launch["pid"], reused=launch["reused"]))
            if linux_natives is not None:
                data["verified_linux_native_mirror"] = linux_natives["sha256"]
            if headless_audio is not None:
                data["verified_headless_audio"] = headless_audio
            previous_launch, previous_receipt = identity, receipt
        else:
            previous_launch = previous_receipt = None
        verified.append(data)
    return verified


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


def _warm_compatible(row):
    if row["rigs"]:
        return False  # Rigs may retain additional client-side state.
    path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
    try:
        return warm_fixture_reason(path) is None
    except (OSError, ValueError, TypeError):
        return False


def run_batch(rows, root, server, bot, harness, env, port):
    """Run compatible client scenarios in one warm JVM via moddedmc-harness client-batch."""
    paths = []
    batch_record = root / "reports" / f"batch-{port}.json"
    start = time.monotonic()
    try:
        if (not rows or any(row["rigs"] for row in rows)
                or env.get("MODDEDMC_PACKAGED_ASSETS_ONLY") != "1"
                or env.get("MODDEDMC_ASSET_JARS", "").strip(os.pathsep)
                or env.get("MODDEDMC_TESTKIT_EXTRA_MODS")
                or any(name in env for name in ("MMC_CLIENT_BUNDLE", "MMC_CLIENT_BUNDLE_SHA256",
                                                "MMC_CLIENT_COMPANION_COMMIT", "MMC_CLIENT_TESTKIT_COMMIT"))):
            raise ValueError("warm client batch requires reviewed packaged-only source-client cases without rigs")
        for row in rows:
            path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
            if port_server.digest(port_jar.safe_path(path)) != row["sha256"]:
                raise ValueError(f"{row['scenario']}: client fixture changed after selection")
            reason = warm_fixture_reason(path)
            if reason:
                raise ValueError(f"{row['scenario']}: {reason}")
            record = root / "reports" / (row["scenario"] + ".json")
            row["directory"] = str(record)
            port_jar.safe_path(record.parent, directory=True).mkdir(parents=True, exist_ok=True)
            paths.append(path)
        batch_record.parent.mkdir(parents=True, exist_ok=True)
        mods = port_jar.safe_path(root / "mods", directory=True)
        packages = {p.name: port_server.digest(port_jar.safe_path(p)) for p in sorted(mods.glob("*.mmc"))}
        if not packages:
            raise ValueError("warm batch has no explicit native package")
        kit = {"mods_directory": str(mods), "packages": packages}
        command = port_server.client_batch_command(harness, paths, server, bot, root / "mods", port, root / "runs")
        rigs_flag = "1" if rows[0]["rigs"] else "0"
        with batch_record.open("xb") as output, batch_record.with_suffix(".log").open("xb") as stderr:
            result = subprocess.run(command, env=dict(env, MODDEDMC_TESTKIT_RIGS=rigs_flag),
                                    cwd=port_trial.ROOT, stdout=output, stderr=stderr)
        reports = json.loads(batch_record.read_bytes())
        for row, path in zip(rows, paths, strict=True):
            if port_server.digest(path) != row["sha256"]:
                raise ValueError(f"{row['scenario']}: client fixture changed during run")
        if {p.name: port_server.digest(port_jar.safe_path(p)) for p in sorted(mods.glob("*.mmc"))} != packages:
            raise ValueError("warm batch native package set changed during run")
        verified = batch_outcomes(reports, result.returncode, paths, root / "runs", kit)
        elapsed = round((time.monotonic() - start) / len(rows), 2)
        for row, data, proof in zip(rows, reports, verified, strict=True):
            record = root / "reports" / (row["scenario"] + ".json")
            record.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
            row.update(proof, seconds=elapsed)
    except (OSError, ValueError, RuntimeError, TypeError, KeyError) as error:
        elapsed = round((time.monotonic() - start) / max(1, len(rows)), 2)
        for row in rows:
            if row.get("status") == "pending":
                row.update(status="failed",
                           first=dict(step="client-batch harness",
                                      reason=f"{error}. See {batch_record.with_suffix('.log')}"),
                           seconds=elapsed)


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
    if jobs > 1 and sys.platform.startswith("linux") and not env.get("MMC_CLIENT_SLOTS"):
        env["MMC_CLIENT_SLOTS"] = str(min(jobs, 16))
    warm_client = bool(getattr(args, "warm_client", False) or os.environ.get("MMC_PORT_WARM_CLIENT", "").strip() == "1")
    runnable = [row for row in report["cases"] if row["status"] != "blocked"]
    bundle_mode = any(name in env for name in (
        "MMC_CLIENT_BUNDLE", "MMC_CLIENT_BUNDLE_SHA256", "MMC_CLIENT_COMPANION_COMMIT", "MMC_CLIENT_TESTKIT_COMMIT"))
    if (warm_client and not assets and not bundle_mode and not env.get("MODDEDMC_TESTKIT_EXTRA_MODS")
            and len(runnable) > 1):
        if not args.json:
            for row in report["cases"]:
                if row["status"] == "blocked":
                    port_checks.show_case(row)
        solo = []
        by_rigs = {False: [], True: []}
        for row in runnable:
            if not _warm_compatible(row):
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
