"""Run a finite importer cohort on one machine. Plans are reviewed local data, never shell."""
import argparse
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
import graphlib
import hashlib
import json
import math
import os
from pathlib import Path
import re
import random
import shutil
import socket
import stat
import subprocess
import sys
import time
import tomllib
import zipfile

import native_batch as nb
import port_audit
import port_capacity
import port_checks
import port_stock_inputs
import port_screen_art
from port_clients import check_client_actions, harness_report, outcome
from port_server import client_batch_command, client_command
from port_jar import safe_path

ID = re.compile(r"[a-z][a-z0-9_-]{0,79}")
CLIENT = re.compile(r"(?:[a-z0-9_-]+/)*[a-z0-9_-]+")
KINDS = {"native", "stock", "modules", "check"}
FIELDS = {"native": "manifest pwsh jobs", "stock": "scenario port kit harness rigs rig",
          "modules": "package release", "check": "package"}
COMMON = "id after kind"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def read_pinned_json(path, expected=None):
    with path.open("rb") as f:
        raw = f.read((2 << 20) + 1)
    require(len(raw) <= 2 << 20, "oversized plan")
    digest = hashlib.sha256(raw).hexdigest()
    if expected is not None:
        require(digest == expected, "unreviewed or changed plan")
    def unique(pairs):
        obj = dict(pairs)
        require(len(obj) == len(pairs), "duplicate JSON key")
        return obj
    return json.loads(raw, object_pairs_hook=unique), digest


def read_json(path, expected=None):
    return read_pinned_json(path, expected)[0]


def pin(rec):
    return nb.verify_file(rec)


def digest_obj(obj):
    return hashlib.sha256(json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def precheck(plan, width):
    nb.exact_keys(plan, "version revision tasks")
    require(type(plan["version"]) is int and plan["version"] == 1, "unknown cohort version")
    require(isinstance(plan["revision"], str) and re.fullmatch("[a-f0-9]{40}", plan["revision"]),
            "full checkout revision required")
    rows = plan["tasks"]
    require((width == "auto" or type(width) is int and width > 0) and isinstance(rows, list) and 0 < len(rows) <= 128,
            "positive machine width and 1..128 finite tasks required")
    tasks, seen, ports = {}, set(), set()
    for row in rows:
        kind = row["kind"]
        require(kind in KINDS, "unknown task kind")
        if kind == "native":
            require(("pwsh" in row) ^ ("python" in row), "native task requires exactly one of pwsh or python")
            runner_field = "python" if "python" in row else "pwsh"
            extra = " keep" if "keep" in row else ""
            nb.exact_keys(row, COMMON + " manifest " + runner_field + " jobs" + extra)
        elif kind == "stock":
            require(("scenario" in row) ^ ("scenarios" in row), "stock task requires exactly one of scenario or scenarios")
            scene_field = "scenarios" if "scenarios" in row else "scenario"
            extra = " keep" if "keep" in row else ""
            nb.exact_keys(row, COMMON + " " + scene_field + " port kit harness rigs rig" + extra)
        else:
            nb.exact_keys(row, COMMON + " " + FIELDS[kind])
        require(type(row.get("keep", False)) is bool, "keep must be boolean")
        name = row["id"]
        require(isinstance(name, str) and ID.fullmatch(name) and name not in tasks, "bad or duplicate task")
        after = row["after"]
        require(isinstance(after, list) and all(isinstance(x, str) and ID.fullmatch(x) for x in after)
                and len(set(after)) == len(after), "invalid dependency list")
        identity = digest_obj({k: v for k, v in row.items() if k not in ("id", "after")})
        require(identity not in seen, "duplicate operation in cohort")
        seen.add(identity)
        if kind == "native":
            require(type(row["jobs"]) is int and 1 <= row["jobs"] and
                    (width == "auto" or row["jobs"] <= width), "invalid native width")
        elif kind == "stock":
            require(type(row["rigs"]) is bool, "invalid client fixture")
            if "scenarios" in row:
                scenes = row["scenarios"]
                require(isinstance(scenes, list) and 1 <= len(scenes) <= 32
                        and all(isinstance(s, str) and CLIENT.fullmatch(s) for s in scenes)
                        and len(set(scenes)) == len(scenes), "invalid client fixture batch")
                for i in range(len(scenes)):
                    reserve(ports, row["port"] + 2 * i)
            else:
                require(isinstance(row["scenario"], str) and CLIENT.fullmatch(row["scenario"]), "invalid client fixture")
                reserve(ports, row["port"])
        else:
            require(ID.fullmatch(row["package"]), "invalid crate name")
        tasks[name] = row
    graph = {n: t["after"] for n, t in tasks.items()}
    require(not {dep for vals in graph.values() for dep in vals} - tasks.keys(), "unknown dependency")
    tuple(graphlib.TopologicalSorter(graph).static_order())  # Detect cycles before any launch.
    return tasks, ports


def reserve(used, n):
    require(type(n) is int and 1024 <= n <= 65534 and not {n, n + 1} & used,
            f"invalid/overlapping server and resource-pack ports: {n}")
    used.update((n, n + 1))


def resources(row, width, overlap_light, stock_slots=1):
    # The plan may never relax the machine's graphical or shared Cargo constraint.
    if row["kind"] == "native":
        return row["jobs"], 0, 0
    if row["kind"] == "stock":
        if stock_slots > 1:
            return 0, 0, 1
        return width, 1, 1
    if row["kind"] == "modules":
        return (0 if overlap_light else width), 1, 0
    return width, 1, 0


def drain(tasks, width, run, update, initial=None, stopping=lambda: False, overlap_light=False, stock_slots=1):
    """Fixed-order priority among READY tasks, backfill compatible work. Wait for completions, never poll."""
    require(type(stock_slots) is int and 1 <= stock_slots <= 16, "stock_slots must be 1..=16")
    status = dict(initial or {})
    active, ready = {}, set()
    used = [0, 0, 0]
    dependents = {name: 0 for name in tasks}
    for row in tasks.values():
        for dep in row["after"]:
            if dep in dependents:
                dependents[dep] += 1
    ordered_tasks = sorted(tasks.items(), key=lambda item: -dependents[item[0]])
    def record(n, state, **fields):
        status[n] = state
        update(n, {"status": state, "at": time.time(), **fields})
    with ThreadPoolExecutor(max_workers=min(len(tasks), width + stock_slots + 1)) as workers:
        while len(status) < len(tasks) or active:
            reserve_full = False
            for n, row in ordered_tasks:
                if n in status:
                    continue
                deps = [status.get(d) for d in row["after"]]
                if stopping() or any(d in ("blocked", "failed", "interrupted") for d in deps):
                    record(n, "interrupted" if stopping() else "blocked", reason="stop requested" if stopping()
                           else "failed prerequisite: " + ", ".join(d for d in row["after"]
                               if status.get(d) in ("blocked", "failed", "interrupted")))
                    continue
                if any(d != "passed" for d in deps):
                    continue
                if n not in ready:
                    ready.add(n)
                    update(n, {"status": "eligible", "at": time.time()})
                if reserve_full:
                    continue
                demand = resources(row, width, overlap_light, stock_slots=stock_slots)
                if used[0] + demand[0] > width or used[1] + demand[1] > 1 or used[2] + demand[2] > stock_slots:
                    if row["kind"] in ("stock", "check") and stock_slots == 1:
                        reserve_full = True  # Do not keep backfilling Native ahead of a ready critical stock/check.
                    continue
                used[0] += demand[0]
                used[1] += demand[1]
                used[2] += demand[2]
                record(n, "running")
                active[workers.submit(run, row)] = (n, demand)
            if active:
                for f in wait(active, return_when=FIRST_COMPLETED).done:
                    n, demand = active.pop(f)
                    used[0] -= demand[0]
                    used[1] -= demand[1]
                    used[2] -= demand[2]
                    try:
                        result = f.result()
                        state = "passed" if result.pop("ok") else ("blocked" if result.pop("no_process", False) else "failed")
                        record(n, state, **result)
                    except (OSError, ValueError, TypeError, KeyError, RuntimeError, subprocess.SubprocessError) as e:
                        record(n, "failed", reason=str(e)[:1000])
    return all(v == "passed" for v in status.values())


def check_mountinfo(raw):
    # Read kernel mount metadata, never enumerate Drive. This is a privacy boundary, not a load guard.
    for line in raw.splitlines():
        left, sep, right = line.partition(" - ")
        require(sep and len(left.split()) >= 5 and right.split(), "unreadable mount state")
        require(not right.split()[0].startswith("fuse.drive") and left.split()[4] != "/content/drive",
                "Drive recovery mount present: unmount before any project job")


def privacy_gate():
    if sys.platform.startswith("linux"):
        check_mountinfo(Path("/proc/self/mountinfo").read_text())


def clean(root, revision):
    require(nb.git(root, "rev-parse", "HEAD").decode().strip() == revision, "checkout revision not staged")
    require(not nb.git(root, "status", "--porcelain", "--untracked-files=normal"), "checkout is dirty")


def tracked(root, revision, name, *, selection_text=False):
    path = safe_path(root / name)
    line = nb.git(root, "ls-tree", "-z", revision, "--", ":(literal)" + name)
    require(line and line.count(b"\0") == 1, "missing tracked input: " + name)
    meta, leaf = line[:-1].split(b"\t", 1)
    mode, kind, oid = meta.split()
    require(mode in (b"100644", b"100755") and kind == b"blob" and leaf.decode() == name and path.is_file(),
            "tracked input is not the approved regular file: " + name)
    if nb.git(root, "hash-object", "--no-filters", str(path)).strip() != oid:
        # Only the two human-readable indexes may have checkout line endings.
        # Executed inputs and fixture bytes always require the exact blob.
        require(selection_text and (name == "docs/MECHANICS.md" or name.endswith("/hook-checks.json"))
                and path.read_bytes().replace(b"\r\n", b"\n") == nb.git(root, "cat-file", "blob", oid.decode()),
                "tracked input is not the approved regular file: " + name)
    return path


def engine_pin(root, revision):
    relative = "engine/pumpkin"
    expected = nb.git(root, "rev-parse", revision + ":" + relative).strip()
    actual = nb.git(root / relative, "rev-parse", "HEAD").strip()
    require(actual == expected and not nb.git(root / relative, "status", "--porcelain", "--untracked-files=normal"),
            "unstaged or dirty engine dependency")


_PWSH7_CACHE = {}


def verify_pwsh7(pwsh, digest=None):
    key = (str(pwsh), digest)
    if key in _PWSH7_CACHE:
        return _PWSH7_CACHE[key]
    ver = subprocess.run([pwsh, "--version"], capture_output=True, text=True, timeout=20)
    out = ver.stdout.strip()
    match = re.fullmatch(r"(?:PowerShell\s+)?(7\.\d+\.\d+(?:[-+][a-zA-Z0-9.+-]+)?)", out)
    if ver.returncode or not match:
        ver = subprocess.run([pwsh, "-NoProfile", "-NonInteractive", "-Command", "$PSVersionTable.PSVersion.ToString()"],
                             capture_output=True, text=True, timeout=20)
        match = re.fullmatch(r"(7\.\d+\.\d+(?:[-+][a-zA-Z0-9.+-]+)?)", ver.stdout.strip())
    require(not ver.returncode and match is not None, "stock supervisor needs approved PowerShell 7")
    version = match[1]
    _PWSH7_CACHE[key] = version
    return version


def pick_free_port_base(count, *, low=26000, high=48000):
    """Find a contiguous block of `count` disjoint server/pack port pairs."""
    span = max(1, count) * 2
    candidates = list(range(low, high - span, 2))
    random.shuffle(candidates)
    for base in candidates[:256]:
        sockets = []
        ok = True
        try:
            for offset in range(span):
                sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
                try:
                    sock.bind(("127.0.0.1", base + offset))
                    sockets.append(sock)
                except OSError:
                    sock.close()
                    ok = False
                    break
            if ok:
                return base
        finally:
            for sock in sockets:
                sock.close()
    raise RuntimeError(f"could not find {count} free port pairs in {low}..{high}")


def stock_path(pwsh):
    # Preserve first usable absolute directory only; /bin and /usr/bin may resolve to the same place.
    parts = [str(pwsh.parent), *os.environ.get("PATH", "").split(os.pathsep)]
    entries = dict.fromkeys(str(Path(p).resolve()) for p in parts if p and Path(p).is_absolute() and Path(p).is_dir())
    path = os.pathsep.join(entries)
    selected = shutil.which("pwsh", path=path)
    require(selected and Path(selected).resolve(strict=True) == pwsh, "stock supervisor would select a different PowerShell")
    return path


def stock_fixture_sources(root, scene, packages=None, *, lines=None):
    # The harness remains the gameplay grammar authority. A reviewed optional
    # leading package declaration binds the exact supplied immutable kit, not
    # inferred namespaces, item strings or transitive dependency guesses.
    declared = None
    inputs = []
    leading = True
    if lines is None:
        lines = scene.read_text(encoding="utf-8-sig").splitlines()
    check_client_actions(lines, scene.name)
    for raw_line in lines:
        line = raw_line.strip()
        if re.match(r"^#\s*packages\s*:", line):
            require(leading and declared is None, "duplicate or late stock package declaration")
            match = re.fullmatch(r"# packages: (\S+(?: \S+)*)", line)
            require(match is not None, "invalid stock package declaration")
            declared = match[1].split(" ")
            require(all(nb.MOD.fullmatch(name) for name in declared) and len(set(declared)) == len(declared),
                    "invalid or duplicate declared stock package")
            if packages is not None:
                require(set(declared) == set(packages),
                        f"stock fixture kit mismatch: declared {sorted(declared)}, selected {sorted(packages)}")
            continue
        if not line or line.startswith("#"):
            continue
        leading = False
        words = line.split()
        if words[0] not in {"world-file", "config-file", "client-config-file", "config-update"}:
            continue
        require(len(words) == 3 and not Path(words[1]).is_absolute(), "invalid stock fixture source")
        raw = scene.parent / words[1]
        normal = Path(os.path.normpath(raw))
        require(normal.is_relative_to(root / "tests") and not any(p.is_symlink() for p in (raw, *raw.parents)),
                "stock fixture escapes the approved tracked sources")
        inputs.append(normal.relative_to(root).as_posix())
    return declared, inputs


def stock_fixture_inputs(root, revision, scene, packages, *, lines=None):
    _, inputs = stock_fixture_sources(root, scene, packages, lines=lines)
    for name in inputs:
        dep = tracked(root, revision, name)
        require(dep.stat().st_size <= 64 << 20, "stock fixture exceeds harness limit")


def preflight_stock_scenes(names, root, revision, packages):
    """Verify tracked stock fixtures, deterministic client rules and declared packages before hashing."""
    require(all(isinstance(name, str) and CLIENT.fullmatch(name) for name in names)
            and len(set(names)) == len(names), "invalid or duplicate stock fixture selection")
    scenes = []
    screens = set()
    lines_by_name = {}
    for name in names:
        path = tracked(root, revision, "tests/client/" + name + ".txt")
        lines = path.read_text(encoding="utf-8-sig").splitlines()
        stock_fixture_inputs(root, revision, path, packages, lines=lines)
        screens.update(port_screen_art.required_screens(lines))
        scenes.append(path)
        lines_by_name[name] = lines
    return scenes, sorted(screens), lines_by_name


LINUX_NATIVE_MIRROR_SHA256 = "755d781765e4b2ac5530494373f619fa64fef7c5e68e40f206dff2b1e8e9dc8e"
LINUX_NATIVE_MIRROR_VARS = ("MMC_CLIENT_LINUX_NATIVES_REPO", "MMC_CLIENT_LINUX_NATIVES_SHA256")


def stock_native_mirror(rig):
    # Opt-in only through an explicit hashed plan. Gradle settings independently
    # verifies all 34 actual local files before registering the 11 exact versions.
    ambient = {name: os.environ[name] for name in LINUX_NATIVE_MIRROR_VARS if name in os.environ}
    if "linux_natives" not in rig:
        require(not ambient, "stock native mirror requires an explicit rig pin")
        return {}
    spec = rig["linux_natives"]
    nb.exact_keys(spec, "path sha256")
    require(isinstance(spec["path"], str) and spec["sha256"] == LINUX_NATIVE_MIRROR_SHA256,
            "unreviewed Linux native mirror pin")
    path = Path(spec["path"])
    require(path.is_absolute() and str(path) == spec["path"] and path.resolve(strict=True) == path
            and safe_path(path, directory=True).is_dir(), "Linux native mirror must be a canonical directory")
    selected = dict(zip(LINUX_NATIVE_MIRROR_VARS, (str(path), spec["sha256"]), strict=True))
    require(all(selected[name] == value for name, value in ambient.items()),
            "ambient Linux native mirror differs from the explicit rig pin")
    return selected


def stock_native_mirror_receipt(log, spec):
    if spec is None:
        return
    marker = ("[stock-runtime] native-mirror-sha256=" + spec["sha256"] + " files=34").encode("ascii")
    with safe_path(log).open("rb") as stream:
        marks = [line.strip() for line in stream if line.strip().startswith(b"[stock-runtime] native-mirror-sha256=")]
    require(marks and all(line == marker for line in marks), "stock launcher did not verify the planned Linux native mirror")


PF_EMI_MIRROR_SHA256 = "5988a0eda799d8eb1f20830c8e941572942ad5af7928ce976ec42c731fe8d0d3"
PF_EMI_MIRROR_VARS = ("MMC_CLIENT_PF_EMI_REPO", "MMC_CLIENT_PF_EMI_SHA256")


def stock_pf_emi_mirror(rig):
    # The actual Companion launcher verifies both exact code files before any
    # cache reuse; Gradle settings independently verifies before resolution.
    ambient = {name: os.environ[name] for name in PF_EMI_MIRROR_VARS if name in os.environ}
    if "pf_emi_mirror" not in rig:
        require(not ambient, "stock PF-EMI mirror requires an explicit rig pin")
        return {}
    spec = rig["pf_emi_mirror"]
    nb.exact_keys(spec, "path sha256")
    require(isinstance(spec["path"], str) and spec["sha256"] == PF_EMI_MIRROR_SHA256,
            "unreviewed PF-EMI mirror pin")
    path = Path(spec["path"])
    require(path.is_absolute() and str(path) == spec["path"] and path.resolve(strict=True) == path
            and safe_path(path, directory=True).is_dir(), "PF-EMI mirror must be a canonical directory")
    selected = dict(zip(PF_EMI_MIRROR_VARS, (str(path), spec["sha256"]), strict=True))
    require(all(selected[name] == value for name, value in ambient.items()),
            "ambient PF-EMI mirror differs from the explicit rig pin")
    return selected


def stock_pf_emi_mirror_receipt(log, spec):
    if spec is None:
        return
    marker = ("[stock-runtime] pf-emi-mirror-sha256=" + spec["sha256"] + " files=2").encode("ascii")
    with safe_path(log).open("rb") as stream:
        marks = [line.strip() for line in stream if line.strip().startswith(b"[stock-runtime] pf-emi-mirror-sha256=")]
    require(marks and all(line == marker for line in marks), "stock launcher did not verify the planned PF-EMI mirror")


ORIGINAL_MINECRAFT_METADATA_SHA256 = "357e97fcea9159ae972397c8dcc6936b54725a203f9058f92cff145f87b4fcf2"
ORIGINAL_MINECRAFT_METADATA_ENV = "MMC_CLIENT_MINECRAFT_METADATA_SHA256"
ORIGINAL_MINECRAFT_METADATA_PATH = "caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"


def stock_original_minecraft_metadata(rig):
    ambient = os.environ.get(ORIGINAL_MINECRAFT_METADATA_ENV)
    if "original_minecraft_metadata_sha256" not in rig:
        require(ambient is None, "original Minecraft metadata requires an explicit reviewed rig pin")
        return {}
    require(rig["original_minecraft_metadata_sha256"] == ORIGINAL_MINECRAFT_METADATA_SHA256
            and ambient in (None, ORIGINAL_MINECRAFT_METADATA_SHA256),
            "changed or ambient original Minecraft metadata pin")
    home = Path(rig["gradle_home"])
    require(home.is_absolute() and home.resolve(strict=True) == home and home.is_dir(),
            "original Minecraft metadata requires the canonical private Gradle home")
    path = home / ORIGINAL_MINECRAFT_METADATA_PATH
    info = path.lstat()
    require(path.resolve(strict=True) == path and stat.S_ISREG(info.st_mode)
            and info.st_nlink == 1 and info.st_size == 47944,
            "missing or changed original Minecraft metadata file")
    nb.verify_file({"path": str(safe_path(path)), "sha256": ORIGINAL_MINECRAFT_METADATA_SHA256})
    return {ORIGINAL_MINECRAFT_METADATA_ENV: ORIGINAL_MINECRAFT_METADATA_SHA256}


def stock_original_minecraft_metadata_receipt(log, pin):
    if pin is None:
        return
    require(pin == ORIGINAL_MINECRAFT_METADATA_SHA256, "unreviewed original Minecraft metadata receipt pin")
    # Separate launcher context and actual Loom configuration markers;
    # a reused warm case must retain the same authenticated origin log.
    prefixes = (b"[stock-runtime] original-minecraft-metadata-context-sha256=",
                b"[stock-runtime] original-minecraft-metadata-sha256=")
    found = {prefix: [] for prefix in prefixes}
    with safe_path(log).open("rb") as stream:
        for line in stream:
            line = line.strip()
            for prefix in prefixes:
                if line.startswith(prefix):
                    found[prefix].append(line)
    require(all(found[prefix] and all(mark == prefix + pin.encode("ascii") for mark in found[prefix])
                for prefix in prefixes), "stock launcher or actual Loom original metadata receipt missing or changed")


def stock_headless_audio(rig):
    name = "MMC_CLIENT_HEADLESS_AUDIO"
    if "headless_audio" not in rig:
        require(name not in os.environ, "stock software audio requires an explicit rig mode")
        return {}
    require(rig["headless_audio"] == "pulse" and os.environ.get(name, "pulse") == "pulse"
            and os.environ.get("MMC_CLIENT_GRADLE_DAEMON") != "1"
            and not any(key in os.environ for key in (
                "PULSE_SERVER", "PULSE_COOKIE", "PULSE_SINK", "PULSE_CLIENTCONFIG",
                "ALSOFT_DRIVERS", "ALSOFT_CONF", "ALSOFT_LOCAL_PATH",
                "PULSE_RUNTIME_PATH", "PULSE_STATE_PATH",
            )), "invalid or ambient override for owned stock Pulse audio")
    return {name: "pulse"}


def stock_syntax(harness, scenes, root):
    """Use the exact pinned executable's parser and fixture resolver, without launching a game."""
    command = [str(harness), "validate-client", *map(str, scenes)]
    result = subprocess.run(command, cwd=root, capture_output=True, text=True, timeout=30)
    require(result.returncode == 0,
            "stock parser preflight failed: " + (result.stderr.strip() or result.stdout.strip()
                                                or f"exit {result.returncode}"))


COMPANION_JAR = "companion/build/libs/moddedmc-companion-0.1.0.jar"


def stock_inputs(row, root, revision, names, *, preflighted=None):
    require(sys.platform.startswith("linux"), "pinned stock cohort supports only the Linux owned supervisor")
    kit = row["kit"]
    nb.exact_keys(kit, "server bot mods_directory packages asset_jars")
    require(isinstance(kit["packages"], dict), "invalid stock package set")
    if preflighted is None:
        scenes, screens, _ = preflight_stock_scenes(names, root, revision, kit["packages"])
    else:
        scenes, screens = preflighted
    server, bot, mods, jars = nb.inputs(kit)
    require(not jars, "stock v1 needs packaged-only art; use the ordinary launcher for other asset modes")
    harness = nb.verify_file(row["harness"], executable=True)
    rig = row["rig"]
    nb.exact_keys(rig, "gradle_home java pwsh companion"
                  + (" linux_natives" if "linux_natives" in rig else "")
                  + (" pf_emi_mirror" if "pf_emi_mirror" in rig else "")
                  + (" original_minecraft_metadata_sha256" if "original_minecraft_metadata_sha256" in rig else "")
                  + (" headless_audio" if "headless_audio" in rig else ""))
    audio = stock_headless_audio(rig)
    mirror = stock_native_mirror(rig)
    pf_emi_mirror = stock_pf_emi_mirror(rig)
    original_metadata = stock_original_minecraft_metadata(rig)

    if original_metadata:
        tracked(root, revision, "companion/build.gradle")
        tracked(root, revision, "client-testkit/build.gradle")
        tracked(root, revision, "scripts/client-companion-artifact.ps1")
    if pf_emi_mirror:
        tracked(root, revision, "companion/settings.gradle")
        tracked(root, revision, "scripts/client-companion-artifact.ps1")
    if mirror:
        tracked(root, revision, "client-testkit/settings.gradle")
        tracked(root, revision, "client-testkit/build.gradle")
    home = Path(rig["gradle_home"])
    require(home.is_absolute() and (home / "caches").is_dir(), "approved offline Gradle cache is missing")
    java = nb.verify_file(rig["java"], executable=True)
    common = Path(nb.git(root, "rev-parse", "--path-format=absolute", "--git-common-dir").decode().strip())
    leaf = "java.exe" if os.name == "nt" else "java"
    require(java == (common.parent / "cache/jdk-25.0.5+8/bin" / leaf).resolve(strict=True),
            "pinned Java is not the offline launcher's actual selected JDK")
    pwsh = nb.verify_file(rig["pwsh"], executable=True)
    port_screen_art.check_screens(screens, (mods / name for name in kit["packages"]))
    stock_syntax(harness, scenes, root)
    verified_path = stock_path(pwsh)
    if audio:
        require(all(shutil.which(tool, path=verified_path) for tool in ("pulseaudio", "pactl")),
                "owned stock Pulse tools must be provisioned")
    tracked(root, revision, "scripts/client.ps1")
    tracked(root, revision, "companion/gradle/wrapper/gradle-wrapper.properties")
    return harness, scenes, server, bot, mods, home, pwsh, verified_path


def prepare_companion(root, revision, rig, inputs):
    """Only a new plan can acquire a new Companion digest."""
    _, _, _, _, _, home, pwsh, verified_path = inputs
    if port_stock_inputs.has_auto_recovery_config():
        port_stock_inputs.auto_recover_from_env(home)
    port_stock_inputs.verify_worker(home)
    script = tracked(root, revision, "scripts/prepare-stock-companion.ps1")
    tracked(root, revision, "scripts/client-companion-artifact.ps1")
    tracked(root, revision, "companion/gradle/wrapper/gradle-wrapper.jar")
    verify_pwsh7(pwsh, rig["pwsh"]["sha256"])
    env = dict(os.environ, MMC_CLIENT_OFFLINE="1", GRADLE_USER_HOME=str(home), PATH=verified_path)
    env.update(stock_pf_emi_mirror(rig))
    env.update(stock_original_minecraft_metadata(rig))
    result = subprocess.run([pwsh, "-NoProfile", "-NonInteractive", "-File", script, "-Java", rig["java"]["path"]],
                            cwd=root, env=env, stdout=subprocess.PIPE)
    digest = result.stdout.strip()
    require(not result.returncode and re.fullmatch(b"[0-9a-f]{64}", digest),
            "Companion preparation failed. Check the offline Gradle and JDK inputs above.")
    clean(root, revision)
    return digest.decode("ascii")


def prep(row, root, revision):
    kind = row["kind"]
    if kind == "native":
        p = pin(row["manifest"])
        manifest = read_json(p, row["manifest"]["sha256"])
        nb.validate(manifest)
        if manifest["version"] == 3:
            require("python" in row, "native v3 manifest requires python runner")
            runner = nb.verify_file({"path": row["python"], "sha256": manifest["python_sha256"]}, executable=True)
        else:
            require("pwsh" in row, "native v1/v2 manifest requires pwsh runner")
            runner = nb.verify_file({"path": row["pwsh"], "sha256": manifest["pwsh_sha256"]}, executable=True)
        require(row["jobs"] <= len(manifest["cases"]), "requested more native slots than cases")
        return manifest, runner
    if kind == "stock":
        names = row["scenarios"] if "scenarios" in row else [row["scenario"]]
        inputs = stock_inputs(row, root, revision, names)
        scenes = inputs[1]
        if len(scenes) > 1:
            for index, scene in enumerate(scenes):
                mode = stock_warm_admission(scene)
                require(mode != "single" and (index == 0 or mode == "reuse"),
                        "stock warm task requires single-boot reusable fixtures or a fresh first case")
        pinned = row["rig"]["companion"]
        try:
            candidate = pin(pinned)
        except (OSError, ValueError) as exc:
            raise ValueError(f"Companion pin changed. Prepare a fresh stock cohort with --build-companion. {exc}") from exc
        require(candidate == (root / COMPANION_JAR).resolve(strict=True),
                "pinned Companion is not the launcher's actual selected artifact")
        return inputs
    tracked(root, revision, "mods/" + row["package"] + "/Cargo.toml")
    return pin(row["release"]) if kind == "modules" else None


def stock_headless_audio_receipt(origin, mode, expected_pid=None):
    if mode is None:
        return
    require(mode == "pulse", "unreviewed software audio mode")
    # The reviewed launcher checks the live, fresh readiness protocol and
    # exact JVM PID before emitting this marker. The testkit removes that
    # transient readiness file on normal exit; do not require it afterwards.
    # Batch callers additionally have the authenticated retained launch PID.
    with safe_path(origin / "launcher.log").open("rb") as stream:
        marks = [line.strip() for line in stream if line.strip().startswith(b"[stock-audio]")]
    match = re.fullmatch(
        rb"\[stock-audio\] backend=pulse sink=mmc_stock stream=[0-9]+ game-pid=([0-9]+) "
        rb"mixer=unmuted-uncorked capture=none", marks[0],
    ) if len(marks) == 1 else None
    require(match is not None and int(match[1]) > 0
                   and (expected_pid is None or (type(expected_pid) is int and int(match[1]) == expected_pid)),
                   "stock launcher did not verify the actual JVM software audio stream")


_STOCK_LIFECYCLE = re.compile(r"^(start|restart|stop)(?:\s+#(?:\s.*)?|\s*)$")


def stock_warm_admission(scene, *, lines=None):
    """Classify only explicit cold/absolute client requirements; the harness still parses actions."""
    lifecycle = []
    fresh = False

    def absolute_tick(value):
        if isinstance(value, dict):
            return "since_tick" in value or any(absolute_tick(child) for child in value.values())
        if isinstance(value, list):
            return any(absolute_tick(child) for child in value)
        return False

    def invalid_constant(value):
        raise ValueError(f"invalid client JSON constant: {value}")

    def finite_float(value):
        result = float(value)
        if not math.isfinite(result):
            invalid_constant(value)
        return result

    def unique_object(pairs):
        result = dict(pairs)
        if len(result) != len(pairs):
            raise ValueError("ambiguous client JSON keys")
        return result

    if lines is None:
        lines = safe_path(scene).read_text(encoding="utf-8-sig").splitlines()
    for raw in lines:
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        verb = line.split(None, 1)[0]
        if verb in {"restart", "crash", "start-crash", "client-config-file"}:
            return "single"
        if verb in {"start", "stop"}:
            match = _STOCK_LIFECYCLE.fullmatch(line)
            if not match:
                return "single"
            lifecycle.append(match[1])
        if verb not in {"client", "client-step"}:
            continue
        try:
            if verb == "client-step":
                pieces = line.split(None, 3)
                if len(pieces) < 3 or not re.fullmatch(r"[0-9]+", pieces[1]) or not 1 <= int(pieces[1]) <= 10000:
                    return "single"
                command = pieces[2]
                payload = pieces[3] if len(pieces) == 4 else ""
            else:
                pieces = line.split(None, 2)
                if len(pieces) < 2:
                    return "single"
                command = pieces[1]
                payload = pieces[2] if len(pieces) == 3 else ""
            if not re.fullmatch(r"[a-z_]+", command) or command in {"hello", "shutdown"}:
                return "single"
            # Disconnect clears held keys and scoped landing/audio observations,
            # not the process-global options or static HUD flag changed here.
            if command in {"bind_key", "set_subtitles", "set_hud_hidden"}:
                return "single"
            # These observers can read a preceding JVM's own log, HUD/chat
            # history or global process metrics. Do not borrow such a launch.
            fresh = fresh or command in {"log_tail", "assert_chat", "read_action_bar", "jvm_stats"}
            if not payload or re.fullmatch(r"#(?:\s.*)?", payload):
                continue
            args, end = json.JSONDecoder(parse_constant=invalid_constant, parse_float=finite_float,
                                         object_pairs_hook=unique_object).raw_decode(payload)
            tail = payload[end:]
            if (not isinstance(args, dict)
                    or tail.strip() and not re.fullmatch(r"\s+#(?:\s.*)?\s*", tail)):
                return "single"
            fresh = fresh or absolute_tick(args)
        except (ValueError, RecursionError):
            return "single"
    if lifecycle != ["start", "stop"]:
        return "single"
    return "fresh" if fresh else "reuse"


def stock_warm_chunks(names, root, revision, batch_size, *, lines_by_name=None):
    """Keep selected order and let cold/unknown cases use their own fresh task."""
    require(all(isinstance(name, str) and CLIENT.fullmatch(name) for name in names)
            and len(set(names)) == len(names), "invalid or duplicate stock fixture selection")
    if batch_size == 1:
        return [[name] for name in names]
    chunks = []
    pending = []
    for name in names:
        if lines_by_name is not None and name in lines_by_name:
            mode = stock_warm_admission(None, lines=lines_by_name[name])
        else:
            scene = tracked(root, revision, "tests/client/" + name + ".txt")
            mode = stock_warm_admission(scene)
        if pending and (mode != "reuse" or len(pending) == batch_size):
            chunks.append(pending)
            pending = []
        if mode == "single":
            chunks.append([name])
        else:
            pending.append(name)
    if pending:
        chunks.append(pending)
    return chunks


def stock_explicit_lifecycle(report, scene):
    """Match every authored boot/stop line to the real complete report."""
    authored = [(n, line.strip(), match[1]) for n, line in enumerate(
        safe_path(scene).read_text(encoding="utf-8-sig").splitlines(), 1)
        if (match := _STOCK_LIFECYCLE.fullmatch(line.strip()))]
    steps = report.get("steps", [])
    actual = [(step.get("line"), step.get("step"), match[1])
              for step in steps if isinstance(step, dict) and isinstance(step.get("step"), str)
              and (match := _STOCK_LIFECYCLE.fullmatch(step["step"])) and step.get("status") == "PASS"]
    require(authored and authored[0][2] == "start" and authored[-1][2] == "stop"
                   and sum(verb == "start" for _, _, verb in authored) == 1
                   and sum(verb == "stop" for _, _, verb in authored) == 1
                   and actual == authored, "stock report did not prove every authored boot/stop")
    return len(authored) - 1


def stock_explicit_companion_receipt(report, run, expected):
    receipt_path = safe_path(run / "client" / "companion-build.json")
    artifacts = {str(p).replace(chr(92), "/") for p in report["artifacts"]}
    require("client/companion-build.json" in artifacts and receipt_path.is_file()
                   and receipt_path.stat().st_size <= 16384, "stock case missing actual Companion receipt")
    receipt = receipt_path.read_bytes()
    require(len(receipt) <= 16384, "oversized Companion receipt")
    proof = json.loads(receipt)
    require(isinstance(proof, dict) and re.fullmatch(r"[a-f0-9]{64}", str(proof.get("jar_sha256", "")))
                   and isinstance(expected, str) and proof["jar_sha256"] == expected,
                   "stock case selected a different Companion")
    return receipt


def stock_warm_origin_receipt(report, run, trial):
    trial_root = trial.resolve(strict=True)
    require(run != trial_root and run.is_relative_to(trial_root),
            "warm batch case outside this fresh run")
    receipt_path = safe_path(run / "client" / "warm-origin.json")
    artifacts = {str(p).replace(chr(92), "/") for p in report.get("artifacts", ())}
    require("client/warm-origin.json" in artifacts and receipt_path.is_file()
            and receipt_path.stat().st_size <= 4096, "warm batch case missing authenticated origin receipt")
    data = read_json(receipt_path)
    require(isinstance(data, dict), "invalid warm batch origin receipt")
    nb.exact_keys(data, "schema origin_launcher_log game_pid reused")
    require(type(data["schema"]) is int and data["schema"] == 2
            and type(data["game_pid"]) is int and data["game_pid"] > 0
            and type(data["reused"]) is bool and isinstance(data["origin_launcher_log"], str),
            "invalid warm batch origin receipt")
    supplied = Path(data["origin_launcher_log"])
    require(supplied.is_absolute(), "warm batch origin launcher log must be absolute")
    origin_log = safe_path(supplied).resolve(strict=True)
    origin = origin_log.parent
    require(origin_log == supplied and origin_log.name == "launcher.log" and origin_log.is_file()
            and origin != trial_root and origin.is_relative_to(trial_root),
            "warm batch origin launcher log outside this fresh run")
    require(data["reused"] == (origin != run), "warm batch origin does not match current launch")
    if data["reused"]:
        require("launcher.log" not in artifacts and not (run / "launcher.log").exists(),
                "reused stock case has contradictory own launcher evidence")
    else:
        require("launcher.log" in artifacts, "fresh stock case missing its own launcher")
    return origin, origin_log, data["game_pid"], data["reused"]


def stock_boots(report, trial, kit, scene, linux_natives=None, headless_audio=None, companion_sha256=None,
                *, batch_origin=None, pf_emi_mirror=None, original_metadata_sha256=None):
    strict = (linux_natives is not None or headless_audio is not None or pf_emi_mirror is not None
              or original_metadata_sha256 is not None)
    # ClientReport::save retains each boot's own raw server console beside the staged package set.
    directory = Path(report["directory"])
    run = (safe_path(directory, directory=True) if strict else directory).resolve(strict=True)
    require(run != trial.resolve(strict=True) and run.is_relative_to(trial.resolve(strict=True)), "client report outside this fresh run")
    require(Path(report["scenario"]).resolve(strict=True) == scene, "stock fixture mismatch")
    artifacts = {str(p).replace(chr(92), "/") for p in report.get("artifacts", ())}
    if batch_origin is not None:
        # stock_batch has already checked the exact preceding authenticated origin.
        origin, origin_log, expected_pid, _ = batch_origin
    elif "launcher.log" in artifacts and safe_path(run / "launcher.log").is_file():
        origin, origin_log, expected_pid = run, run / "launcher.log", None
    else:
        raise ValueError("stock fixture or actual launcher log mismatch")
    stock_native_mirror_receipt(origin_log, linux_natives)
    stock_pf_emi_mirror_receipt(origin_log, pf_emi_mirror)
    stock_original_minecraft_metadata_receipt(origin_log, original_metadata_sha256)
    stock_headless_audio_receipt(origin, headless_audio, expected_pid=expected_pid)
    with safe_path(run / "report.json").open("rb") as f:
        require(json.load(f) == report, "stock stdout does not match the retained harness report")
    if strict:
        stock_explicit_companion_receipt(report, run, companion_sha256)
    server = safe_path(run / "server", directory=True)
    mods = safe_path(server / "mods", directory=True)
    origin = Path(kit["mods_directory"]).resolve(strict=True)
    staged = {}
    for p in mods.iterdir():
        if p.name.endswith(".mmc"):
            require(p.name in kit["packages"] and (not p.is_symlink() or p.resolve() == (origin / p.name).resolve()),
                    "redirected staged stock package")
            staged[p.name] = nb.sha(p)
    require(staged == kit["packages"], "retained stock server did not stage the planned package bytes")
    logs = {p.name for p in server.iterdir() if re.fullmatch(r"console(?:-[1-9][0-9]*)?\.log", p.name)}
    reported = {Path(p).name for p in report.get("artifacts", ())
                if re.fullmatch(r"server/console(?:-[1-9][0-9]*)?\.log", str(p).replace(chr(92), "/"))}
    boots = stock_explicit_lifecycle(report, scene) if strict else len(logs)
    require(logs == reported == {"console.log", *(f"console-{i}.log" for i in range(1, boots))},
            "incomplete retained per-boot console reports")
    expected = sorted(kit["packages"])
    for name in (sorted(logs) if strict else logs):
        files, totals, ready, saved = [], [], False, False
        with safe_path(server / name).open(encoding="utf-8-sig", errors="replace") as f:
            for line in f:
                require(not re.search(r"moddedmc: \S+(: registration failed| failed to register)", line),
                        "stock: late mod registration failure")
                if strict:
                    require(not any(error in line for error in ("Failed to save", "Failed to flush",
                                "Failed to write chunk", "Failed to write region", "Failed flushing chunk data",
                                "Failed flushing entity data", "Failed flushing due regions",
                                "Failed writing region file")), "stock: save/flush failure")
                if "Started server; took" in line:
                    ready = True
                if ready:
                    if strict and line.rstrip().endswith("Completed save!"):
                        saved = True
                    continue
                hit = re.search(r"\bINFO\s+moddedmc: loaded \S+ \S+ from (.+?)\s*$", line)
                if hit:
                    files.append(hit[1].replace(chr(92), "/").rsplit("/", 1)[-1])
                total = re.search(r"\bINFO\s+moddedmc: loaded (\d+) mods in ", line)
                if total:
                    totals.append(int(total[1]))
        require(ready and sorted(files) == expected and totals == [len(expected)], "stock boot kit mismatch: " + name)
        if strict:
            require(saved, "stock normal save completion missing: " + name)
    return boots


def stock_batch(raw, code, scenes, trial, kit, rig=None):
    """Verify aggregate and per-case launcher or authenticated warm-origin evidence."""
    require(isinstance(raw, list) and len(raw) == len(scenes),
            "stock batch stdout did not return one report per scenario")
    rig = rig or {}
    reports = []
    active_origin = None
    seen_runs = set()
    for item, scene in zip(raw, scenes, strict=True):
        require(isinstance(item, dict), "invalid client report")
        data = outcome(item, code, trial)
        if data["status"] == "passed":
            run = safe_path(Path(item["directory"]), directory=True).resolve(strict=True)
            require(run not in seen_runs, "duplicate stock case run")
            seen_runs.add(run)
            artifacts = {str(p).replace(chr(92), "/") for p in item.get("artifacts", ())}
            origin = None
            configured = any(line.strip().split()[:1] == ["client-config-file"]
                             for line in safe_path(scene).read_text(encoding="utf-8-sig").splitlines())
            mode = stock_warm_admission(scene)
            if "client/warm-origin.json" in artifacts:
                origin = stock_warm_origin_receipt(item, run, trial)
                if origin[3]:
                    require(active_origin == origin[:3],
                            "warm batch origin is not the current preceding authenticated launch")
                    require(not configured, "fixture requires its own configured client launch")
                    require(mode == "reuse",
                            "fixture requires a fresh client launch, not borrowed warm origin")
            # Older ordinary batches may prove independent fresh launches, never
            # reuse without both the originating and the current typed receipt.
            data["verified_package_boots"] = stock_boots(
                item, trial, kit, scene,
                rig.get("linux_natives"),
                rig.get("headless_audio"),
                rig.get("companion", {}).get("sha256"),
                batch_origin=origin,
                pf_emi_mirror=rig.get("pf_emi_mirror"),
                original_metadata_sha256=rig.get("original_minecraft_metadata_sha256"),
            )
            active_origin = origin[:3] if origin is not None and not configured and mode != "single" else None
            if "linux_natives" in rig:
                data["verified_linux_native_mirror"] = rig["linux_natives"]["sha256"]
            if "pf_emi_mirror" in rig:
                data["verified_pf_emi_mirror"] = rig["pf_emi_mirror"]["sha256"]
            if "original_minecraft_metadata_sha256" in rig:
                data["verified_original_minecraft_metadata"] = rig["original_minecraft_metadata_sha256"]
            if "headless_audio" in rig:
                data["verified_headless_audio"] = rig["headless_audio"]
            launcher = Path(item["directory"]) / "launcher.log"
            if launcher.is_file():
                data["launcher"] = str(launcher)
            else:
                data["warm_origin"] = str(Path(item["directory"]) / "client" / "warm-origin.json")
        reports.append(data)
    return reports



def prune_stock_trial(trial, *, keep=False):
    """Remove disposable runtime payloads after receipt verification."""
    from port_prune import prune_payloads
    return 0 if keep else prune_payloads(trial)[0]


def native_failures(folder, cases, *, running=False):
    """Read every unresolved case from this launch, in reviewed order."""
    for case in cases:
        name = case["name"]
        path = safe_path(folder / (name + ".result.json"))
        if not path.is_file():
            if not running:
                yield dict(case=name, status="unconfirmed", reason="missing case receipt")
            continue
        detail = read_json(path)
        if detail["status"] == "passed":
            continue
        if first := detail.get("first"):
            first["step"] = first["step"].removeprefix("> ")
            first["reason"] = first.pop("error")
            yield dict(case=name, **first)
        else:
            yield dict(case=name, **detail)


def record_failures(result, failures):
    if failures:
        result.update(first=failures[0], unresolved=[f["case"] for f in failures],
                      other_failures=failures[1:8])


def claimed_native(log, receipt):
    with log.open(encoding="utf-8", errors="replace") as stream:
        return stream.readline(4096).strip() == f"Batch: {receipt.parent}"


def execute(row, admitted, out, root, revision, stock_slots=1, *, automatic=False):
    kind = row["kind"]
    privacy_gate()
    log, err = out / "stdout.log", out / "stderr.log"
    env = os.environ.copy()
    clean(root, revision)
    if kind == "native":
        m, runner = admitted
        # Use frozen plan bytes, not a mutable manifest path after admission.
        frozen = out / "native.json"
        nb.put(frozen, m)
        runner_flag = "--python" if m["version"] == 3 else "--pwsh"
        cmd = [sys.executable, "-B", str(root / "scripts/native_batch.py"), str(frozen),
               runner_flag, str(runner), "--jobs", str(row["jobs"])]
        if automatic:
            cmd.append("--share-jobs")
        if row.get("keep", False):
            cmd.append("--keep")
    else:
        checked = prep(row, root, revision)
        if kind == "stock":
            harness, scenes, server, bot, mods, home, pwsh, verified_path = checked
            # A reviewed plan can outlive its VM or use a prebuilt Companion.
            if port_stock_inputs.has_auto_recovery_config():
                port_stock_inputs.auto_recover_from_env(home)
            port_stock_inputs.verify_worker(home)
            fixture_digests = {name: nb.sha(path) for name, path in zip(
                row.get("scenarios") or [row["scenario"]], scenes, strict=True)}
            verify_pwsh7(pwsh, row["rig"]["pwsh"]["sha256"])
            # client.ps1 admits only cache/ children. Harness owns Xvfb and its authenticated display.
            cache = safe_path(root / "cache", directory=True)
            trial = cache / "importer-cohorts" / out.parent.name / row["id"]
            safe_path(trial, directory=True)
            trial.mkdir(parents=True, exist_ok=False)
            if "scenarios" in row:
                cmd = client_batch_command(harness, scenes, server, bot, mods, row["port"], trial)
            else:
                cmd = client_command(harness, scenes[0], server, bot, mods, row["port"], trial)
            env.update(MODDEDMC_PACKAGED_ASSETS_ONLY="1", MODDEDMC_ASSET_JARS=os.pathsep, MMC_CLIENT_OFFLINE="1",
                       GRADLE_USER_HOME=str(home), MMC_CLIENT_WAIT="block",
                       MMC_CLIENT_EXPECT_COMPANION_SHA256=row["rig"]["companion"]["sha256"],
                       MODDEDMC_TESTKIT_RIGS="1" if row["rigs"] else "0",
                       PATH=verified_path)
            env.update(stock_native_mirror(row["rig"]))
            env.update(stock_pf_emi_mirror(row["rig"]))
            env.update(stock_original_minecraft_metadata(row["rig"]))
            env.update(stock_headless_audio(row["rig"]))
            if stock_slots > 1:
                env["MMC_CLIENT_SLOTS"] = str(stock_slots)
        elif kind == "modules":
            release = checked
            cmd = [sys.executable, "-B", str(root / "scripts/port_batch.py"), str(release), "--port-dir",
                   "mods/" + row["package"], "--modules", "--json"]
        else:
            engine_pin(root, revision)
            manifest = root / "mods" / row["package"] / "Cargo.toml"
            with manifest.open("rb") as stream:
                member = tomllib.load(stream)["package"]["name"]
            cmd = ["cargo", "check", "--offline", "--locked", "-p", member]
    with log.open("xb") as stdout, err.open("xb") as stderr:
        with subprocess.Popen(cmd, cwd=root, env=env, stdout=stdout, stderr=stderr, start_new_session=(os.name == "posix")) as proc:
            nb.put(out / "process.json", {"pid": proc.pid, "start": time.time()})
            code = proc.wait()
    result = {"ok": code == 0, "exit": code, "stdout": log.name, "stderr": err.name}
    if kind == "native":
        # Never trust a green launcher exit without the existing runner's integrity checks.
        receipt = root / "run/native-batches" / digest_obj(m) / "result.json"
        if code == 0:
            data = read_json(receipt)
            result["peak_jobs"] = data.get("peak_jobs")
            require(data.get("status") == "passed" and data.get("passed") == len(m["cases"])
                    and not data.get("interrupted"), "incomplete native batch")
        else:
            # A duplicate launch exits before claiming a directory. Do not
            # attribute a previous attempt's receipts to that failure.
            if claimed_native(log, receipt) and receipt.is_file():
                data = read_json(receipt)
                result["peak_jobs"] = data.get("peak_jobs")
                result["reason"] = data.get("reason", "native batch failed")
                if data.get("status") != "not_started":
                    record_failures(result, list(native_failures(receipt.parent, m["cases"])))
            else:
                result["reason"] = "no new native receipt, inspect stderr and any earlier claim"
        result["receipt"] = str(receipt)
    else:
        clean(root, revision)
        if kind == "stock":
            prep(row, root, revision)  # Re-pin actual binaries, assets, package set and fixture.
            result["fixture_sha256"] = fixture_digests
            try:
                raw = harness_report(log, err, code)
            except ValueError as error:
                result.update(ok=False, reason=str(error))
            else:
                if "scenarios" in row:
                    reports = stock_batch(raw, code, scenes, trial, row["kit"], row["rig"])
                    result.update(ok=code == 0 and all(r["status"] == "passed" for r in reports), reports=reports)
                    failures = [dict(case=name, **report["first"])
                                for name, report in zip(row["scenarios"], reports, strict=True) if "first" in report]
                    # An aggregate exit invalidates every case. Show the actual failing step first.
                    failures.sort(key=lambda f: f["step"] == "client launch")
                    record_failures(result, failures)
                else:
                    data = outcome(raw, code, trial)
                    if data["status"] == "passed":
                        data["verified_package_boots"] = stock_boots(raw, trial, row["kit"], scenes[0],
                                                                     row["rig"].get("linux_natives"),
                                                                     row["rig"].get("headless_audio"),
                                                                     row["rig"]["companion"]["sha256"],
                                                                     pf_emi_mirror=row["rig"].get("pf_emi_mirror"),
                                                                     original_metadata_sha256=row["rig"].get("original_minecraft_metadata_sha256"))
                        if "linux_natives" in row["rig"]:
                            data["verified_linux_native_mirror"] = row["rig"]["linux_natives"]["sha256"]
                        if "pf_emi_mirror" in row["rig"]:
                            data["verified_pf_emi_mirror"] = row["rig"]["pf_emi_mirror"]["sha256"]
                        if "original_minecraft_metadata_sha256" in row["rig"]:
                            data["verified_original_minecraft_metadata"] = row["rig"]["original_minecraft_metadata_sha256"]
                        if "headless_audio" in row["rig"]:
                            data["verified_headless_audio"] = row["rig"]["headless_audio"]
                    result.update(ok=data["status"] == "passed", report=data)
            finally:
                reclaimed = prune_stock_trial(trial, keep=bool(row.get("keep", False)))
                if reclaimed:
                    result["pruned_bytes"] = reclaimed
        elif kind == "modules":
            pin(row["release"])
            if code == 0:
                rows = json.loads(log.read_bytes())
                require(isinstance(rows, list) and len(rows) == 1 and rows[0].get("changes") == []
                        and rows[0].get("sha256") == row["release"]["sha256"]
                        and (root / rows[0]["port"]).resolve() == root / "mods" / row["package"]
                        and bool(rows[0].get("modules")), "module check did not verify the named owned outputs")
                result["verified_modules"] = rows[0]["modules"]
        else:
            engine_pin(root, revision)
    return result


def status(plan, root):
    """Read only this plan's state. A missing terminal result never authorizes replay."""
    tasks, _ = precheck(plan, "auto")
    digest = digest_obj(plan)
    out = safe_path(root / "run/importer-cohorts" / digest, directory=True)
    if not out.is_dir():
        parent = out.parent
        latest = None
        if parent.is_dir():
            claims = [d for d in parent.iterdir() if d.is_dir() and len(d.name) == 64]
            if claims:
                latest = max(claims, key=lambda d: d.stat().st_mtime).name
        if latest:
            require(False, f"no claim for this exact plan ({digest[:12]}); pass the original claimed plan (latest existing claim: {latest[:12]})")
        require(False, f"no claim for this exact plan ({digest[:12]}); submit the reviewed plan before polling --status")
    now = time.time()
    rows = {}
    for name, task in tasks.items():
        path = safe_path(out / name / "state.json")
        state = read_json(path) if path.exists() else {}
        row = dict(status=state.get("status", "pending"), kind=task["kind"])
        if row["status"] == "pending":
            row["after"] = task["after"]
        if "eligible" in state:
            row["queue_s"] = round(state.get("dispatched", now if row["status"] == "eligible" else state["at"])
                                   - state["eligible"], 2)
        if "dispatched" in state:
            end = now if row["status"] == "running" else state["at"]
            row["run_s"] = round(end - state["dispatched"], 2)
            process = safe_path(path.with_name("process.json"))
            if process.is_file():
                child = read_json(process)
                row["pid"] = child["pid"]
                row["setup_s"] = round(child["start"] - state["dispatched"], 2)
                if row["status"] == "running" and task["kind"] == "native":
                    manifest = read_json(safe_path(path.with_name("native.json")))
                    nb.validate(manifest)
                    receipt = root / "run/native-batches" / digest_obj(manifest) / "result.json"
                    if claimed_native(safe_path(path.with_name("stdout.log")), receipt):
                        # Work on observed failures while other servers finish. No interim passes.
                        record_failures(row, list(native_failures(receipt.parent, manifest["cases"], running=True)))
        for field in ("first", "other_failures", "unresolved", "reason", "jobs", "peak_jobs", "exit", "receipt",
                      "fixture_sha256"):
            if field in state:
                row[field] = state[field]
        reports = state.get("reports", [state.get("report", {})])
        for report in reports:
            if "first" in report and "first" not in row:
                row["first"] = report["first"]
                break
        rows[name] = row
    terminal = safe_path(out / "result.json")
    return dict(directory=str(out), status=read_json(terminal)["status"] if terminal.exists() else "unconfirmed",
                tasks=rows)


def dispatch(plan, width, root, overlap_light, stock_slots=1):
    privacy_gate()
    tasks, ports = precheck(plan, width)
    automatic = width == "auto"
    if automatic:
        capacity = port_capacity.snapshot(root)
        width = port_capacity.width("native", capacity)
        if limit := os.environ.get("MMC_QUEUE_NATIVE_WIDTH"):
            width = max(1, min(width, int(limit)))
        print(f"Native capacity: {width} ({capacity})", flush=True)
    out = root / "run/importer-cohorts" / digest_obj(plan)
    require(not (root / "run").is_symlink() and not out.parent.is_symlink(), "redirected cohort root")
    out.parent.mkdir(parents=True, exist_ok=True)
    try:
        out.mkdir()
    except FileExistsError as exc:
        raise FileExistsError(f"cohort already claimed at {out}. Use --status to inspect the existing run") from exc
    print(f"Cohort: {out}", flush=True)
    nb.put(out / "plan.json", plan)
    admitted, states, initial, operations = {}, {}, {}, set()
    def update(n, event):
        record = states.setdefault(n, {})
        if event["status"] == "eligible":
            record["eligible"] = event["at"]
        if event["status"] == "running":
            record["dispatched"] = event["at"]
        record.update(event)
        nb.put(out / n / "state.json", record)
        port_audit.task(out.name, plan["revision"], tasks[n], record)
        detail = event.get("first") or event.get("reason") or event.get("report", {}).get("first")
        if not detail:
            detail = next((r["first"] for r in event.get("reports", []) if "first" in r), None)
        if event.get("unresolved"):
            for failure in [detail, *event["other_failures"]]:
                print(f"{n}: {event['status']} {failure}", flush=True)
            print(f"{n}: unresolved {event['unresolved']}", flush=True)
        else:
            print(f"{n}: {event['status']}" + (f" {str(detail)[:1000]}" if detail else ""), flush=True)
    # One admission of each independent input. Bad inputs block their own dependents, not the room.
    for n, row in tasks.items():
        (out / n).mkdir()
        try:
            # Inspect small Native plan identity/ports now. Heavy file checks run on admission, not as a serial sweep of all future stock kits.
            if row["kind"] == "native":
                admitted[n] = prep(row, root, plan["revision"])
            else:
                admitted[n] = None
            if row["kind"] == "native":
                candidate = ports.copy()
                for case in admitted[n][0]["cases"]:
                    reserve(candidate, case["port"])
            if row["kind"] == "native":
                manifest = admitted[n][0]
                runner_digest = manifest["python_sha256"] if manifest["version"] == 3 else manifest["pwsh_sha256"]
                ids = [digest_obj(["native", manifest["revision"], manifest.get("profile", "v1"),
                       runner_digest, manifest["server"]["sha256"], manifest["bot"]["sha256"],
                       manifest["packages"], [j["sha256"] for j in manifest["asset_jars"]], c["name"], c["seed"]])
                       for c in manifest["cases"]]
            elif row["kind"] == "stock":
                kit, rig = row["kit"], row["rig"]
                scene_names = row["scenarios"] if "scenarios" in row else [row["scenario"]]
                ids = [digest_obj(["stock", plan["revision"], s, kit["packages"], row["rigs"],
                       row["harness"]["sha256"], kit["server"]["sha256"], kit["bot"]["sha256"],
                       rig["java"]["sha256"], rig["pwsh"]["sha256"], rig["companion"]["sha256"]] +
                       ([rig["original_minecraft_metadata_sha256"]] if "original_minecraft_metadata_sha256" in rig else []))
                       for s in scene_names]
            else:
                ids = [digest_obj([row["kind"], row["package"], row.get("release", {}).get("sha256")])]
            require(not operations.intersection(ids), "duplicate semantic case on the same inputs")
            operations.update(ids)
            if row["kind"] == "native":
                ports = candidate
        except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError) as e:
            initial[n] = "blocked"
            update(n, {"status": "blocked", "at": time.time(), "reason": str(e)[:1000]})
    def work(row):
        node = out / row["id"]
        try:
            if automatic and row["kind"] == "native":
                result = execute(row, admitted[row["id"]], node, root, plan["revision"], automatic=True)
                return dict(result, jobs=row["jobs"])
            return execute(row, admitted[row["id"]], node, root, plan["revision"], stock_slots=stock_slots)
        except (OSError, ValueError, TypeError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
            return {"ok": False, "no_process": not (node / "process.json").is_file(), "reason": str(error)[:1000]}
    import signal
    stop = []
    old = {s: signal.signal(s, lambda *_: stop.append(True)) for s in (signal.SIGTERM, signal.SIGINT)}
    try:
        # Validate requested counts against frozen manifests before adapting
        # dispatch. Plan identity and case sets never change.
        if automatic:
            tasks = {n: dict(t, jobs=min(t["jobs"], width)) if t["kind"] == "native" else t
                     for n, t in tasks.items()}
        ok = drain(tasks, width, work, update, initial, lambda: bool(stop), overlap_light, stock_slots=stock_slots)
        nb.put(out / "result.json", {"status": "passed" if ok and not stop else "not_passed", "tasks": states})
        return int(not ok or bool(stop))
    finally:
        for sig, handler in old.items():
            signal.signal(sig, handler)


def mechanic_selection(root, revision, choice, kind):
    """Select only explicit, tracked links from a stable checklist entry."""
    import port_context
    mod, key = choice
    require(key.startswith("@"), "use the quoted @key from mmc_port.py next or checks")
    require(root == port_context.ROOT, "mechanic selection requires the current checkout")
    tracked(root, revision, "docs/MECHANICS.md", selection_text=True)
    heading, port, _ = port_context.port_info(mod)
    if (port / "hook-checks.json").exists():
        tracked(root, revision, (port / "hook-checks.json").relative_to(root).as_posix(), selection_text=True)
    row, links = port_context.mechanic_links(heading, port, key)
    names = [name for group, name in links if group == kind]
    require(names, f"no linked {kind} for {key}. Inspect mmc_port.py checks and select explicit fixtures")
    return names, dict(port=port.name, key=key, line=row["line"])


def prepare_native(argv):
    """Draft one reviewable cohort from an explicit kit, using only tracked fixture bytes."""
    parser = argparse.ArgumentParser(description=prepare_native.__doc__)
    parser.add_argument("output", type=Path, help="new directory for native.json and cohort.json")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--scenario", action="append", default=[], help="trusted fixture name, repeat for a batch")
    source.add_argument("--mechanic", nargs=2, metavar=("MOD", "@KEY"), help="all Native links for one checklist row")
    source.add_argument("--jar", help="verified release for selection via local hook bindings")
    parser.add_argument("--port-dir", help="reviewed Rust port for --jar")
    parser.add_argument("--against", help="previous JAR for an update")
    parser.add_argument("--select", action="append", default=[], help="handler or mechanic selector for --jar")
    parser.add_argument("--port-number", type=int, default=None, help="first reserved server/pack port pair (auto-selected if omitted)")
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--bot", required=True, type=Path)
    parser.add_argument("--mods-directory", required=True, type=Path, help="exact immutable .mmc kit")
    parser.add_argument("--asset-jar", action="append", type=Path, default=[])
    parser.add_argument("--pwsh", type=Path, help="use the PowerShell v2 profile instead of Python v3")
    parser.add_argument("--run", action="store_true", help="immediately execute the prepared cohort after hashing")
    parser.add_argument("--native-slots", type=port_capacity.jobs, default="auto",
                        help="Native width or auto when --run is set")
    args = parser.parse_args(argv)
    if bool(args.jar) != bool(args.port_dir) or (not args.jar and (args.against or args.select)):
        parser.error("use --jar with --port-dir for --against or --select")

    def file_pin(path, *, executable=False):
        path = path.resolve(strict=True)
        require(path.is_file() and (not executable or os.access(path, os.X_OK)), f"not a usable file: {path}")
        return dict(path=str(path), sha256=nb.sha(path))

    try:
        privacy_gate()
        root = nb.ROOT
        revision = nb.git(root, "rev-parse", "HEAD").decode().strip()
        clean(root, revision)
        selection = {}
        if args.mechanic:
            args.scenario, selection["mechanic"] = mechanic_selection(root, revision, args.mechanic, "scenarios")
        if args.jar:
            entry = dict(port=args.port_dir, jar=args.jar)
            if args.against:
                entry["against"] = args.against
            args.with_package = []
            report = port_checks.select([entry], args)
            release, = report["releases"]
            selection = dict(jar_sha256=release["sha256"], client=report["client"], unlinked=release["unlinked"])
            args.scenario = [case["scenario"] for case in report["cases"]]
            if not args.scenario:
                print(json.dumps(dict(selection, cases=[], reason="no linked server scenarios")))
                return 1
        out = safe_path(args.output.absolute(), directory=True)
        require(not out.exists(), "choose a new output directory")
        if out.is_relative_to(root):
            ignored = subprocess.run(["git", "-C", str(root), "check-ignore", "-q", "--", str(out / "cohort.json")])
            require(ignored.returncode == 0, "use an ignored output under cache/ or a directory outside the checkout")
        mods = args.mods_directory.resolve(strict=True)
        files = sorted(p for p in mods.iterdir() if p.suffix.lower() == ".mmc")
        require(files and all(nb.MOD.fullmatch(p.name) and p.is_file() for p in files), "invalid or empty kit")
        base_port = args.port_number if args.port_number is not None else pick_free_port_base(len(args.scenario))
        cases = [dict(name=name, port=base_port + 2 * i, seed=nb.DEFAULT_SEED)
                 for i, name in enumerate(args.scenario)]
        interpreter = (args.pwsh or Path(sys.executable)).resolve(strict=True)
        kind, runner = ("pwsh", nb.RUNNER) if args.pwsh else ("python", nb.FAST_RUNNER)
        assets = [file_pin(p) for p in args.asset_jar]
        paths = [pin["path"] for pin in assets]
        require(len(paths) == len(set(paths)) and all(os.pathsep not in p for p in paths), "invalid asset path list")
        manifest = dict(version=2 if args.pwsh else 3, profile="importer", revision=revision, cases=cases,
                        server=file_pin(args.server, executable=True), bot=file_pin(args.bot, executable=True),
                        mods_directory=str(mods), packages={p.name: nb.sha(p) for p in files}, asset_jars=assets,
                        **{kind + "_sha256": file_pin(interpreter, executable=True)["sha256"]})
        nb.validate(manifest)
        nb.freeze(root, revision, None, cases, manifest["packages"], "importer", runner)
        nb.validate(manifest)
        if not args.pwsh:
            from fast_scenario import validate_scenarios
            validate_scenarios(root / "tests/scenarios" / (case["name"] + ".txt") for case in cases)
        existing = root / "run/native-batches" / digest_obj(manifest)
        if existing.exists():
            prior = "in_progress"
            res_path = existing / "result.json"
            if res_path.is_file():
                try:
                    prior = json.loads(res_path.read_bytes()).get("status", "unknown")
                except (OSError, ValueError):
                    prior = "unreadable"
            raise ValueError(f"batch already claimed ({prior}), inspect {existing}")
        out.mkdir(parents=True, exist_ok=False)
        nb.put(out / "native.json", manifest)
        task = dict(id="native", kind="native", after=[], jobs=len(cases),
                    manifest=file_pin(out / "native.json"), **{kind: str(interpreter)})
        plan = dict(version=1, revision=revision, tasks=[task])
        plan_path = out / "cohort.json"
        nb.put(plan_path, plan)
        plan_sha = nb.sha(plan_path)
        summary = dict(selection, plan=str(plan_path), sha256=plan_sha,
                       revision=revision, cases=cases, packages=sorted(manifest["packages"]))
        if args.run:
            verified = read_json(plan_path, plan_sha)
            rc = dispatch(verified, args.native_slots, root, False)
            summary["exit"] = rc
            summary["result"] = status(verified, root)
            print(json.dumps(summary))
            return rc
        print(json.dumps(summary))
        return 0
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile, subprocess.SubprocessError) as error:
        port_audit.emit("rejected", group=port_audit.failure_group(error, "blocked"))
        parser.exit(1, f"prepare-native: {error}\n")


def prepare_stock(argv):
    """Draft one reviewable stock-client cohort from explicit kit and rig pins."""
    parser = argparse.ArgumentParser(description=prepare_stock.__doc__)
    parser.add_argument("output", type=Path, help="new directory for cohort.json")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--mechanic", nargs=2, metavar=("MOD", "@KEY"), help="all stock links for one checklist row")
    source.add_argument("--scenario", action="append",
                        help="trusted client fixture name relative to tests/client without .txt, repeat for a batch")
    parser.add_argument("--port-number", type=int, default=None,
                        help="first reserved server/pack port pair (auto-selected if omitted)")
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--bot", required=True, type=Path)
    parser.add_argument("--mods-directory", required=True, type=Path, help="exact immutable .mmc kit")
    parser.add_argument("--harness", required=True, type=Path, help="moddedmc-harness executable")
    parser.add_argument("--gradle-home", required=True, type=Path, help="approved offline Gradle home")
    parser.add_argument("--java", required=True, type=Path, help="pinned offline launcher JDK binary")
    parser.add_argument("--pwsh", required=True, type=Path, help="approved PowerShell 7 binary")
    parser.add_argument("--companion", type=Path, help="local Companion jar (defaults to the launcher path)")
    parser.add_argument("--build-companion", action="store_true",
                        help="verify or build Companion offline before pinning the draft (automatic with --run)")
    parser.add_argument("--rigs", action="store_true", help="enable MODDEDMC_TESTKIT_RIGS=1")
    parser.add_argument("--keep", action="store_true",
                        help="retain trial runtime payloads after Stock receipt verification for evidence readback")
    parser.add_argument("--linux-natives", type=Path, default=None, help="optional approved Linux native mirror directory")
    parser.add_argument("--pf-emi-mirror", type=Path, default=None, help="optional exact approved PF-EMI compile mirror directory")
    parser.add_argument("--original-minecraft-metadata", action="store_true",
                        help="explicit original approved 26.4.1 metadata SHA-256 in the private Gradle home")
    parser.add_argument("--headless-audio", choices=("pulse",), default=None,
                        help="optional explicit Linux headless software audio mode")
    parser.add_argument("--asset-jar", action="append", type=Path, default=[])
    parser.add_argument("--batch-size", type=int, default=6,
                        help="max scenarios per warm client-batch task (default: 6; cold cases are fresh; pass 1 for all fresh)")
    parser.add_argument("--run", action="store_true", help="immediately execute the prepared stock cohort after hashing")
    parser.add_argument("--stock-slots", type=port_capacity.jobs, default="auto",
                        help="concurrent stock-client Xvfb slots (1..=16 or auto) when --run is set")
    args = parser.parse_args(argv)

    def file_pin(path, *, executable=False):
        path = path.resolve(strict=True)
        require(path.is_file() and (not executable or os.access(path, os.X_OK)), f"not a usable file: {path}")
        return dict(path=str(path), sha256=nb.sha(path))

    try:
        privacy_gate()
        root = nb.ROOT
        revision = nb.git(root, "rev-parse", "HEAD").decode().strip()
        clean(root, revision)
        selection = {}
        if args.mechanic:
            args.scenario, selection["mechanic"] = mechanic_selection(root, revision, args.mechanic, "client")
        out = safe_path(args.output.absolute(), directory=True)
        require(not out.exists(), "choose a new output directory")
        if out.is_relative_to(root):
            ignored = subprocess.run(["git", "-C", str(root), "check-ignore", "-q", "--", str(out / "cohort.json")])
            require(ignored.returncode == 0, "use an ignored output under cache/ or a directory outside the checkout")
        mods = args.mods_directory.resolve(strict=True)
        files = sorted(p for p in mods.iterdir() if p.suffix.lower() == ".mmc")
        require(files and all(nb.MOD.fullmatch(p.name) and p.is_file() for p in files), "invalid or empty kit")
        require(args.batch_size >= 1, "batch-size must be >= 1")
        # Preflight tracked fixtures, deterministic client rules, declared kits
        # and packaged screen art before hashing binaries or building Companion.
        scenes, screens, lines_by_name = preflight_stock_scenes(
            args.scenario, root, revision, [p.name for p in files])
        port_screen_art.check_screens(screens, files)
        chunks = stock_warm_chunks(args.scenario, root, revision, args.batch_size, lines_by_name=lines_by_name)
        assets = [file_pin(p) for p in args.asset_jar]
        paths = [pin["path"] for pin in assets]
        require(len(paths) == len(set(paths)) and all(os.pathsep not in p for p in paths), "invalid asset path list")
        kit = dict(server=file_pin(args.server, executable=True),
                   bot=file_pin(args.bot, executable=True),
                   mods_directory=str(mods),
                   packages={p.name: nb.sha(p) for p in files},
                   asset_jars=assets)
        companion = safe_path(root / COMPANION_JAR)
        require(args.companion is None or args.companion.resolve() == companion,
                "pinned Companion is not the launcher's actual selected artifact")
        rig = dict(gradle_home=str(args.gradle_home.resolve(strict=True)),
                   java=file_pin(args.java, executable=True),
                   pwsh=file_pin(args.pwsh, executable=True),
                   companion=None)
        if args.linux_natives is not None:
            # This is the existing pinned directory manifest, not a ZIP or a
            # digest of a directory listing. prep() checks the same canonical
            # path/pin as execution; Gradle verifies all 34 files at launch.
            rig["linux_natives"] = dict(path=str(args.linux_natives.absolute()),
                                        sha256=LINUX_NATIVE_MIRROR_SHA256)
        if args.pf_emi_mirror is not None:
            rig["pf_emi_mirror"] = dict(path=str(args.pf_emi_mirror.absolute()), sha256=PF_EMI_MIRROR_SHA256)
        if args.original_minecraft_metadata:
            rig["original_minecraft_metadata_sha256"] = ORIGINAL_MINECRAFT_METADATA_SHA256
        if args.headless_audio is not None:
            rig["headless_audio"] = args.headless_audio
        harness = file_pin(args.harness, executable=True)
        base_port = args.port_number if args.port_number is not None else pick_free_port_base(len(args.scenario))
        tasks = []
        used_ids = set()
        consumed = 0
        for i, batch in enumerate(chunks):
            first = batch[0]
            slug = re.sub(r"[^a-zA-Z0-9._-]+", "-", first).strip("-")[:52] or f"case-{i + 1}"
            tid = f"stock-{slug}" if len(batch) == 1 else f"stock-batch-{i + 1}-{slug[:40]}"
            if tid in used_ids:
                tid = f"stock-{i + 1}-{slug[:46]}"
            used_ids.add(tid)
            scene_kv = dict(scenario=first) if len(batch) == 1 else dict(scenarios=batch)
            tasks.append(dict(id=tid, kind="stock", after=[], **scene_kv,
                              port=base_port + 2 * consumed, kit=kit, harness=harness,
                              rigs=bool(args.rigs), rig=rig))
            if args.keep:
                tasks[-1]["keep"] = True
            consumed += len(batch)
        plan = dict(version=1, revision=revision, tasks=tasks)
        precheck(plan, 1)
        # Every draft task shares this exact kit and rig. Check all scenes in
        # one pass instead of hashing the whole kit once per cold client.
        inputs = stock_inputs(tasks[0], root, revision, args.scenario, preflighted=(scenes, screens))
        if args.run or args.build_companion:
            digest = prepare_companion(root, revision, rig, inputs)
            rig["companion"] = dict(path=str(companion), sha256=digest)
            pin(rig["companion"])
        else:
            require(companion.is_file(), "missing Companion jar. Use --build-companion to prepare it offline.")
            rig["companion"] = file_pin(companion)
        out.mkdir(parents=True, exist_ok=False)
        plan_path = out / "cohort.json"
        nb.put(plan_path, plan)
        plan_sha = nb.sha(plan_path)
        auto_slots = min(16, max(1, port_capacity.width("client", port_capacity.snapshot(root))))
        slots = min(auto_slots, len(tasks))
        summary = dict(**selection,
            plan=str(plan_path),
            sha256=plan_sha,
            revision=revision,
            tasks=[
                dict(id=t["id"], port=t["port"], **({"scenarios": t["scenarios"]} if "scenarios" in t else {"scenario": t["scenario"]}),
                     **({"keep": t["keep"]} if "keep" in t else {}))
                for t in tasks
            ],
            packages=sorted(kit["packages"]),
            run_command=f"python -B scripts/port_batch.py --run-cohort {plan_path} --sha256 {plan_sha}"
                        + (f" --stock-slots {slots}" if slots > 1 else ""),
        )
        if args.run:
            resolved_slots = auto_slots if args.stock_slots == "auto" else args.stock_slots
            verified = read_json(plan_path, plan_sha)
            rc = dispatch(verified, "auto", root, False, stock_slots=resolved_slots)
            summary["exit"] = rc
            summary["stock_slots"] = resolved_slots
            summary["result"] = status(verified, root)
            print(json.dumps(summary))
            return rc
        print(json.dumps(summary))
        return 0
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile, subprocess.SubprocessError) as error:
        port_audit.emit("rejected", group=port_audit.failure_group(error, "blocked"))
        parser.exit(1, f"prepare-stock: {error}\n")


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plan", type=Path)
    parser.add_argument("--sha256", required=True, help="independently reviewed local cohort digest")
    parser.add_argument("--status", action="store_true", help="show prior results, waits and failures without launching")
    parser.add_argument("--native-slots", type=port_capacity.jobs, default="auto", help="Native width or auto")
    parser.add_argument("--overlap-modules", action="store_true", help="allow one measured light read-only codegen check beside gameplay")
    parser.add_argument("--stock-slots", type=port_capacity.jobs, default=1,
                        help="concurrent stock-client Xvfb slots (1..=16 or auto; sets MMC_CLIENT_SLOTS)")
    args = parser.parse_args(argv)
    try:
        plan = read_json(args.plan, args.sha256)
        if args.status:
            print(json.dumps(status(plan, nb.ROOT), sort_keys=True))
            return 0
        slots = (min(16, max(1, port_capacity.width("client", port_capacity.snapshot(nb.ROOT))))
                 if args.stock_slots == "auto" else args.stock_slots)
        return dispatch(plan, args.native_slots, nb.ROOT, args.overlap_modules, stock_slots=slots)
    except (OSError, ValueError, KeyError, RuntimeError, TypeError, subprocess.SubprocessError) as e:
        port_audit.emit("rejected", group=port_audit.failure_group(e, "blocked"))
        parser.exit(1, f"cohort: {e}\n")
