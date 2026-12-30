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
