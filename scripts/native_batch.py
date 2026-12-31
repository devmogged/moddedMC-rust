#!/usr/bin/env python3
"""Run a finite, reviewed Native test matrix from git blobs, without checking out its revision."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import posixpath
import re
import shutil
import signal
import subprocess
import sys
import threading
import time

import port_capacity
from port_server import played
from port_trial import DEFAULT_SEED, pinned_asset_cache_preflight

ROOT = Path(__file__).resolve().parents[1]
STAMP = re.compile(r"[a-f0-9]{64}")
CASE = re.compile(r"[a-z0-9][a-z0-9_-]{0,159}")
MOD = re.compile(r"[a-z][a-z0-9_-]{0,62}\.mmc")
RUNNER = "scripts/scenario.ps1"
FAST_RUNNER = "scripts/fast_scenario.py"
# Unknown future verbs may read more checkout files. Fall back, never silently omit an input.
NO_FILES = set(("start start-crash recover-crash cmd botstart botselect bot timer-start timer-stop measure wait "
                "probe expect expect-all await await-all await-cmd reject reject-log crash await-crash stop").split())


def need(ok, why):
    if not ok:
        raise ValueError(why)


def exact_keys(obj, keys):
    need(isinstance(obj, dict) and set(obj) == set(keys.split()), f"expected fields: {keys}")


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify_file(rec, *, executable=False):
    exact_keys(rec, "path sha256")
    p = Path(rec["path"])
    need(p.is_absolute() and STAMP.fullmatch(rec["sha256"]), "expected absolute path and full SHA-256")
    p = p.resolve(strict=True)
    need(p.is_file() and (not executable or os.access(p, os.X_OK)), f"not a usable file: {p}")
    need(sha(p) == rec["sha256"], f"input hash mismatch: {p}")
    return p


def inputs(plan):
    server = verify_file(plan["server"], executable=True)
    bot = verify_file(plan["bot"], executable=True)
    mods = Path(plan["mods_directory"])
    need(mods.is_absolute() and mods.is_dir(), "expected an absolute immutable mods directory")
    mods = mods.resolve(strict=True)
    expected = plan["packages"]
    need(isinstance(expected, dict) and expected and all(MOD.fullmatch(k) for k in expected),
         "expected explicit package filenames")
    actual = {p.name for p in mods.iterdir() if p.suffix.lower() == ".mmc"}
    need(actual == set(expected), f"package set mismatch: {sorted(actual)}")
    for name, digest in expected.items():
        verify_file({"path": str(mods / name), "sha256": digest})
    need(isinstance(plan["asset_jars"], list), "asset_jars must be an ordered array")
    jars = [verify_file(rec) for rec in plan["asset_jars"]]
    need(len(jars) == len(set(jars)) and all(os.pathsep not in str(p) for p in jars), "invalid asset path list")
    return server, bot, mods, jars


def validate(plan):
    version = plan.get("version") if isinstance(plan, dict) else None
    need(type(version) is int and version in (1, 2, 3), "unknown plan version")
    if version == 3:
        fields = "version revision python_sha256 server bot mods_directory packages asset_jars cases profile"
        exact_keys(plan, fields)
        need(plan["profile"] == "importer", "unknown Native execution profile")
        need(isinstance(plan["python_sha256"], str) and STAMP.fullmatch(plan["python_sha256"]), "expected Python SHA-256")
    else:
        fields = "version revision pwsh_sha256 server bot mods_directory packages asset_jars cases"
        exact_keys(plan, fields + (" profile" if version == 2 else ""))
        if version == 2:
            need(plan["profile"] == "importer", "unknown Native execution profile")
        need(isinstance(plan["pwsh_sha256"], str) and STAMP.fullmatch(plan["pwsh_sha256"]), "expected PowerShell SHA-256")
    need(re.fullmatch(r"[0-9a-f]{40}", plan["revision"]), "expected a full reviewed commit")
    seen, ports = set(), set()
    need(isinstance(plan["cases"], list) and plan["cases"], "no cases")
    for row in plan["cases"]:
        exact_keys(row, "name port seed")
        name, port, seed = row["name"], row["port"], row["seed"]
        need(isinstance(name, str) and CASE.fullmatch(name) and name not in seen, f"invalid/duplicate case: {name}")
        need(type(seed) is int and -(1 << 63) <= seed < 1 << 63, f"invalid seed: {name}")
        need(type(port) is int and 1024 <= port <= 65534, f"invalid port: {name}")
        need(not ports.intersection((port, port + 1)), f"overlapping server/resource-pack port: {port}")
        seen.add(name)
        ports.update((port, port + 1))


def git(repo, *args):
    return subprocess.check_output(["git", "-C", str(repo), *args])


def allowed(path):
    return (path in (RUNNER, FAST_RUNNER) or re.fullmatch(r"tests/(?:fixtures|scenarios)/[a-zA-Z0-9_./-]+", path)) and all(
        part not in ("", ".", "..") for part in path.split("/"))


def freeze(repo, rev, folder, cases, packages, profile=None, runner=RUNNER):
    """Verify tracked input blobs. With no destination, infer seeds for a draft without staging files."""
    need(git(repo, "rev-parse", "--verify", rev + "^{commit}").decode().strip() == rev, "not a local commit")
    seen, preview = {}, {}
    total = 0

    def stage(*paths):
        nonlocal total
        paths = list(dict.fromkeys(p for p in paths if p not in seen))
        if not paths:
            return
        for path in paths:
            need(allowed(path), f"not a fixture path: {path}")
        raw = git(repo, "ls-tree", "-lz", rev, "--", *(":(literal)" + p for p in paths))
        entries = {}
        for line in raw.split(b"\0"):
            if not line:
                continue
            meta, found = line.split(b"\t", 1)
            mode, kind, oid, size = meta.decode("ascii").split()
            path = found.decode()
            need(kind == "blob" and mode in ("100644", "100755") and path not in entries,
                 f"not a regular tracked file: {path}")
            total += int(size)
            need(int(size) <= 8 << 20 and total <= 32 << 20, "capsule exceeds text-fixture scope; use ordinary runner")
            entries[path] = mode, oid, int(size)
        for path in paths:
            need(path in entries, f"missing or ambiguous input: {path}")
        # Only request size-checked regular blobs. Check each frame against the
        # requested Git object, even when multiple fixtures have identical bytes.
        request = "".join(entries[p][1] + "\n" for p in paths).encode("ascii")
        stream = io.BytesIO(subprocess.check_output(["git", "-C", str(repo), "cat-file", "--batch"], input=request))
        for path in paths:
            mode, oid, size = entries[path]
            need(stream.readline() == f"{oid} blob {size}\n".encode("ascii"), f"wrong fixture object: {path}")
            data = stream.read(size)
            need(len(data) == size and b"\0" not in data and stream.read(1) == b"\n",
                 f"not a complete text fixture: {path}")
            if folder is None:
                preview[path] = data
            else:
                dest = folder / path
                dest.parent.mkdir(exist_ok=True, parents=True)
                with dest.open("xb") as f:
                    f.write(data)
                dest.chmod(0o555 if mode == "100755" else 0o444)
            seen[path] = oid
        need(not stream.read(1), "unexpected extra Git object")

    def lines(path):
        data = preview[path] if folder is None else (folder / path).read_bytes()
        encoding = "ascii" if path.endswith(".nbt.hex") else "utf-8-sig"
        return data.decode(encoding).splitlines()

    def datapack_members(source):
        raw = git(repo, "ls-tree", "-rlz", rev, "--", ":(literal)" + source)
        members = []
        for line in raw.split(b"\0"):
            if not line:
                continue
            meta, found = line.split(b"\t", 1)
            mode, kind, oid, size = meta.decode("ascii").split()
            member = found.decode()
            need(kind == "blob" and mode in ("100644", "100755") and member.startswith(source + "/"),
                 f"not a regular tracked datapack file: {member}")
            members.append(member)
            need(len(members) <= 256, "too many tracked datapack files; use ordinary runner")
        return members

    # Keep literal path lists below the Windows process command-line limit.
    inputs = [runner, *(f"tests/scenarios/{row['name']}.txt" for row in cases)]
    for first in range(0, len(inputs), 64):
        stage(*inputs[first:first + 64])
    inspect_inputs(cases, packages, lines, stage, profile=profile, infer_seeds=folder is None,
                   datapack_members=datapack_members if runner == FAST_RUNNER else None)
    return seen


def check_uuid_assertion(line, path, number):
    """An entity UUID is exactly four signed NBT ints. Leave general regexes to the runner."""
    if " UUID" not in line or "await-cmd" not in line:
        return
    pattern, _, query = line.strip().partition(" && ")
    if not re.fullmatch(r"(?:minecraft:)?data get entity \S+ UUID", query):
        return
    prefix, start, body = pattern.partition(r"following entity data: \[I;")
    if not start or not re.fullmatch(r"await-cmd \d+(?:\.\d+)? ", prefix) or not body.endswith(r"\]$"):
        # The reviewed Armor Stand scalar reply has a literal display-name
        # prefix. Share the strict runner's exact new matcher without changing
        # the original direct-cardinality diagnostic or arbitrary NBT paths.
        match = re.fullmatch(r"await-cmd \d+(?:\.\d+)? (.+)", pattern)
        if match:
            from fast_scenario import named_three_word_uuid_matcher
            if named_three_word_uuid_matcher(match[1]):
                raise ValueError(f"{path}:{number}: entity UUID needs 4 signed integers, assertion expects 3")
        return
    fields = body[:-3].split(",")
    if len(fields) != 4 and all(f.strip() in (r"\s*-?\d+", r"-?\d+") for f in fields):
        raise ValueError(f"{path}:{number}: entity UUID needs 4 signed integers, assertion expects {len(fields)}")


def check_literal_botstart_name(line, path, number):
    """Check the same literal name in both reviewed Native capsule profiles."""
    parts = line.strip().split(None, 1)
    # Do not reinterpret shell quoting or ambiguous legacy multi-argument
    # syntax. The strict Python reader checks its complete literal argument.
    if (len(parts) != 2 or parts[0].lower() != "botstart"
            or not re.fullmatch(r"""[^\s'"]+""", parts[1])):
        return
    from fast_scenario import bot_name_issue
    if issue := bot_name_issue(parts[1]):
        raise ValueError(f"{path}:{number}: {issue}")


def inspect_inputs(cases, packages, lines, stage, *, profile, infer_seeds, datapack_members=None):
    """Check capsule inputs with either the Git blob loader or a read-only checkout preview."""
    for row in cases:
        path = f"tests/scenarios/{row['name']}.txt"
        configs, declared, datapacks = {}, set(), set()
        booted = running = False
        authored_seed = None
        for number, line in enumerate(lines(path), 1):
            # Match the first literal seed directive the underlying runner would otherwise honor.
            if authored_seed is None and line.lstrip().startswith("#"):
                if m := re.search(r"\s-Seed\s+(-?\d+)\b", line, re.I):
                    authored_seed = int(m[1])
            words = line.strip().split()
            if not words or words[0].startswith("#"):
                continue
            op = words[0].lower()
            if op == "await-cmd":
                check_uuid_assertion(line, path, number)
            elif op == "botstart":
                check_literal_botstart_name(line, path, number)
            if op == "steps":
                need(len(words) == 2 and re.fullmatch(r"[a-z][a-z0-9_-]{0,79}", words[1]), f"bad steps: {line}")
                helper = f"tests/fixtures/scenario-steps/{words[1]}.txt"
                stage(helper)
                for helper_number, step in enumerate(lines(helper), 1):
                    step = step.strip()
                    if step.startswith("await-cmd "):
                        check_uuid_assertion(step, helper, helper_number)
                    else:
                        check_literal_botstart_name(step, helper, helper_number)
                    if step and not step.startswith("#"):
                        need(step.split(None, 2)[:2] != ["bot", "screen-upload"],
                             f"screen-upload requires direct scenario declaration: {helper}")
                        need(step.split()[0] in {"cmd", "wait", "expect", "expect-all", "await", "await-all",
                             "await-cmd", "reject", "reject-log", "botstart", "botselect", "bot"},
                             f"unsupported helper operation: {helper}")
            elif op == "bot" and words[1:2] == ["screen-upload"]:
                need(running and datapack_members is not None, "screen-upload requires live strict fast v3")
                from fast_scenario import screen_upload_fixture_hex, screen_upload_fixture_spec
                relative, expected = screen_upload_fixture_spec(" ".join(words[1:]))
                stage(relative)
                screen_upload_fixture_hex(lines(relative), expected)
            elif op in ("config-file", "config-update"):
                need(len(words) == 3, f"bad config directive: {line}")
                dest = words[2]
                need(re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]*(?:/[A-Za-z0-9_-][A-Za-z0-9_.-]*)*", dest),
                     f"unsafe config destination: {dest}")
                key = dest.lower()
                if op == "config-file":
                    need(not booted, f"late config-file in {path}; use ordinary runner")
                    need(len(configs) < 16, f"too many config files in {path}; maximum 16")
                    need(key not in configs, f"unexpected config staging: {dest}")
                    need(not any(key.startswith(other + "/") or other.startswith(key + "/")
                                 for other in configs), f"config path conflicts: {dest}")
                    configs[key] = dest
                else:
                    need(running, f"config-update outside a declared live boot in {path}")
                    need(key in configs, f"unexpected config staging: {dest}")
                    need(configs[key] == dest, f"nonportable config-update destination spelling: {dest}")
                src = words[1].replace("\\", "/")
                need(not PurePosixPath(src).is_absolute() and ":" not in src, f"not a relative fixture: {src}")
                target = posixpath.normpath(posixpath.join(posixpath.dirname(path), src))
                need(target.startswith("tests/fixtures/"), f"unreviewed config source: {src}")
                stage(target)
            elif op == "mods":
                need(not booted, f"late mods declaration in {path}; use ordinary runner")
                need(len(words) > 1, f"empty mods declaration: {line}")
                for value in words[1:]:
                    m = re.fullmatch(r"target/mods/([^/]+)", value.replace("\\", "/"))
                    need(m and m[1] in packages, f"package not in immutable kit: {value}")
                    declared.add(m[1])
            elif op == "datapack":
                need(datapack_members is not None, "datapack directories require strict fast v3; use ordinary scenario.ps1")
                need(not booted and len(words) == 3, "late or malformed datapack; use ordinary runner")
                source, dest = words[1:]
                part = r"[a-z0-9_-]+(?:\.[a-z0-9_-]+)*"
                device = re.compile(r"(?:con|prn|aux|nul|com[1-9]|lpt[1-9])", re.IGNORECASE)

                def reserved(parts):
                    return any(device.fullmatch(p.split(".", 1)[0]) for p in parts)

                need(re.fullmatch(r"tests/fixtures/(?:" + part + r"/)*" + part, source)
                     and re.fullmatch(r"[a-z0-9_-]{1,80}", dest)
                     and not reserved(source.split("/") + [dest]), "unsafe datapack source or destination")
                need(dest not in datapacks and len(datapacks) < 16, "duplicate or excessive datapack destination")
                datapacks.add(dest)
                members = datapack_members(source)
                prefix = source + "/"
                need(0 < len(members) <= 256 and len(set(members)) == len(members)
                     and prefix + "pack.mcmeta" in members, "missing or ambiguous tracked datapack members")
                directories = set()
                for member in members:
                    need(member.startswith(prefix) and allowed(member), "unreviewed datapack member")
                    relative = member[len(prefix):]
                    parts = relative.split("/")
                    need(not reserved(parts) and all(re.fullmatch(part, p) for p in parts) and
                         (relative == "pack.mcmeta" or relative.startswith("data/") and relative.endswith(".json")),
                         f"nonportable datapack member: {member}")
                    directories.update("/".join(parts[:i]) for i in range(1, len(parts)))
                need(len(members) + len(directories) <= 512, "datapack exceeds portable member count")
                for first in range(0, len(members), 64):
                    stage(*members[first:first + 64])
                for member in members:
                    lines(member)  # The actual frozen/preview bytes must be UTF-8 before admission.
            else:
                need(op in NO_FILES, f"{path}:{number}: unsupported capsule operation: {op}")
                if op in {"start", "start-crash", "recover-crash"}:
                    booted = running = True
                elif op in {"stop", "crash", "await-crash"}:
                    running = False
        if infer_seeds:
            row["seed"] = DEFAULT_SEED if authored_seed is None else authored_seed
        elif authored_seed is not None:
            need(authored_seed == row["seed"], f"{path}: plan seed differs from authored {authored_seed}")
        elif profile == "importer":
            need(row["seed"] == DEFAULT_SEED, f"{path}: importer default seed is {DEFAULT_SEED}")
        need(booted and declared == set(packages),
             f"{path}: declare the exact kit before boot; use ordinary runner for implicit dependencies")


def put(path, data):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, sort_keys=True, indent=2) + "\n", encoding="utf-8")
    tmp.replace(path)


def run(plan, root, shell, jobs, keep, *, automatic=False):
    validate(plan)
    need(type(jobs) is int and jobs >= 1, "jobs must be positive")
    fast_mode = plan["version"] == 3
    if fast_mode:
        interp = shutil.which(shell) if shell != "pwsh" else sys.executable
        need(interp, "Python not found; pass --python /absolute/path/to/python3")
        shell = str(verify_file({"path": str(Path(interp).resolve(strict=True)), "sha256": plan["python_sha256"]}, executable=True))
        ver = subprocess.run([shell, "-c", "import sys; print('.'.join(map(str, sys.version_info[:3])))"],
                             capture_output=True, text=True, timeout=20)
        version = ver.stdout.strip()
        need(ver.returncode == 0 and re.fullmatch(r"3\.\d+\.\d+", version),
             "expected the pinned Python 3 executable")
        runner = FAST_RUNNER
    else:
        shell = shutil.which(shell)
        need(shell, "PowerShell not found; pass --pwsh /absolute/path/to/pwsh")
        shell = str(verify_file({"path": str(Path(shell).resolve(strict=True)), "sha256": plan["pwsh_sha256"]}, executable=True))
        ver = subprocess.run([shell, "-NoProfile", "-NonInteractive", "-Command", "$PSVersionTable.PSVersion.ToString()"],
                             capture_output=True, text=True, timeout=20)
        version = ver.stdout.strip()
        need(ver.returncode == 0 and re.fullmatch(r"7\.\d+\.\d+(?:[-+][a-zA-Z0-9.+-]+)?", version),
             "expected the pinned PowerShell 7 executable")
        runner = RUNNER
    server, bot, mods, jars = inputs(plan)
    base = root / "run/native-batches"
    need(not (root / "run").is_symlink() and not base.is_symlink(), "redirected batch root")
    base.mkdir(parents=True, exist_ok=True)
    # A stable plan directory is an exclusive claim, not a wildcard previous-run test.
    ident = hashlib.sha256(json.dumps(plan, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    out = base / ident
    out.mkdir()  # Exact resubmission must inspect the original receipts, never launch twice.
    print(f"Batch: {out}", flush=True)
    put(out / "plan.json", plan)
    snap = out / "snapshot"
    try:
        blobs = freeze(root, plan["revision"], snap, plan["cases"], plan["packages"], plan.get("profile"), runner=runner)
        # Only this child environment changes. Never let source checks consult the user's launcher's assets.
        env = os.environ.copy()
        env["PATH"] = str(Path(shell).parent) + os.pathsep + env.get("PATH", "")
        if jars:
            env.pop("MODDEDMC_PACKAGED_ASSETS_ONLY", None)
            env["MODDEDMC_ASSET_JARS"] = os.pathsep.join(map(str, jars))
        else:
            env.update(MODDEDMC_PACKAGED_ASSETS_ONLY="1", MODDEDMC_ASSET_JARS=os.pathsep)
        if fast_mode:
            prefix = [shell, str(snap / FAST_RUNNER)]
            probe = subprocess.run([*prefix, "--self-test"], env=env, cwd=snap, capture_output=True, timeout=45)
        else:
            prefix = [shell, "-NoProfile", "-NonInteractive", "-File", str(snap / RUNNER)]
            probe = subprocess.run([*prefix, "-SelfTest"], env=env, cwd=snap, capture_output=True, timeout=45)
        need(probe.returncode == 0 and b"bot expect self-test passed" in probe.stdout.splitlines(),
             "runner self-test failed before dispatch: "
             + (probe.stdout + probe.stderr)[-400:].decode(errors="replace"))
        if fast_mode:
            need(b"strict fast proof v3 self-test passed" in probe.stdout.splitlines(),
                 "frozen fast runner lacks strict proof authority; use v2 or a reviewed newer runner")
            preflight = subprocess.run(
                [*prefix, "--validate-only", *("tests/scenarios/" + row["name"] + ".txt" for row in plan["cases"])],
                env=env, cwd=snap, capture_output=True, timeout=45)
            need(preflight.returncode == 0 and b"strict fast scenario preflight passed" in preflight.stdout.splitlines(),
                 "strict fast scenario preflight failed before dispatch: "
                 + (preflight.stdout + preflight.stderr)[-400:].decode(errors="replace"))
        if jars:
            for row in plan["cases"]:
                pinned_asset_cache_preflight(snap / "run" / row["name"], jars)
        admitted = {"revision": plan["revision"], "blobs": blobs, "jobs": jobs}
        if fast_mode:
            admitted.update(python=shell, python_version=version, python_sha256=plan["python_sha256"])
        else:
            admitted.update(pwsh=shell, pwsh_version=version, pwsh_sha256=plan["pwsh_sha256"])
        put(out / "admitted.json", admitted)
    except Exception as e:
        put(out / "result.json", {"status": "not_started", "reason": str(e)})
        raise
    stop = threading.Event()

    def one(row):
        name = row["name"]
        rcpt = out / (name + ".result.json")
        if stop.is_set():
            put(rcpt, {"status": "not_started"})
            return False
        if fast_mode:
            cmd = [*prefix, "tests/scenarios/" + name + ".txt", "--run-dir", "run/" + name,
                   "--exe", str(server), "--bot-exe", str(bot), "--mods-dir", str(mods),
                   "--required-mmc-count", str(len(plan["packages"])), "--port", str(row["port"]),
                   "--seed", str(row["seed"]), "--compression", "--default-simulation-distance", "4",
                   "--strict-proof", "--no-cache", "--fail-fast"]
            if keep or jars:
                cmd.append("--keep-run-dir")
        else:
            cmd = [*prefix, "-Scenario", "tests/scenarios/" + name + ".txt", "-RunDir", "run/" + name,
                   "-Exe", str(server), "-BotExe", str(bot), "-ModsDirectory", str(mods),
                   "-RequiredMmcCount", str(len(plan["packages"])), "-Port", str(row["port"]), "-Seed", str(row["seed"]),
                   "-Fresh", "-NoCache", "-FailFast"]
            if plan["version"] == 2:
                cmd += ["-Compression", "-DefaultSimulationDistance", "4"]
            # For explicit original assets keep each owned run until its exact postflight has inspected it.
            if keep or jars:
                cmd.append("-Keep")
        start = time.time()
        try:
            world = snap / "run" / name
            if jars:
                pinned_asset_cache_preflight(world, jars)
            with (out / (name + ".log")).open("xb") as f:
                with subprocess.Popen(cmd, stdout=f, stderr=subprocess.STDOUT, cwd=snap, env=env,
                                      start_new_session=(os.name == "posix")) as proc:
                    put(out / (name + ".start.json"), {"start": start, "pid": proc.pid, "port": row["port"]})
                    rc = proc.wait()
            if jars:
                pinned_asset_cache_preflight(world, jars)
            record = {"status": "passed" if rc == 0 else "failed", "exit": rc, "start": start,
                      "end": time.time(), "log": name + ".log"}
            if rc == 0:
                log = out / (name + ".log")
                expected = {n[:-4]: digest for n, digest in plan["packages"].items()}
                with log.open(encoding="utf-8-sig", errors="replace") as lines:
                    if fast_mode:
                        receipts = [line.rstrip("\r\n") for line in lines
                                    if line.startswith(("[scenario] strict-boot ", "[scenario] normal-stop "))]
                        fixture = (snap / "tests/scenarios" / (name + ".txt")).read_text(encoding="utf-8-sig")
                        verbs = [line.strip().split(None, 1)[0] for line in fixture.splitlines()
                                 if line.strip() and not line.lstrip().startswith("#")]
                        expected_boots, expected_stops = verbs.count("start"), verbs.count("stop")
                        pair = [f"[scenario] strict-boot loaded-mmc-count={len(expected)}",
                                "[scenario] normal-stop exit-code=0"]
                        boot = expected_boots > 0 and expected_boots == expected_stops and receipts == pair * expected_boots
                    else:
                        boot = any(re.match(r"\s*ok: .*moddedmc: loaded [0-9]+ mods in ", line) for line in lines)
                if not boot or played(log) != expected:
                    record.update(status="invalidated", reason="no complete matching package boot evidence")
            else:
                import port_checks
                tests = snap / "tests"
                _, steps = port_checks.fixture_input(tests / "scenarios" / (name + ".txt"), tests)
                first = port_checks.first_failure(out / (name + ".log"), "see raw runner output", steps=steps)
                # Keep the standalone receipt's original step and error fields.
                if first["step"]:
                    first["step"] = "> " + first["step"]
                first["error"] = first.pop("reason")
                record["first"] = first
            if jars and not keep and record["status"] == "passed":
                # Equivalent to scenario.ps1's normal successful cleanup, after the late cache scan.
                need(world.resolve(strict=True) == world and world.parent == snap / "run", "redirected case run")
                shutil.rmtree(world)
        except (OSError, ValueError) as e:
            record = {"status": "runner_error", "reason": str(e)}
        put(rcpt, record)
        print(f"{name}: {record['status']} ({rcpt.name})", flush=True)
        return record["status"] == "passed"

    # On a normal interrupt do not launch the remaining queue. Let owned children flush and exit.
    previous = {sig: signal.signal(sig, lambda *_: stop.set()) for sig in (signal.SIGINT, signal.SIGTERM)}
    try:
        passed, peak = port_capacity.run_jobs(plan["cases"], one, jobs, "native", root, automatic=automatic)
        inputs(plan)  # Fail closed if a referenced binary/package/asset was replaced during the batch.
        need(sha(Path(shell)) == (plan["python_sha256"] if fast_mode else plan["pwsh_sha256"]), "Runner interpreter changed during batch")
        if jars:
            for row in plan["cases"]:
                pinned_asset_cache_preflight(snap / "run" / row["name"], jars)
        ok = all(passed) and not stop.is_set()
        put(out / "result.json", {"status": "passed" if ok else "not_passed", "passed": sum(passed),
                                   "cases": len(passed), "peak_jobs": peak, "interrupted": stop.is_set()})
        return 0 if ok else 1
    except Exception as e:
        put(out / "result.json", {"status": "invalidated", "reason": str(e)})
        raise
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)


# Public ordinary CI has a separate, finite case catalogue. It is not the
# local Native manifest API above, and none of its command paths are supplied
# by a caller. The fixed workflow authenticates the physical scripts tree
# before importing this module.
PUBLIC_CATALOGUE = "tests/fixtures/public-native-catalogue.json"
PUBLIC_EMPTY = b'{"version":1,"cases":[]}\n'
PUBLIC_REPOSITORY = "devmogged/moddedMC-rust"
PUBLIC_BUILD_CONTROLS = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml", "engine/Cargo.toml", "engine/Cargo.lock",
                         "engine/.cargo/config.toml", "rust-toolchain.toml"]
PUBLIC_COMMON = PUBLIC_BUILD_CONTROLS + ["scripts/pack-mod.ps1", "scripts/pack_mod.py", "scripts/mod-dependencies.json",
                                        "scripts/scenario.ps1", "scripts/fast_scenario.py"]
PUBLIC_CASES = json.loads(r'''{
  "chain-capacity": {"product_branch":"dot/create-chain-conveyor-configured-capacity-paid-dec30","crate":"create","fixture":"create-chain-conveyor-configured-capacity-paid","profile":"strict-fast","preflight":true,"actor":"tester","seed":20270113,"view":3,"simulation":3,"port":31132,"source_paths":["mods/create/settings-rules.json","mods/create/src/logistics_chain.rs","mods/create/src/logistics_chain/targeting.rs","mods/create/src/release_settings.rs","mods/create/src/server_settings.rs","tests/client/create-chain-conveyor-configured-capacity-paid.txt","tests/fixtures/create-chain-conveyor-configured-capacity-paid/capacity-three.toml","tests/fixtures/create-chain-conveyor-configured-capacity-paid/capacity-two.toml","tests/scenarios/create-chain-conveyor-configured-capacity-paid.txt"],"cues":["ChainCapacityLinkSelected","ChainCapacityLinkedStopped","ChainCapacityOfferFirst","ChainCapacityFirstPaid","ChainCapacityOfferSecond","ChainCapacityDestinationFull","ChainCapacityTargetFullPreimage","ChainCapacityStrandRefusedAtTarget","ChainCapacityTargetRefusalCold","ChainCapacityRecoveryPreimage","ChainCapacityRecoveredFirst","ChainCapacityStrandRetryPreimage","ChainCapacityFirstStrandPaid","ChainCapacitySourceLoopOffer","ChainCapacitySourceOneLoopOneGroup","ChainCapacityFullSourcePreimage","ChainCapacityLocalRefusalAtSource","ChainCapacitySameHeldStrandPreimage","ChainCapacitySecondStrandPaidDespiteFullSource","ChainCapacityTwoGroupItemsPreimage","ChainCapacityStillRefusesAtTwo","ChainCapacityExpandedConfigCold","ChainCapacitySameHeldThirdUnitPreimage","ChainCapacityExpandedThirdUnitPaid","ChainCapacityExactThreePreimage","ChainCapacityRefusesFourthUnit","ChainCapacityFinalColdExact"]},
  "backpack-tool-cycle": {"product_branch":"dot/pack-bp-advanced-tool-swapper-marked-key-cycle-source-only-dec30","crate":"sophisticated-backpacks","fixture":"sophisticated-backpacks-advanced-tool-swapper-key-cycle","profile":"pwsh","preflight":false,"actor":"ToolCycle","seed":6207,"view":3,"simulation":3,"port":31132,"source_paths":["engine/moddedmc-bot/src/actions.rs","engine/moddedmc-bot/src/main.rs","mods/sophisticated-backpacks/src/tool_swapper.rs","tests/client/sophisticated-backpacks-advanced-tool-swapper-key-cycle.txt","tests/scenarios/sophisticated-backpacks-advanced-tool-swapper-key-cycle.txt"],"cues":["BP_TOOL_CYCLE_ARENA_LOADED","BP_TOOL_CYCLE_REAL_FUNDS","BP_TOOL_CYCLE_INSTALLED_AND_PAID_CARGO","BP_TOOL_CYCLE_FIRST_EXACT_A1","BP_TOOL_CYCLE_SECOND_DIAMOND_A2_BANK","BP_TOOL_CYCLE_STALE_MARKED_SUBSTITUTE_REFUSED","BP_TOOL_CYCLE_NEXT_PAID_A2","BP_TOOL_CYCLE_A2_ACTUAL_HOE_DURABILITY","BP_TOOL_CYCLE_WARM_CUSTODY","BP_TOOL_CYCLE_COLD_CUSTODY","BP_TOOL_CYCLE_FINAL_PHYSICAL_RETURNS"]},
  "storage-cooking": {"product_branch":"dot/stateful-storage-manual-cooking-awards-current-main-source-dec30","crate":"sophisticated-storage","fixture":"sophisticated-storage-manual-recipe-award-paid","profile":"pwsh","preflight":false,"actor":"CookAwardPay","seed":6681,"view":3,"simulation":3,"port":31134,"datapack":"storage-cooking-awards","source_paths":["engine/moddedmc-bot/src/actions.rs","engine/moddedmc-bot/src/main.rs","engine/moddedmc-host/src/inventory_menu/cooking_awards.rs","mods/sophisticated-storage/src/cooking.rs","mods/sophisticated-storage/src/upgrade_menu.rs","tests/client/sophisticated-storage-manual-recipe-award-paid.txt","tests/fixtures/sophisticated-storage-manual-recipe-award-paid/data/storage_awards/advancement/gold_ore.json","tests/fixtures/sophisticated-storage-manual-recipe-award-paid/data/storage_awards/advancement/ingredient_blocked.json","tests/fixtures/sophisticated-storage-manual-recipe-award-paid/data/storage_awards/advancement/raw_gold.json","tests/fixtures/sophisticated-storage-manual-recipe-award-paid/data/storage_awards/advancement/unrelated.json","tests/fixtures/sophisticated-storage-manual-recipe-award-paid/data/storage_awards/loot_table/ore_recipe_reward.json","tests/fixtures/sophisticated-storage-manual-recipe-award-paid/data/storage_awards/loot_table/raw_recipe_reward.json","tests/fixtures/sophisticated-storage-manual-recipe-award-paid/pack.mcmeta","tests/scenarios/sophisticated-storage-manual-recipe-award-paid.txt"],"cues":["CA_LOADED","CA_INITIAL_FUNDS","CA_PAID_BARREL","CA_PAID_WORKSHOP","CA_RAW_FUEL_DEBIT","CA_TWO_COMPLETIONS_NO_AWARD","CA_DISTINCT_SAME_OUTPUT_NO_AWARD","CA_LOADED_16","CA_COLD_EXACT_HISTORY","CA_WRONG_CURSOR_REFUSED","CA_PARTIAL_PAID_AWARDS_ALL_USED_ONCE","CA_FIRST_TWO_REAL_PAYER","CA_REMAINING_RESULT_NO_REPEAT","CA_LOADED_29","CA_SECOND_COLD_NO_REPLAY","CA_EMPTY_RESULT_NO_DUPLICATE"],"datapack_members":["data/storage_awards/advancement/gold_ore.json","data/storage_awards/advancement/ingredient_blocked.json","data/storage_awards/advancement/raw_gold.json","data/storage_awards/advancement/unrelated.json","data/storage_awards/loot_table/ore_recipe_reward.json","data/storage_awards/loot_table/raw_recipe_reward.json","pack.mcmeta"]},
  "ssn-cradle-whole-input": {"product_branch":"dot/stateful-ssn-builder-collector-cradle-current-main-source-dec30","crate":"storagenetwork","fixture":"storagenetwork-processing-cradle-whole-input-shortage-paid","profile":"pwsh","preflight":true,"actor":"CradleBatchPay","seed":47,"view":4,"simulation":4,"port":31136,"source_paths":["engine/moddedmc-bot/src/actions.rs","engine/moddedmc-bot/src/main.rs","mods/storagenetwork/src/builder.rs","mods/storagenetwork/src/collector.rs","mods/storagenetwork/src/process.rs","tests/client/storagenetwork-builder-ordinary-air-liquid-paid.txt","tests/client/storagenetwork-collector-first-worn-blank-paid.txt","tests/client/storagenetwork-processing-cradle-whole-input-shortage-paid.txt","tests/scenarios/storagenetwork-builder-ordinary-air-liquid-paid.txt","tests/scenarios/storagenetwork-collector-first-worn-blank-paid.txt","tests/scenarios/storagenetwork-processing-cradle-whole-input-shortage-paid.txt"],"cues":["SSN_CRADLE_WHOLE_ARENA","SSN_CRADLE_WHOLE_EMPTY_SETUP","SSN_CRADLE_WHOLE_INITIAL_FUNDS","SSN_CRADLE_WHOLE_SIX_REAL_ITEMS_MOUNTED","SSN_CRADLE_WHOLE_EXACT_REAL_QUEUED_SAMPLE","SSN_CRADLE_WHOLE_SHORTAGE_WARM_REFUSES_PREFIX","SSN_CRADLE_WHOLE_COLD_ARENA_6827","SSN_CRADLE_WHOLE_SHORTAGE_COLD_REFUSES_PREFIX","SSN_CRADLE_WHOLE_EXACT_TEN_NOW_PHYSICALLY_FUNDED","SSN_CRADLE_WHOLE_WHOLE_TEN_ARRIVES_NO_DUPLICATE","SSN_CRADLE_WHOLE_REAL_MARKED_OUTPUT_PAID","SSN_CRADLE_WHOLE_OUTPUT_RETURNED_CYCLE_FINISHED","SSN_CRADLE_WHOLE_COLD_ARENA_6841","SSN_CRADLE_WHOLE_COLD_COMPLETE_NO_REPLAY","SSN_CRADLE_WHOLE_FULL_PAID_CUSTODY_RETURNED"],"completed_clock":{"first_id":6801,"deltas":[12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,0,180,null,180,0,12,12,12,0,240,0,12,12,12,0,180,null,180,12,12,12,12,12,12,12,12,12,12]}},
  "backpack-mob-loot": {"product_branch":"dot/pack-bp-configured-mob-loot-source-paid-dec31","crate":"sophisticated-backpacks","fixture":"sophisticated-backpacks-configured-mob-loot-paid","profile":"strict-fast","preflight":true,"actor":"MobMapKeeper","seed":7635,"view":3,"simulation":3,"port":31132,"source_paths":["engine/moddedmc-bot/src/actions.rs","engine/moddedmc-bot/src/main.rs","mods/sophisticated-backpacks/src/mob_backpacks.rs","tests/client/sophisticated-backpacks-configured-mob-loot-paid.txt","tests/fixtures/sophisticated-backpacks-configured-mob-loot-paid.json","tests/scenarios/sophisticated-backpacks-configured-mob-loot-paid.txt"],"cues":["MOBMAP_ARENA_READY","MOBMAP_REAL_FUNDS","MOBMAP_MAPARROWS_PRE","MOBMAP_MAPARROWS_PAID","MOBMAP_MAPEMPTY_PRE","MOBMAP_MAPEMPTY_PAID","MOBMAP_MAPEXCLUDED_PRE","MOBMAP_MAPEXCLUDED_PAID","MOBMAP_WARM_ALL","MOBMAP_COLD_ALL","MOBMAP_COLD_TICKED_NO_DUPLICATE"],"config_file":{"source":"tests/fixtures/sophisticated-backpacks-configured-mob-loot-paid.json","destination":"sophisticated-backpacks/entity-backpacks.json"}},
  "vallumraptor-elder": {"product_branch":"dot/encounters-vallumraptor-ordinary-elder-source-only-dec30","crate":"alexscaves","fixture":"alexscaves-vallumraptor-ordinary-paid-egg-elder","profile":"pwsh","preflight":true,"actor":"elder_keeper","seed":12345,"view":4,"simulation":4,"port":31134,"source_paths":["mods/alexscaves/src/lib.rs","mods/alexscaves/src/mob_catalog.rs","mods/alexscaves/src/release_entities.rs","mods/alexscaves/src/vallumraptor_elder.rs","tests/client/alexscaves-vallumraptor-ordinary-paid-egg-elder.txt","tests/client/alexscaves-vallumraptor-ordinary-regeneration-paid.txt","tests/scenarios/alexscaves-vallumraptor-ordinary-paid-egg-elder.txt","tests/scenarios/alexscaves-vallumraptor-ordinary-regeneration-paid.txt"],"cues":["RE_ARENA_LOADED","RE_SAFE_SPAWN","RE_REAL_PAYER","RE_PAID_01","RE_PAID_02","RE_PAID_03","RE_PAID_04","RE_PAID_05","RE_PAID_06","RE_PAID_07","RE_PAID_08","RE_PAID_09","RE_PAID_10","RE_PAID_11","RE_PAID_12","RE_DERIVED_BOTH_CLASSES","RE_WITNESS_PREIMAGES","RE_ELDER_REAL_SWORD","RE_ELDER_ACTUAL_ARMOR","RE_PLAIN_REAL_SWORD","RE_WARM_WOUNDS","RE_COLD_CHUNKS","RE_COLD_WOUNDS","RE_ELDER_FIRST_COLD_TICK"]}
}''')
PUBLIC_MAX_TEXT = 64 << 20
PUBLIC_JAR_SIZE = 64187408
PUBLIC_JAR_HASH = "ca9ff6a1b27e603d4abb3660eb00884019675471f8cfe99a4f4659d2c79ffa96"

def public_paths(case):
    return sorted(set(PUBLIC_COMMON + case["source_paths"] +
                      [f"mods/{case['crate']}/Cargo.toml", f"mods/{case['crate']}/module-lock.json"]))


def public_catalogue(raw, env):
    """Pure admission of the sole reviewed tracked data row, never a job/command manifest."""
    need(len(raw) <= 65536, "oversized public catalogue")
    def unique(pairs):
        result = dict(pairs)
        need(len(result) == len(pairs), "duplicate public catalogue key")
        return result
    data = json.loads(raw, object_pairs_hook=unique)
    exact_keys(data, "version cases")
    need(type(data["version"]) is int and data["version"] == 1 and
         isinstance(data["cases"], list) and len(data["cases"]) == 1, "one public case required")
    row = data["cases"][0]
    exact_keys(row, "case base product product_tree crate_tree owner rows")
    need(isinstance(row["case"], str) and row["case"] in PUBLIC_CASES, "unknown public case")
    case = PUBLIC_CASES[row["case"]]
    for field in ("base", "product", "product_tree", "crate_tree", "owner"):
        need(isinstance(row[field], str) and re.fullmatch("[a-f0-9]{40}", row[field]), "bad public identity")
    branch = f"dot/public-native-catalogue-{row['case']}-{row['product']}"
    need(env.get("GITHUB_EVENT_NAME") == "pull_request" and
         env.get("GITHUB_REPOSITORY") == PUBLIC_REPOSITORY and
         env.get("PR_HEAD_REPO") == PUBLIC_REPOSITORY and env.get("PR_DRAFT") == "true" and
         env.get("PR_BASE_REF") == "main" and env.get("PR_BASE") == row["base"] and
         env.get("PR_TRIAL_BRANCH") == branch and re.fullmatch("[a-f0-9]{40}", env.get("PR_HEAD", "")),
         "public event or exact trial identity differs")
    need(isinstance(row["rows"], list) and len(row["rows"]) == len(public_paths(case)), "wrong public source count")
    paths = []
    for item in row["rows"]:
        exact_keys(item, "path mode oid bytes sha256")
        need(isinstance(item["path"], str) and item["mode"] in ("100644", "100755") and
             isinstance(item["oid"], str) and re.fullmatch("[a-f0-9]{40}", item["oid"]) and
             isinstance(item["sha256"], str) and STAMP.fullmatch(item["sha256"]) and
             type(item["bytes"]) is int and 0 <= item["bytes"] <= (8 << 20), "bad public source row")
        paths.append(item["path"])
    need(paths == public_paths(case) and sum(x["bytes"] for x in row["rows"]) <= 32 << 20,
         "wrong fixed public source domain")
    return row, case


def public_regular(path):
    need(path.is_absolute() and not path.is_symlink() and path.resolve(strict=True) == path and path.is_file(),
         "redirected or missing public regular file")
    return path


def public_read(path, limit, *, nonempty=False):
    import stat
    public_regular(path)
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW), "rb") as handle:
        st = os.fstat(handle.fileno())
        need(stat.S_ISREG(st.st_mode) and 0 <= st.st_size <= limit and (st.st_size or not nonempty),
             "public file size/type refused")
        raw = handle.read(limit + 1)
        need(len(raw) == st.st_size, "public file changed while read")
    return raw


def public_git(root, *args):
    return subprocess.check_output(["git", "--no-replace-objects", "-c", "credential.helper=", "-c", "core.hooksPath=/dev/null", "-C", str(root), *args], timeout=45)


def public_sources(root, revision, rows):
    """Independent working bytes and literal Git object membership."""
    actual = public_git(root, "ls-tree", "-lz", revision, "--", *(":(literal)" + r["path"] for r in rows))
    by_path = {}
    for line in actual.split(b"\0"):
        if not line:
            continue
        meta, rel = line.decode("utf-8").split("\t", 1)
        mode, kind, oid, size = meta.split()
        need(kind == "blob" and rel not in by_path, "not a public tracked regular blob")
        by_path[rel] = (mode, oid, int(size))
    need(set(by_path) == {x["path"] for x in rows}, "public tracked source domain changed")
    hashes = {}
    for item in rows:
        rel = item["path"]
        path = root / rel
        raw = public_read(path, item["bytes"])
        git_oid = hashlib.sha1(f"blob {len(raw)}\0".encode() + raw).hexdigest()
        digest = hashlib.sha256(raw).hexdigest()
        need(by_path[rel] == (item["mode"], item["oid"], item["bytes"]) and
             len(raw) == item["bytes"] and git_oid == item["oid"] and digest == item["sha256"] and
             bool(path.stat().st_mode & 0o111) == (item["mode"] == "100755"), "public source identity changed")
        hashes[rel] = digest
    return hashes


def public_admission(root, env):
    raw = public_read(root / PUBLIC_CATALOGUE, 65536, nonempty=True)
    row, case = public_catalogue(raw, env)
    g = lambda *args: public_git(root, *args)
    head, base, product = env["PR_HEAD"], row["base"], row["product"]
    need(g("config", "--get", "remote.origin.url").strip() in
         (b"https://github.com/devmogged/moddedMC-rust", b"https://github.com/devmogged/moddedMC-rust.git"),
         "public origin differs")
    def parents(rev):
        return [x[7:].decode("ascii") for x in g("cat-file", "commit", rev).split(b"\n\n", 1)[0].splitlines()
                if x.startswith(b"parent ")]
    def ref(branch, commit):
        name = "refs/heads/" + branch
        need(g("ls-remote", "--exit-code", "--refs", "origin", name) ==
             f"{commit}\t{name}\n".encode(), "public advertised ref differs")
    merged = g("rev-parse", "HEAD").strip().decode()
    need(parents(merged) == [base, head], "public merge parents differ")
    ref("main", base)
    ref(env["PR_TRIAL_BRANCH"], head)
    ref(case["product_branch"], product)
    g("fetch", "--no-tags", "--no-recurse-submodules", "--depth=16", "origin", product)
    need(parents(head) == [product], "public trial is not exact product child")
    g("merge-base", "--is-ancestor", base, product)
    need(g("rev-parse", product + "^{tree}").strip().decode() == row["product_tree"] and
         g("rev-parse", "HEAD^{tree}") == g("rev-parse", head + "^{tree}"), "public product or merge tree differs")
    need(g("diff", "--name-status", "--no-renames", "--no-ext-diff", "--no-textconv", "-z", product, head) ==
         ("M\0" + PUBLIC_CATALOGUE + "\0").encode(), "public trial changes more than its catalogue row")
    need(g("cat-file", "blob", base + ":" + PUBLIC_CATALOGUE) ==
         g("cat-file", "blob", product + ":" + PUBLIC_CATALOGUE) == PUBLIC_EMPTY and
         g("cat-file", "blob", head + ":" + PUBLIC_CATALOGUE) == raw, "public catalogue custody differs")
    need(g("rev-parse", product + ":mods/" + case["crate"]).strip().decode() == row["crate_tree"] and
         g("rev-parse", "HEAD:mods/" + case["crate"]).strip().decode() == row["crate_tree"],
         "public crate tree differs")
    for rev in (base, product, head):
        need(g("rev-parse", rev + ":engine/pumpkin").strip().decode() == row["owner"], "public owner gitlink differs")
    for path in PUBLIC_BUILD_CONTROLS:
        need(g("rev-parse", base + ":" + path) == g("rev-parse", product + ":" + path),
             "public shared build controls changed")
    owner = root / "engine/pumpkin"
    need(owner.resolve(strict=True) == owner and public_git(owner, "rev-parse", "HEAD").strip().decode() == row["owner"],
         "public nested owner differs")
    # Actual regular bytes are bound to both product and trial, not an inferred crate subtree.
    return row, case, merged, public_sources(root, product, row["rows"])


def public_datapack(case, rows, directory):
    if "datapack" not in case:
        return True
    need(directory.is_dir() and not directory.is_symlink() and directory.resolve(strict=True) == directory,
         "public datapack root differs")
    prefix = "tests/fixtures/" + case["fixture"] + "/"
    want = {r["path"][len(prefix):]: r for r in rows if r["path"].startswith(prefix)}
    need(sorted(want) == case["datapack_members"], "public datapack fixed files differ")
    dirs = {str(Path(name).parent) for name in want}
    dirs |= {str(p) for name in want for p in Path(name).parents if str(p) != "."}
    dirs.discard(".")
    actual_files, actual_dirs = set(), set()
    for path in directory.rglob("*"):
        need(not path.is_symlink() and path.resolve(strict=True) == path, "linked public datapack member")
        rel = path.relative_to(directory).as_posix()
        if path.is_dir():
            actual_dirs.add(rel)
        else:
            need(path.is_file() and rel in want, "unexpected public datapack member")
            row = want[rel]
            raw = public_read(path, row["bytes"])
            need(len(raw) == row["bytes"] and hashlib.sha256(raw).hexdigest() == row["sha256"],
                 "public datapack bytes changed")
            actual_files.add(rel)
    need(actual_files == set(want) and actual_dirs == dirs, "public datapack membership differs")
    return True


def public_staged_config(case, rows, work):
    """Require the exact fixed config bytes after gameplay before disposing of its run."""
    spec = case.get("config_file")
    if spec is None:
        return True
    matched = [row for row in rows if row["path"] == spec["source"]]
    need(len(matched) == 1, "public staged config source differs")
    row = matched[0]
    raw = public_read(work / "config" / spec["destination"], row["bytes"])
    need(len(raw) == row["bytes"] and hashlib.sha256(raw).hexdigest() == row["sha256"],
         "public staged config bytes differ")
    return True


def public_argv(case, root, work, server, bot, mods, python, pwsh):
    fixture = "tests/scenarios/" + case["fixture"] + ".txt"
    if case["profile"] == "strict-fast":
        return [python, "-B", "scripts/fast_scenario.py", fixture, "--run-dir", str(work),
                "--port", str(case["port"]), "--seed", str(case["seed"]), "--view-distance", str(case["view"]),
                "--simulation-distance", str(case["simulation"]), "--compression", "--required-mmc-count", "1",
                "--strict-proof", "--no-cache", "--fail-fast", "--keep-run-dir", "--exe", str(server),
                "--bot-exe", str(bot), "--mods-dir", str(mods)]
    need(case["profile"] == "pwsh", "unrecognized public runner profile")
    return [pwsh, "-NoProfile", "-File", "scripts/scenario.ps1", "-Scenario", fixture,
            "-RunDir", work.relative_to(root).as_posix(), "-Port", str(case["port"]), "-Seed", str(case["seed"]),
            "-ViewDistance", str(case["view"]), "-SimulationDistance", str(case["simulation"]),
            "-Compression", "-RequiredMmcCount", "1", "-NoCache", "-FailFast", "-Keep",
            "-Exe", str(server), "-BotExe", str(bot), "-ModsDirectory", str(mods)]


def public_screen(raws, case, public_jar):
    """Same public synthetic refusal-only screen; never modify retained bytes."""
    cleaned = {}
    for name, raw in raws.items():
        text = raw.decode("utf-8-sig", errors="strict")
        clean = re.sub(r"\x1b\[[0-9;]*m", "", text)
        need(not re.search(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]", clean), "unexpected control data")
        need(not re.search(r"(?i)-----BEGIN [A-Z ]*PRIVATE KEY-----|authorization\s*:\s*(?:bearer|basic)\s+\S+|\b(?:access_token|api[_-]?key|client_secret|private_key|password|cookie)\s*[:=]\s*\S+", clean),
             "credential-like content")
        need(not re.search(r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AIza[A-Za-z0-9_-]{20,}|sk-[A-Za-z0-9_-]{20,}|AKIA[A-Z0-9]{16})\b", clean),
             "credential-like token")
        need(not re.search(r"(?m)(?:^|\s)(?:[A-Z_][A-Z0-9_]*(?:TOKEN|SECRET|PASSWORD|CREDENTIALS|COOKIE)|PATH|HOME|USER|GITHUB_[A-Z0-9_]+|ACTIONS_[A-Z0-9_]+)\s*=\s*\S+", clean),
             "environment assignment")
        need(not re.search(r"(?i)(?:^|[/\\])(?:\.ssh|\.aws|\.kube|\.codex|\.git-credentials|\.config[/\\](?:gh|gcloud)|cross-workspace-inputs)(?:[/\\]|\b)", clean),
             "private path")
        for line in clean.splitlines():
            need("moddedmc: cannot read local asset JAR" not in line, "unverified asset admission")
            need("moddedmc: using local " not in line or
                 line.endswith("moddedmc: using local " + str(public_jar) + " resource assets"),
                 "unexpected asset admission")
            for match in re.finditer(r"\b(?:joined as|UUID of player)\s+([A-Za-z0-9_]{1,16})\b|\b([A-Za-z0-9_]{1,16})\s+(?:joined the game|left the game|logged in)\b", line):
                need((match.group(1) or match.group(2)) == case["actor"], "unexpected player identity")
        cleaned[name] = clean
    observations = []
    cue_pattern = re.compile(r"\b(?:" + "|".join(map(re.escape, case["cues"])) + r")\s*$")
    completed = re.compile(r"Completed overworld game time [0-9]+: [0-9]+ tick\(s\)$")
    age = completed if case["actor"] == "ToolCycle" else re.compile(r"The game time is [0-9]+ tick\(s\)$")
    patterns = [cue_pattern, age, re.compile(r"Seed: \[" + str(case["seed"]) + r"\]$"),
                re.compile(r"following entity data:\s*(\[I;\s*-?\d+,\s*-?\d+,\s*-?\d+,\s*-?\d+\])$")]
    if age != completed:
        patterns.append(completed)
    for line in cleaned["scenario.stdout"].splitlines():
        if not line.lstrip().startswith("ok: "):
            continue
        for pattern in patterns:
            if match := pattern.search(line):
                observations.append("synthetic fixture observation: " +
                                    (match.group(1) if match.lastindex else match.group(0).strip()))
    observations.extend("synthetic normal-stop exit-code=" + v for v in
                        re.findall(r"(?m)^\[scenario\] normal-stop exit-code=(-?\d+)$", cleaned["scenario.log"]))
    if case["profile"] == "strict-fast":
        observations.extend("synthetic strict-boot loaded-mmc-count=" + v for v in
                            re.findall(r"(?m)^\[scenario\] strict-boot loaded-mmc-count=(\d+)$", cleaned["scenario.stdout"]))
    if "datapack" in case:
        observations.extend("synthetic normal-boot loaded-mmc-count=" + v for v in
                            re.findall(r"(?m)^\s*ok: moddedmc: loaded (\d+) mods in [^\r\n]+$", cleaned["scenario.stdout"]))
    return observations

def public_completed_clock(case, observations):
    """Grade the fixed completed-time windows without loosening a numeric fixture regex."""
    spec = case.get("completed_clock")
    if spec is None:
        return True
    stamps = []
    for obs in observations:
        match = re.fullmatch(r"synthetic fixture observation: Completed overworld game time ([0-9]+): ([0-9]+) tick\(s\)", obs)
        if match:
            if any(len(value) > 20 for value in match.groups()):
                return False
            stamps.append(tuple(map(int, match.groups())))
    deltas = spec["deltas"]
    first = spec["first_id"]
    if [serial for serial, _ in stamps] != list(range(first, first + len(deltas) + 1)):
        return False
    # None identifies a normal cold start before freeze, not a measured frozen interval.
    return all(delta is None or after[1] - before[1] == delta
               for before, after, delta in zip(stamps, stamps[1:], deltas))


def public_trusted_current(root, base):
    """Recheck fixed trusted code after ordinary builds; the workflow does this before Python imports."""
    from itertools import chain
    expected = {}
    raw = public_git(root, "ls-tree", "-rtlz", base, "--", "scripts", ".github")
    for line in raw.split(b"\0"):
        if not line:
            continue
        meta, rel = line.decode("utf-8").split("\t", 1)
        mode, kind, oid, size = meta.split()
        need(rel not in expected, "duplicate trusted source path")
        expected[rel] = (mode, kind, oid, size)
    observed = {}
    for name in ("scripts", ".github"):
        folder = root / name
        for path in chain((folder,), folder.rglob("*")):
            rel = path.relative_to(root).as_posix()
            need(path.resolve(strict=True) == path and not path.is_symlink() and rel in expected,
                 "extra or redirected trusted source")
            mode, kind, oid, size = expected[rel]
            if kind == "tree":
                need(mode == "040000" and path.is_dir(), "trusted directory differs")
            else:
                need(kind == "blob" and mode in ("100644", "100755"), "trusted file mode refused")
                data = public_read(path, int(size))
                need(len(data) == int(size) and hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest() == oid and
                     bool(path.stat().st_mode & 0o111) == (mode == "100755"), "trusted physical bytes changed")
            observed[rel] = True
    need(set(observed) == set(expected), "trusted physical source domain changed")


def public_asset(root, env):
    import urllib.parse
    import urllib.request
    jar = root / "cache/mc-26.4.1/server.jar"
    need(env["MC_VERSION"] == "26.4.1" and env["PUMPKIN_MINECRAFT_SERVER_JAR"] == str(jar) and
         public_regular(jar).stat().st_size == PUBLIC_JAR_SIZE and sha(jar) == PUBLIC_JAR_HASH,
         "public Mojang JAR differs")
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *args, **kwargs):
            return None
    opener = urllib.request.build_opener(NoRedirect())
    def metadata(url):
        u = urllib.parse.urlsplit(url)
        need(u.scheme == "https" and u.netloc == "piston-meta.mojang.com" and
             u.username is None and u.password is None and not u.query and not u.fragment,
             "unexpected official metadata origin")
        with opener.open(url, timeout=25) as stream:
            need(stream.geturl() == url and stream.status == 200, "official metadata response differs")
            raw = stream.read((2 << 20) + 1)
        need(len(raw) <= 2 << 20, "oversized official metadata")
        return json.loads(raw)
    manifest = metadata("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
    rows = [x for x in manifest["versions"] if x["id"] == "26.4.1"]
    need(len(rows) == 1 and re.fullmatch(r"https://piston-meta\.mojang\.com/v1/packages/[a-f0-9]{40}/26\.4\.1\.json",
                                        rows[0]["url"]), "official version metadata differs")
    server = metadata(rows[0]["url"])["downloads"]["server"]
    need(server["size"] == PUBLIC_JAR_SIZE and re.fullmatch("[a-f0-9]{40}", server["sha1"]), "public server metadata differs")
    with jar.open("rb") as handle:
        need(hashlib.file_digest(handle, "sha1").hexdigest() == server["sha1"], "public Mojang SHA-1 differs")
    return jar


def public_runtime(files):
    return {name: (public_regular(path).stat().st_size, sha(path)) for name, path in files.items()}


def public_effective_build_controls(root, cargo_home):
    """Check only Cargo's effective fixed root/engine and ancestor lookup paths, never read credentials."""
    need(root.resolve(strict=True) == root and cargo_home.resolve(strict=True) == cargo_home,
         "public build control root differs")
    for cwd in (root, root / "engine"):
        folder = cwd / ".cargo"
        need(folder.is_dir() and not folder.is_symlink() and folder.resolve(strict=True) == folder and
             {path.name for path in folder.iterdir()} == {"config.toml"},
             "unexpected public checkout Cargo control")
        public_regular(folder / "config.toml")
    for folder in {cargo_home, *(parent / ".cargo" for parent in root.parents)}:
        if folder.exists() or folder.is_symlink():
            need(folder.is_dir() and not folder.is_symlink() and folder.resolve(strict=True) == folder,
                 "redirected public ancestor Cargo control")
            for name in ("config", "config.toml", "credentials", "credentials.toml"):
                path = folder / name
                need(not path.exists() and not path.is_symlink(), "unexpected effective Cargo configuration")
    for path in (root / "rust-toolchain", root / "engine/rust-toolchain", root / "engine/rust-toolchain.toml"):
        need(not path.exists() and not path.is_symlink(), "unexpected public nested Rust toolchain")
    public_regular(root / "rust-toolchain.toml")


def public_source_intact(root, row, case, merged, source, head, cargo_home):
    public_trusted_current(root, row["base"])
    public_effective_build_controls(root, cargo_home)
    need(public_git(root, "rev-parse", "HEAD").strip().decode() == merged and
         public_git(root, "cat-file", "blob", head + ":" + PUBLIC_CATALOGUE) ==
         public_read(root / PUBLIC_CATALOGUE, 65536) and
         public_sources(root, row["product"], row["rows"]) == source, "public source changed")
    if "datapack" in case:
        public_datapack(case, row["rows"], root / "tests/fixtures" / case["fixture"])

def public_outcome(rc, ready, stage_ok):
    return rc if rc else int(not (ready and stage_ok))


def public_native_ci():
    """Only the fixed ordinary same-repository CI step calls this entrypoint."""
    need(sys.platform.startswith("linux"), "public Native requires the standard Linux CI runner")
    env = os.environ
    root = ROOT
    need(root == Path(env["GITHUB_WORKSPACE"]).resolve(strict=True) == Path.cwd(), "public root differs")
    row, case, merged, source = public_admission(root, env)
    public_trusted_current(root, row["base"])
    cargo_home = Path(env["CARGO_HOME"])
    public_effective_build_controls(root, cargo_home)
    jar = public_asset(root, env)
    tmp, runner = Path(env["PUBLIC_NATIVE_TMP"]), Path(env["RUNNER_TEMP"])
    need(tmp.parent == runner == runner.resolve(strict=True) and tmp.name.startswith("mmc-public-native.") and
         tmp.resolve(strict=True) == tmp and tmp.is_dir(), "public temporary root differs")
    python, pwsh = env["PUBLIC_NATIVE_PYTHON"], env["PUBLIC_NATIVE_PWSH"]
    need(os.access(public_regular(Path(python)), os.X_OK) and os.access(public_regular(Path(pwsh)), os.X_OK),
         "public runner executable differs")
    run_root = root / "run"
    run_root.mkdir(exist_ok=True)
    need(run_root.resolve(strict=True) == run_root and not run_root.is_symlink(), "public run root redirected")
    work, evidence = run_root / "ci-public-native", run_root / "ci-public-native-evidence"
    target, mods = tmp / "target", tmp / "mods"
    need(all(not p.exists() and not p.is_symlink() for p in (work, evidence, target, mods)),
         "public owned output already exists")
    evidence.mkdir()
    if "datapack" in case:
        public_datapack(case, row["rows"], root / "tests/fixtures" / case["fixture"])
    ordinary = {key: env[key] for key in ("PATH", "HOME", "TMPDIR", "LANG", "LC_ALL", "CARGO_HOME",
                                            "RUSTUP_HOME", "GIT_TERMINAL_PROMPT", "CARGO_BUILD_JOBS", "CARGO_INCREMENTAL",
                                            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
                                            "MC_VERSION", "PUMPKIN_MINECRAFT_SERVER_JAR")}
    def command(argv, *, cwd=root, child_env=None):
        subprocess.run(argv, cwd=cwd, env=ordinary if child_env is None else child_env, check=True)
    if case["preflight"]:
        command([python, "-B", "scripts/fast_scenario.py", "--validate-only",
                 "tests/scenarios/" + case["fixture"] + ".txt"])
    import tomllib
    channel = tomllib.loads(public_read(root / "rust-toolchain.toml", 65536).decode("utf-8"))["toolchain"]["channel"]
    need(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", channel), "public Rust toolchain is not exact")
    versions = []
    for cwd in (root, root / "engine"):
        pair = [subprocess.check_output([tool, "--version"], cwd=cwd, env=ordinary, timeout=20).decode("utf-8").strip()
                for tool in ("rustc", "cargo")]
        need(all(v.split()[1] == channel for v in pair), "public ordinary Rust toolchain differs")
        versions.extend(pair)
    versions.append(subprocess.check_output([pwsh, "--version"], cwd=root, env=ordinary, timeout=20).decode("utf-8").strip())
    need(re.match(r"^PowerShell 7\.", versions[-1]), "public ordinary PowerShell differs")
    inputs = (f"product={row['product']}\ntrial={env['PR_HEAD']}\nmerge={merged}\n"
              + public_git(root, "rev-parse", "HEAD^{tree}").decode()
              + public_git(root / "engine/pumpkin", "rev-parse", "HEAD").decode()
              + "\n".join(versions) + "\n" + "".join(f"{digest}  {rel}\n" for rel, digest in source.items()))
    command(["cargo", "build", "--locked", "-p", "pack-dev", "-p", "moddedmc-bot"], cwd=root / "engine")
    build_env = dict(ordinary, CARGO_TARGET_DIR=str(target), MODDEDMC_ASSET_JARS=str(jar))
    command(["cargo", "build", "--locked", "--profile", "pack", "-p", case["crate"]], child_env=build_env)
    command([pwsh, "-NoProfile", "-File", "scripts/pack-mod.ps1", "-Crate", case["crate"], "-OutDir", str(mods)],
            child_env=build_env)
    pkg = mods / (case["crate"] + ".mmc")
    need(mods.resolve(strict=True) == mods and {p.name for p in mods.iterdir()} == {pkg.name},
         "public package set differs")
    server, bot = root / "engine/target/debug/pack-dev", root / "engine/target/debug/moddedmc-bot"
    need(os.access(public_regular(server), os.X_OK) and os.access(public_regular(bot), os.X_OK),
         "public native binaries unavailable")
    files = {"server.jar": jar, "pack-dev": server, "moddedmc-bot": bot, pkg.name: pkg}
    runtime = public_runtime(files)
    inputs += "".join(f"{name} bytes={size} sha256={digest}\n" for name, (size, digest) in runtime.items())
    initial = inputs.encode()
    with (evidence / "inputs.txt").open("xb") as handle:
        handle.write(initial)
    print(inputs, end="", flush=True)
    public_source_intact(root, row, case, merged, source, env["PR_HEAD"], cargo_home)
    need(public_runtime(files) == runtime and not work.exists() and not work.is_symlink() and
         evidence.resolve(strict=True) == evidence and {p.name for p in evidence.iterdir()} == {"inputs.txt"} and
         public_read(evidence / "inputs.txt", PUBLIC_MAX_TEXT, nonempty=True) == initial,
         "public dispatch custody differs")
    home = tmp / "game-home"
    home.mkdir()
    child = {"PATH": env["PATH"], "HOME": str(home), "TMPDIR": str(home), "LANG": "C.UTF-8",
             "RUST_LOG": "info", "MODDEDMC_ASSET_JARS": str(jar)}
    child["PYTHONDONTWRITEBYTECODE" if case["profile"] == "strict-fast" else "POWERSHELL_TELEMETRY_OPTOUT"] = "1"
    stdout = tmp / "scenario.stdout"
    with stdout.open("xb") as handle:
        rc = subprocess.run(public_argv(case, root, work, server, bot, mods, python, pwsh),
                            cwd=root, env=child, stdout=handle, stderr=subprocess.STDOUT, check=False).returncode
    return public_finish(root, row, case, merged, source, runtime, files, initial, tmp, runner, rc, env)


def public_finish(root, row, case, merged, source, runtime, files, initial, tmp, runner, rc, env):
    run_root = root / "run"
    work, evidence = run_root / "ci-public-native", run_root / "ci-public-native-evidence"
    stdout, jar = tmp / "scenario.stdout", files["server.jar"]
    # A finite real run may fail before a world/log exists. Never publish unverified partials.
    source_ok = runtime_ok = stage_ok = retained = public_ok = False
    config_ok = "config_file" not in case
    clock_ok = "completed_clock" not in case
    try:
        public_source_intact(root, row, case, merged, source, env["PR_HEAD"], Path(env["CARGO_HOME"]))
        source_ok = True
        runtime_ok = public_runtime(files) == runtime
    except (OSError, ValueError, subprocess.SubprocessError):
        pass
    try:
        stage_ok = public_datapack(case, row["rows"], work / "world/datapacks" / case.get("datapack", ""))
    except (OSError, ValueError):
        pass
    try:
        config_ok = public_staged_config(case, row["rows"], work)
    except (OSError, ValueError):
        pass
    raw = {}
    observations = []
    try:
        need(source_ok and runtime_ok and evidence.resolve(strict=True) == evidence and
             {p.name for p in evidence.iterdir()} == {"inputs.txt"}, "public evidence custody changed")
        raw = {"inputs.txt": public_read(evidence / "inputs.txt", PUBLIC_MAX_TEXT, nonempty=True),
               "scenario.log": public_read(work / "scenario.log", PUBLIC_MAX_TEXT, nonempty=True),
               "scenario.stdout": public_read(stdout, PUBLIC_MAX_TEXT, nonempty=True)}
        need(raw["inputs.txt"] == initial and sum(map(len, raw.values())) <= PUBLIC_MAX_TEXT,
             "public evidence size or input changed")
        observations = public_screen(raw, case, jar)
        clock_ok = public_completed_clock(case, observations)
        public_ok = True
        for name in ("scenario.log", "scenario.stdout"):
            with (evidence / name).open("xb") as handle:
                handle.write(raw[name])
        need(all(public_read(evidence / name, PUBLIC_MAX_TEXT, nonempty=True) == value for name, value in raw.items()) and
             public_read(work / "scenario.log", PUBLIC_MAX_TEXT, nonempty=True) == raw["scenario.log"] and
             public_read(stdout, PUBLIC_MAX_TEXT, nonempty=True) == raw["scenario.stdout"], "public raw copy/source changed")
        retained = True
    except (OSError, ValueError, UnicodeError):
        print("Public Native evidence safety/custody refused.", flush=True)
    cleanup = "refused"
    if work.is_dir() and not work.is_symlink() and work.resolve(strict=True) == work and work.parent == run_root:
        if subprocess.run(["rm", "-rf", "--one-file-system", "--", str(work)], check=False).returncode == 0 and not work.exists() and not work.is_symlink():
            cleanup = "disposed"
    elif not work.exists() and not work.is_symlink():
        cleanup = "not_created"
    status = (f"scenario_rc={rc}\nretained_exact_raw={int(retained)}\npublic_text_ok={int(public_ok)}\n"
              f"source_inputs_unchanged={int(source_ok)}\nruntime_inputs_unchanged={int(runtime_ok)}\n")
    if "datapack" in case:
        status += f"staged_datapack_exact={int(stage_ok)}\n"
    if "config_file" in case:
        status += f"staged_config_exact={int(config_ok)}\n"
    if "completed_clock" in case:
        status += f"completed_clock_exact={int(clock_ok)}\n"
    status += f"cleanup_status={cleanup}\n"
    if retained and public_ok and source_ok and runtime_ok:
        status += "".join(f"{hashlib.sha256(raw[n]).hexdigest()}  {n}\n" for n in sorted(raw))
        status += "".join(f"{len(raw[n])} {n}\n" for n in sorted(raw))
    terminal = status.encode()
    ready = False
    try:
        need(evidence.resolve(strict=True) == evidence and not evidence.is_symlink() and
             public_read(evidence / "inputs.txt", PUBLIC_MAX_TEXT, nonempty=True) == initial,
             "public terminal custody differs")
        with (evidence / "terminal.txt").open("xb") as handle:
            handle.write(terminal)
        need(retained and public_ok and source_ok and runtime_ok and cleanup == "disposed" and
             set(raw) == {"inputs.txt", "scenario.log", "scenario.stdout"} and
             {p.name for p in evidence.iterdir()} == set(raw) | {"terminal.txt"} and
             sum(map(len, raw.values())) + len(terminal) <= PUBLIC_MAX_TEXT and
             all(public_read(evidence / n, PUBLIC_MAX_TEXT, nonempty=True) == b for n, b in raw.items()) and
             public_read(evidence / "terminal.txt", PUBLIC_MAX_TEXT, nonempty=True) == terminal,
             "public evidence not ready")
        output = public_regular(Path(env["GITHUB_OUTPUT"]))
        need(output.is_relative_to(runner), "public output outside runner")
        with output.open("a", encoding="utf-8") as handle:
            handle.write("evidence_ready=true\n")
        ready = True
        print(status, end="")
        print("\n".join(observations), flush=True)
    except (OSError, ValueError):
        print("Public Native exact artifact not admitted.", flush=True)
    return public_outcome(rc, ready, stage_ok and config_ok and clock_ok)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("plan", type=Path, help="local reviewed JSON manifest; never a shell program")
    p.add_argument("--pwsh", default="pwsh")
    p.add_argument("--python", default=None, help="explicit Python 3 executable for version 3 plans")
    p.add_argument("--jobs", type=port_capacity.jobs, default="auto", help="parallel case count or auto")
    p.add_argument("--share-jobs", action="store_true", help="treat a numeric --jobs as an automatic upper bound")
    p.add_argument("--keep", action="store_true", help="retain generated worlds for paid/cold failure diagnosis")
    args = p.parse_args()
    try:
        plan_obj = json.loads(args.plan.read_text(encoding="utf-8"))
        interp = args.python if (plan_obj.get("version") == 3 and args.python) else args.pwsh
        validate(plan_obj)
        automatic = args.jobs == "auto" or args.share_jobs
        jobs = len(plan_obj["cases"]) if args.jobs == "auto" else args.jobs
        sys.exit(run(plan_obj, ROOT, interp, jobs, args.keep, automatic=automatic))
    except (OSError, TypeError, ValueError, subprocess.SubprocessError) as exc:
        sys.exit(f"Native batch: {exc}")
