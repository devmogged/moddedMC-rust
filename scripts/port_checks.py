"""Select reviewed gameplay checks and run them against explicit native packages."""

import graphlib
import hashlib
import json
import os
import re
import threading
import shutil
import tempfile
import time
import tomllib
import zipfile
from collections import Counter, defaultdict, deque
from copy import copy
from fnmatch import fnmatchcase
from pathlib import Path

import port_actions
import port_boot_assets
import port_capacity
import port_check_fixtures
import port_check_steps
import port_crafting
import port_hooks
import port_jar
import port_probe
import port_prune
import port_server
import port_trial

COMMAND_SPECIES = re.compile(r'(?:moddedmc:\{mob:"|moddedmc goals |summon |type=)([\w.-]+:[\w./-]+)')


def valid_package(name):
    return (isinstance(name, str) and re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", name)
            and port_jar.identifier(name))


def support_pack(path):
    """Expand an explicit local list before selection so replay pins the actual names."""
    path = port_jar.safe_path(path)
    if path.stat().st_size > 64 * 1024:
        raise ValueError("package list exceeds 64 KiB")
    if path.suffix == ".toml":
        path = path.absolute()
        if path.name != "pack.toml" or path.parent.parent != port_trial.ROOT / "packs":
            raise ValueError("expected packs/<name>/pack.toml in this workspace")
        with path.open("rb") as source:
            mods = tomllib.load(source).get("mods")
        if not isinstance(mods, dict) or not mods or not all(map(valid_package, mods)):
            raise ValueError(f"{path}: expected a nonempty [mods] table of native packages")
        # Validate declarations against the checkout, without opening or following supplied paths.
        for name, port in port_trial.workspace_ports(mods).items():
            if mods[name] != {"path": f"../../mods/{port.name}"}:
                raise ValueError(f"{path}: expected local workspace path for {name}")
        return set(mods)
    names, _ = port_jar.decode(path.read_bytes(), path)
    if (not isinstance(names, list) or not names or not all(map(valid_package, names))
            or len(names) != len(set(names))):
        raise ValueError(f"{path}: expected a nonempty list of unique native package names")
    return set(names)


def fixture(name):
    """Never take a filesystem path or an executable command from a release."""
    if not port_actions.SCENARIO.fullmatch(name):
        raise ValueError(f"invalid scenario name {name!r}")
    path = port_jar.safe_path(port_actions.TESTS / "scenarios" / f"{name}.txt")
    if not path.is_file():
        raise ValueError(f"missing scenario {path}")
    return path


def declarations(path):
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        words = line.split()
        if words and words[0].lower() == "mods":
            yield from (word.replace("\\", "/") for word in words[1:])


def packages(path):
    names = set()
    for value in declarations(path):
        match = re.fullmatch(r"target/mods/([a-z][a-z0-9_-]{0,62})\.mmc", value)
        if not match or not port_jar.identifier(match[1]):
            raise ValueError(f"{path.name}: expected named target/mods packages, got {value!r}")
        names.add(match[1])
    if not names:
        raise ValueError(f"{path.name}: no explicit native packages")
    return names


def workspace_dependencies(entries, names, helpers=()):
    """Only local scenarios can select reviewed test helpers alongside workspace mods."""
    for name in names:
        if not valid_package(name):
            raise ValueError(f"invalid workspace package {name!r}")
        if name in helpers:
            port_check_fixtures.source(name)
    ports = port_trial.workspace_ports(set(names) - set(helpers))
    for entry in entries:
        port = Path(entry["port"])
        name = port_probe.package_name(port)
        if name in names and (name in helpers or port.absolute() != ports[name]):
            raise ValueError(f"expected workspace port {ports.get(name, name)}, got {port}")
    path = port_trial.ROOT / "scripts/mod-dependencies.json"
    deps = port_jar.decode(path.read_bytes(), path)[0]
    if not isinstance(deps, dict):
        raise ValueError(f"expected a native dependency map in {path}")
    return check_dependencies({name: port_check_fixtures.HELPERS[name][1] if name in helpers
                               else deps.get(name, []) for name in names})


def boot_dependencies(directory, names):
    """Mirror native load_order without loading any unselected library."""
    graph = {}
    for name in names:
        if not valid_package(name):
            raise ValueError(f"invalid native package {name!r}")
        path = port_jar.safe_path(directory / f"{name}.mmc")
        graph[name] = port_jar.native_manifest(path).get("dependencies", [])
    return check_dependencies(graph)


def check_dependencies(graph):
    for name, deps in graph.items():
        if (not isinstance(deps, list) or len(deps) > 32 or not all(map(valid_package, deps))
                or len(deps) != len(set(deps)) or name in deps):
            raise ValueError(f"{name}: invalid native dependencies")
    if missing := {dep for deps in graph.values() for dep in deps if dep not in graph}:
        needed = [f"{dep} by {', '.join(n for n, deps in graph.items() if dep in deps)}"
                  for dep in sorted(missing)]
        raise ValueError("missing native dependencies: " + "; ".join(needed))
    try:
        graphlib.TopologicalSorter(graph).prepare()
    except graphlib.CycleError as error:
        raise ValueError("native dependency cycle: " + " -> ".join(error.args[1])) from error
    return graph


def boot_scenario(names):
    """Join twice with the same identity and prove the first world's inventory survived."""
    if not names or not all(map(valid_package, names)):
        raise ValueError("expected named native packages for the boot check")
    start = ["start", "await-all 30 " + port_probe.loaded_packages(names),
             "botstart packtest", r"await 30 \[bot\] joined as packtest"]
    marker = "minecraft:emerald[minecraft:custom_data={port_boot:1b}]"
    check = f"await-cmd 10 Found 3 matching item && clear packtest {marker} 0"
    lines = ["mods " + " ".join(f"target/mods/{name}.mmc" for name in names),
             *start, "cmd gamemode creative packtest", f"cmd item replace entity packtest hotbar.0 with {marker} 3",
             check, "bot quit", "stop", *start, check,
             "bot expect inventory-within 10 slot 36 minecraft:emerald 3",
             "await 12 expect inventory ok slot 36 emerald 3", "bot quit", "stop",
             r"reject-log (?i)panicked|\[bot\] error|moddedmc: .*failed to register|registration failed, dependents skipped"]
    return ("\n".join(lines) + "\n").encode()


# Exact messages observed in the isolated offline Java harness. Bedrock is disabled in
# scenario.ps1. Don't mask other key failures, asset lookup errors or carrier exhaustion.
BOOT_NOTICES = {
    "WARN Pumpkin is currently under heavy development!",
    "WARN The input is not a TTY; falling back to simple logger and ignoring `use_tty` setting",
    "ERROR Failed to fetch Bedrock OIDC keys: Public key build failed: error sending request for url "
    "(https://client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds/1.0.0.0)",
}


PACK_FETCH_PREFIX = "[bot] fetched content resource pack SHA-1"
PACK_FETCH = re.compile(re.escape(PACK_FETCH_PREFIX) + r" ([0-9a-f]{40})")


SHUTDOWN_START = "INFO Stopped accepting incoming connections"
SHUTDOWN_QUEUE = re.compile(r"INFO schedule: waiting for ([0-9]{1,9}) generation tasks to finish")
SHUTDOWN_JOIN_TIMEOUT = re.compile(r"WARN Timed out waiting for threads to join for [^\r\n]{1,4096}\.\Z")
SHUTDOWN_WAIT = re.compile(r"WARN Still waiting for [0-9]{1,9} tasks to complete \(waited [0-9]{1,9}ms\)")


def shutdown_receipt(boot, message, line):
    """Summarize the marked shutdown, without changing diagnostic acceptance."""
    if message == SHUTDOWN_START:
        boot.setdefault("shutdown", dict(start_line=line, queued_generation_peak=None,
                                         join_timeouts=0, task_wait_notices=0,
                                         save_completed_line=None, stopped_line=None))
    shutdown = boot.get("shutdown")
    if shutdown is None or shutdown["stopped_line"] is not None:
        return
    if queued := SHUTDOWN_QUEUE.fullmatch(message):
        shutdown["queued_generation_peak"] = max(shutdown["queued_generation_peak"] or 0, int(queued[1]))
    elif SHUTDOWN_JOIN_TIMEOUT.fullmatch(message):
        shutdown["join_timeouts"] += 1
        shutdown.setdefault("first_join_timeout_line", line)
    elif SHUTDOWN_WAIT.fullmatch(message):
        # The wait notice does not itself identify the tasks; keep its count separate.
        shutdown["task_wait_notices"] += 1
    elif message == "INFO Completed save!":
        shutdown["save_completed_line"] = shutdown["save_completed_line"] or line
    elif message == "INFO The server has stopped.":
        shutdown["stopped_line"] = line


def boot_receipts(log, *, max_boots=None):
    """Check the raw server log, not the runner's selected excerpts or an old cached pass."""
    notices = BOOT_NOTICES | {f"WARN No level.dat in world, creating a new world with seed {port_trial.DEFAULT_SEED}"}
    boots = []
    staging = False
    with log.open(encoding="utf-8-sig", errors="replace") as lines:
        for number, line in enumerate(lines, 1):
            # scenario.ps1 queues one contiguous block of actual file hashes before each launch.
            if line.startswith("[mods] SHA256 "):
                if not staging:
                    if max_boots is not None and len(boots) >= max_boots:
                        raise ValueError("too many staged boot receipts")
                    boots.append(dict(packages={}, loaded=[], allowed=0, unexpected=0, diagnostics=[]))
                    staging = True
                hit = re.fullmatch(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) ([a-z][a-z0-9_-]{0,62})\.mmc", line.rstrip())
                if not hit or hit[2] in boots[-1]["packages"]:
                    raise ValueError(f"boot {len(boots)}, line {number}: invalid or duplicate package")
                boots[-1]["packages"][hit[2]] = hit[1].lower()
                continue
            staging = False
            if not boots:
                raise ValueError("missing package hashes before the first server launch")
            if line.startswith("[scenario] normal-stop"):
                exited = re.fullmatch(r"\[scenario\] normal-stop exit-code=(-?[0-9]{1,10})", line.rstrip("\r\n"))
                if not exited or not -(1 << 31) <= int(exited[1]) < (1 << 31):
                    raise ValueError(f"boot {len(boots)}, line {number}: malformed process-exit receipt")
                if "process_exit" in boots[-1]:
                    raise ValueError(f"boot {len(boots)}, line {number}: duplicate process-exit receipt")
                boots[-1]["process_exit"] = dict(line=number, code=int(exited[1]))
                continue
            if line.startswith(PACK_FETCH_PREFIX):
                boot = boots[-1]
                match = PACK_FETCH.fullmatch(line.rstrip("\r\n"))
                if not match or "pack_fetch" in boot:
                    boot["pack_fetch"] = None  # malformed or repeated; never guess
                else:
                    boot["pack_fetch"] = dict(line=number, sha1=match[1])
                continue
            if hit := re.search(r"\bINFO +moddedmc: loaded (\S+) \S+ from ", line):
                boots[-1]["loaded"].append(hit[1])
            message = re.sub(r"^\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+", "", line.strip())
            if served := port_boot_assets.SERVED.fullmatch(message):
                boot = boots[-1]
                boot.setdefault("served_line", number)
                if boot.setdefault("served_sha1", served[1]) != served[1]:
                    boot["served_sha1"] = None  # ambiguous, never guess from other cached archives
            if message == port_boot_assets.WARNING:
                boots[-1]["placeholder_warning"] = True
            shutdown_receipt(boots[-1], message, number)
            if re.match(r"^(?:WARN|ERROR|FATAL)\b", message):
                boot = boots[-1]
                if message in (notices if len(boots) == 1 else BOOT_NOTICES):
                    boot["allowed"] += 1
                else:
                    boot["unexpected"] += 1
                    # Bound the report. The raw log retains every full message.
                    if len(boot["diagnostics"]) < 8:
                        boot["diagnostics"].append(dict(line=number, message=message[:300]))
    for boot in boots:
        boot["loaded"].sort()
    return boots


MAX_PARTIAL_BOOT_LOG = 32 << 20


def retain_partial_boot(row, log):
    """Read only the retained startup log after failure; never validate the run."""
    try:
        log = port_jar.safe_path(log)
        if not log.is_file():
            return
        if log.stat().st_size > MAX_PARTIAL_BOOT_LOG:
            row["boot_evidence"] = dict(status="unavailable", reason="retained log exceeds the partial review limit")
            return
        row["server_log_sha256"] = port_server.digest(log)
        boots = boot_receipts(log, max_boots=2)
        if not boots:
            raise ValueError("no staged boots")
    except (OSError, ValueError, RuntimeError):
        row["boot_evidence"] = dict(status="unavailable", reason="missing or invalid staged boot receipts")
        return
    for boot in boots:
        if boot.get("placeholder_warning"):
            boot["placeholder_refs"] = port_boot_assets.unavailable("scenario ended before archive capture")
    row.update(boots=boots, boot_evidence=dict(status="partial", recorded=len(boots)))


def audit_boot(boots, expected, *, require_process_exit=False, require_resource_pack_fetch=False,
               require_clean_served_pack=False):
    """Validate after recording both launches, even when the first warning fails the run."""
    if len(boots) != 2:
        raise ValueError(f"expected two boots, recorded {len(boots)}")
    for index, boot in enumerate(boots, 1):
        if boot["packages"] != expected or boot["loaded"] != sorted(expected):
            raise ValueError(f"boot {index}: staged or loaded packages differ from the selection")
        if boot["diagnostics"]:
            first = boot["diagnostics"][0]
            raise ValueError(f"boot {index}, line {first['line']}: {first['message']}")
        exited = boot.get("process_exit")
        if require_process_exit and exited is None:
            raise ValueError(f"boot {index}: missing normal-stop process-exit receipt")
        if exited is not None and exited["code"] != 0:
            raise ValueError(f"boot {index}, line {exited['line']}: server exited with {exited['code']}")
        if require_resource_pack_fetch:
            if not (served := boot.get("served_sha1")):
                raise ValueError(f"boot {index}: missing or ambiguous server resource pack SHA-1")
            if not (fetched := boot.get("pack_fetch")):
                raise ValueError(f"boot {index}: missing or ambiguous bot resource pack fetch")
            if fetched["sha1"] != served:
                raise ValueError(f"boot {index}, line {fetched['line']}: bot resource pack SHA-1 differs from server")
            offered = boot.get("served_line")
            shutdown = boot.get("shutdown", {}).get("start_line")
            if (offered is None or offered >= fetched["line"]
                    or (shutdown is not None and fetched["line"] >= shutdown)
                    or (exited is not None and fetched["line"] >= exited["line"])):
                raise ValueError(f"boot {index}, line {fetched['line']}: pack fetch outside the boot's offer/shutdown window")

        if require_clean_served_pack:
            if boot.get("placeholder_warning"):
                raise ValueError(f"boot {index}: server reported placeholder assets")
            review = boot.get("placeholder_refs", {})
            if review.get("status") != "scanned" or not review.get("files"):
                raise ValueError(f"boot {index}: missing, invalid or empty served asset scan")
            if review.get("matches") != 0:
                raise ValueError(f"boot {index}: verified served pack contains placeholder references")


def discover(patterns, subjects):
    """Filter trusted fixtures by their package declarations, independent of their filenames."""
    if not patterns:
        return set()
    ids = {p: port_crafting.item(p[3:]) for p in patterns if p.startswith("id:")}
    shared = {p: f"tests/fixtures/scenario-steps/{p[6:]}.txt" for p in patterns if p.startswith("steps:")}
    globs = patterns - ids.keys() - shared.keys()
    if (any(not re.fullmatch(r"[a-z0-9_*-]+", p) for p in globs)
            or any(not re.fullmatch(r"steps:[a-z][a-z0-9_-]{0,79}", p) for p in shared)):
        raise ValueError("invalid scenario pattern")
    filenames = {name + ".mmc" for name in subjects}
    names, matched = set(), set()
    for path in (port_actions.TESTS / "scenarios").glob("*.txt"):
        if not port_actions.SCENARIO.fullmatch(path.stem):
            continue
        hits = {p for p in globs if fnmatchcase(path.stem, p)}
        if not (hits or ids or shared):
            continue
        path = fixture(path.stem)
        if not any(v.rsplit("/", 1)[-1] in filenames for v in declarations(path)):
            continue
        if ids or shared:
            _, commands = fixture_input(path)
            sources = {step["source"] for step in commands}
            hits.update(p for p, source in shared.items() if source in sources)
            for p, name in ids.items():
                literal = re.compile(r"(?<![a-z0-9_./-])" + re.escape(name) + r"(?![a-z0-9_./-])")
                if any(literal.search(step["text"]) for step in commands):
                    hits.add(p)
        if hits:
            names.add(path.stem)
            matched.update(hits)
    if missing := patterns - matched:
        raise ValueError(f"no subject scenario matches {sorted(missing)}")
    return names


def actions(row, selected):
    """An explicit selector runs matching sites even if the release diff is empty."""
    bindings = row.get("actions", {})
    if problems := row.get("stale"):
        raise ValueError(f"{row['port']}: {problems[0]}")
    if selected:
        sites = {port_actions.key(h) for h in row["hooks"]}
    elif "changes" in row:
        sites = {item["handler"] for item in row["changes"]["impact"]["handlers"]}
    else:
        sites = set(bindings)
    return {site: bindings.get(site) for site in sorted(sites)}


def families():
    import port_breeding
    import port_creatures
    import port_diet_checks
    import port_diets
    import port_entity_bindings
    import port_goal_checks
    import port_goals
    import port_motion
    import port_motion_checks

    return {
        "entities": (port_creatures, port_entity_bindings, "entity", "spawns"),
        "diets": (port_diets, port_diet_checks, "diet", "feeding"),
        "motion": (port_motion, port_motion_checks, "motion", "swimming"),
        "movement": (port_goals, port_goal_checks, "goal", "movement"),
        "breeding": (port_breeding, port_breeding, "goal", "births"),
    }


def scope(release, expected, examples, patterns, matched):
    """Select against policy before removing missing fixtures."""
    import port_diet_checks

    if patterns:
        requested = port_diet_checks.filter_cases(expected, patterns, matched)
    else:
        affected = set(release.get("recheck", release.get("changed", expected)))
        requested = {k: v for k, v in expected.items() if k in affected}
    selected = {k: v for k, v in examples.items() if k in requested}
    release.update(requested=sorted(requested), excluded=sorted(expected.keys() - requested.keys()),
                   untested=sorted(requested.keys() - selected.keys()))
    return selected


def generated(entries, patterns, support, family):
    """Select actions from reviewed rules, factoring in changes to upstream dependencies."""
    import port_goal_bindings
    import port_goals

    handler, checks, policy_name, name = families()[family]
    seen, matched, cases, releases = set(), set(), [], []
    for row in port_goals.batch(entries, with_sounds=True)["releases"]:
        port = Path(row["port"])
        package = port_probe.package_name(port)
        if package in seen:
            raise ValueError(f"expected a single release for {package}")
        seen.add(package)
        rules = port_jar.safe_path(port / f"{policy_name}-rules.json")
        policy = port_jar.decode(rules.read_bytes(), rules)[0]
        if policy_name == "goal":
            goals = port_goals.select(row["classes"], policy, row.get("controllers"),
                                      adapters=port_goal_bindings.adapters(rules, policy))
        if family == "entities":
            chosen = examples = handler.spawn_checks(port, row, policy)
        elif family == "movement":
            chosen = checks.cases(policy, goals, eggs=row["entities"]["eggs"])
            examples = {k: case for k, case in chosen.items() if case.get("carrier")
                        or not any(g["sdk"].get("navigation") == "FOLLOW_PARENT" for g in case["goals"])}
        else:
            chosen = handler.select(row[family], policy)
            examples = checks.load(port, row, chosen)
        expected = {k: v for k, v in chosen.items() if family != "diets" or "food" in v}
        release = dict(package=package, jar=row["jar"], sha256=row["sha256"])
        releases.append(release)
        if "changes" in row:
            release.update(against_sha256=row["changes"]["previous_sha256"])
            if family in ("movement", "entities"):
                # Spawns and movement can change through helpers outside the registration method.
                release["recheck"] = sorted(chosen) if release["against_sha256"] != row["sha256"] else []
            else:
                release["changed"] = row[family]["changed"]
        selected = scope(release, expected, examples, patterns, matched)
        if selected:
            raw = checks.scenario(package, selected)
            cases.append(dict(scenario=f"{name}-{package}", sha256=hashlib.sha256(raw).hexdigest(),
                              packages=sorted({package, *support}), status="pending", subject=package,
                              **{name: selected}))
    if missing := set(patterns) - matched:
        raise ValueError(f"no reviewed {name} check matched {min(missing)!r}")
    return dict(family=family, releases=releases, cases=cases, client=[])


def select(entries, args):
    for package in args.with_package:
        if not valid_package(package):
            raise ValueError(f"invalid support package {package!r}")
    for family in families():
        if getattr(args, family, False):
            return generated(entries, args.select, args.with_package, family)
    by_case = defaultdict(set)
    releases, clients = [], set()
    boot = getattr(args, "pack_boot", False)
    if args.scenario or boot:
        if any("against" in e for e in entries):
            raise ValueError("use current releases for explicit scenarios or --pack-boot")
        rows = [dict(e, sha256=port_jar.Release(e["jar"], normalize=False).sha256) for e in entries]
    else:
        comparisons = None
        if any("against" in e for e in entries):
            import port_batch
            comparisons = port_batch.scan(entries, set(), methods=True)["releases"]
        rows = port_hooks.report(entries, args.select, comparisons)["releases"]
        if comparisons is not None:
            for row, diff in zip(rows, comparisons, strict=True):
                if (row["sha256"] != diff["sha256"]
                        or row.get("changes", {}).get("previous_sha256") != diff["previous_sha256"]):
                    raise ValueError(f"{row['port']}: release changed during action analysis")
    for row in rows:
        name = port_probe.package_name(Path(row["port"]))
        release = dict(package=name, jar=row["jar"], sha256=row["sha256"])
        releases.append(release)
        if args.scenario or boot:
            continue
        release["actions"] = actions(row, bool(args.select))
        release["unlinked"] = [site for site, binding in release["actions"].items()
                               if not (binding or {}).get("scenarios")]
        if "changes" in row:
            release["against_sha256"] = row["changes"]["previous_sha256"]
            release["impact"] = row["changes"]["impact"]
        for binding in release["actions"].values():
            if binding:
                clients.update(binding.get("client", []))
                for scenario in binding.get("scenarios", []):
                    by_case[scenario].add(name)
    references = {row["package"] for row in releases}
    if boot:
        names = sorted(references | set(args.with_package))
        raw = boot_scenario(names)
        case = dict(scenario="pack-boot", sha256=hashlib.sha256(raw).hexdigest(),
                    packages=names, status="pending")
        if getattr(args, "pinned_asset_sources_only", False):
            asset_mode = "pinned-sources-preflight"
        else:
            asset_mode = "packaged-only" if getattr(args, "packaged_assets_only", False) else "default-discovery"
        report = dict(releases=releases, cases=[case], client=[], pack_boot=True, asset_mode=asset_mode)
        if getattr(args, "require_resource_pack_fetch", False):
            report["require_resource_pack_fetch"] = True
        if getattr(args, "require_clean_served_pack", False):
            report["require_clean_served_pack"] = True
        return report
    patterns = {p for p in args.scenario if "*" in p or p.startswith(("id:", "steps:"))}
    explicit = set(args.scenario) - patterns
    for name in explicit | discover(patterns, references):
        by_case.setdefault(name, set())
    cases = []
    for name, owners in sorted(by_case.items()):
        path = fixture(name)
        try:
            required = packages(path)
        except ValueError as error:
            if name in explicit or owners:
                raise
            cases.append(dict(scenario=name, status="blocked", reason=str(error), packages=[]))
            continue
        if not owners <= required or not required & references:
            raise ValueError(f"{name}: scenario does not load its subject package")
        case = dict(scenario=name, sha256=fixture_input(path)[0],
                    packages=sorted(required | set(args.with_package)), status="pending")
        if helpers := required & port_check_fixtures.HELPERS.keys():
            case["fixtures"] = sorted(helpers)
        cases.append(case)
    return dict(releases=releases, cases=cases, client=sorted(clients))


def retry_cases(report, path):
    """Use a prior report only to filter the caller's independently selected local fixtures."""
    if not path:
        return
    raw = path.read_bytes()
    old, _ = port_jar.decode(raw, path)
    try:
        if (old.get("kind") != report.get("kind") or old.get("family") or old.get("pack_boot")
                or old["status"] not in ("failed", "pending", "review", "invalidated")
                or sorted(r["package"] for r in old["releases"]) != sorted(r["package"] for r in report["releases"])):
            raise ValueError("expected an unresolved batch of the same kind and subject packages")
        prior = {}
        pattern = port_actions.CLIENT_SCENARIO if report.get("kind") == "client" else port_actions.SCENARIO
        for row in old["cases"]:
            name = row["scenario"]
            if (not pattern.fullmatch(name) or name in prior
                    or row["status"] not in ("failed", "pending", "blocked", "passed", "cached")):
                raise ValueError("expected unique scenarios with known statuses")
            prior[name] = row
    except (KeyError, TypeError, AttributeError) as error:
        raise ValueError(f"{path}: expected scenario results") from error
    unresolved = {name for name, row in prior.items() if row["status"] in ("failed", "pending", "blocked")}
    if not unresolved:
        raise ValueError("no failed, pending or blocked scenarios to retry")
    if missing := unresolved - {r["scenario"] for r in report["cases"]}:
        raise ValueError(f"unresolved scenarios outside the current selection: {sorted(missing)}")
    report["cases"] = [row for row in report["cases"] if row["scenario"] in unresolved]
    for row in report["cases"]:
        previous = prior[row["scenario"]]
        row["retry_of"] = dict(status=previous["status"], fixture_changed=previous.get("sha256") != row.get("sha256"))
    report["retry"] = dict(source_sha256=hashlib.sha256(raw).hexdigest(), status=old["status"],
                           selected=len(unresolved), total=len(prior))


def retry_scope(report):
    if retry := report.get("retry"):
        print(f"Retrying {retry['selected']}/{retry['total']} scenarios. "
              f"Previous batch status was {retry['status']}. No earlier passes carried forward.")


def first_failure(log, error, species=None, *, steps=None):
    previous = step = ""
    replies = deque(maxlen=3)
    message = exception = ""
    context = {}
    position = 0
    if log.exists():
        with log.open(encoding="utf-8-sig", errors="replace") as lines:
            for line in lines:
                if line.startswith("> "):
                    previous, step = step, line[2:].strip()[:240]
                    message = ""
                    if steps is not None:
                        context = {}
                        if position < len(steps) and steps[position]["text"] == line[2:].strip():
                            context = {k: v for k, v in steps[position].items() if k != "text"}
                        position += 1
                    elif species:
                        for kind in COMMAND_SPECIES.findall(line):
                            if kind in species:
                                context["species"] = kind
                                break
                    replies.clear()
                elif line.startswith("  observed: "):
                    replies.append(line[12:].strip()[:240])
                elif line.lstrip().startswith("FAIL:"):
                    return dict(previous=previous, step=step, reason=line.strip()[:300], replies=list(replies), **context)
                elif line.startswith("  - ") and message.startswith("[FAIL] "):
                    return dict(previous=previous, step=step, reason=line[4:].strip()[:300], replies=list(replies), **context)
                elif line.startswith("[FAIL] "):
                    message = line
                elif line.startswith("At ") and ".ps1:" in line and message and not exception:
                    # A terminating PowerShell exception prints its message immediately before the source location.
                    exception = message
                elif line.strip() and not line.startswith((" ", "[", "+")):
                    message = line.strip()[:300]
    return dict(previous=previous, step=step, reason=exception or str(error)[:400], replies=list(replies), **context)


def fixture_input(path, tests=None):
    """Hash shared gameplay steps and retain their own locations for failure reports."""
    def commands(raw):
        for i, text in enumerate(raw.decode("utf-8-sig").splitlines(), 1):
            if (text := text.strip()) and not text.startswith("#"):
                yield i, text, text.split()[0].lower()

    raw = path.read_bytes()
    digest = hashlib.sha256(raw)
    steps = []
    for i, text, verb in commands(raw):
        if verb != "steps":
            steps.append(dict(line=i, text=text, phase="server", source=f"tests/scenarios/{path.name}"))
            continue
        match = re.fullmatch(r"steps\s+([a-z][a-z0-9_-]{0,79})", text)
        if not match:
            raise ValueError(f"{path.name}:{i}: invalid steps directive")
        source = f"fixtures/scenario-steps/{match[1]}.txt"
        fragment = port_jar.safe_path((tests or port_actions.TESTS) / source).read_bytes()
        digest.update(b"\0steps\0" + hashlib.sha256(fragment).digest())
        for n, step, action in commands(fragment):
            if action not in {"cmd", "wait", "expect", "expect-all", "await", "await-all", "await-cmd",
                              "reject", "reject-log", "botstart", "botselect", "bot"}:
                raise ValueError(f"{source}:{n}: invalid gameplay step {action}")
            steps.append(dict(line=n, text=step, phase="server", source=f"tests/{source}"))
    return digest.hexdigest(), steps


def result(log, expected):
    if port_server.played(log) != expected:
        raise ValueError("scenario packages differ from the staged inputs")
    with log.open(encoding="utf-8", errors="replace") as lines:
        for line in lines:
            hit = re.fullmatch(r"\[scenario\] (fresh|cached) ([0-9a-f]{64})(?: (\S+))?", line.rstrip())
            if hit:
                if hit[1] == "cached":
                    return dict(status="cached", key=hit[2], passed=hit[3])
                return dict(status="passed", key=hit[2])
    return dict(status="passed")


def verify_pinned_asset_receipt(releases, receipt):
    """Recheck release bytes after staging and the ancestor scan, just before launch."""
    for release in releases:
        try:
            digest = port_server.digest(Path(release["jar"]))
        except OSError:
            raise ValueError(f"{release['package']}: pinned asset JAR unavailable before launch") from None
        if digest != release["sha256"]:
            raise ValueError(f"{release['package']}: pinned asset JAR changed before launch")
    return dict(receipt, verified_release_sha256={release["package"]: release["sha256"] for release in releases})


def run(root, row, args, report):
    directory = Path(tempfile.mkdtemp(prefix="run-", dir=root))
    (directory / "mods").mkdir()
    log = directory / "scenario.log"
    row.update(directory=directory.name, hashes={})
    steps = None
    start = time.monotonic()
    try:
        if report.get("pack_boot"):
            scenario = directory / "pack-boot.txt"
            scenario.write_bytes(boot_scenario(row["packages"]))
        elif family := report.get("family"):
            _, module, _, key = families()[family]
            scenario = directory / f"{key}.txt"
            raw = module.scenario(row["subject"], row[key])
            scenario.write_bytes(raw)
            steps = port_check_steps.index(raw, family, row[key])
            (directory / "steps.json").write_text(json.dumps(steps, indent=2) + "\n", encoding="utf-8")
        else:
            scenario = fixture(row["scenario"])
            _, steps = fixture_input(scenario)
        for name in row["packages"]:
            row["hashes"][name] = port_probe.stage_package(name, directory, args.verify_actions, None)
            if row["hashes"][name] != report["runtime"]["packages"][name]:
                raise ValueError(f"{name} changed before {row['scenario']}")
        if row["dependencies"] != boot_dependencies(directory / "mods", row["packages"]):
            raise ValueError("native dependencies changed after preflight")

        def current_digest():
            if report.get("pack_boot") or report.get("family"):
                return port_server.digest(scenario)
            return fixture_input(scenario)[0]

        if current_digest() != row["sha256"] or packages(scenario) - row["hashes"].keys():
            raise ValueError(f"{scenario.name} changed during selection")
        seed = re.search(r"^[ \t]*#.*[ \t]-Seed[ \t]+(-?\d+)\b", scenario.read_text(encoding="utf-8-sig"), re.M | re.I)
        row["seed"] = int(seed[1]) if seed else port_trial.DEFAULT_SEED
        packaged_only = report.get("asset_mode") == "packaged-only"
        jars = [] if packaged_only else [r["jar"] for r in report["releases"]]

        def capture_boot(world):
            server_log = directory / "server.log"
            shutil.copyfile(port_jar.safe_path(world / "scenario.log"), server_log)
            row["server_log_sha256"] = port_server.digest(server_log)
            row["boots"] = boot_receipts(server_log)
            if len(row["boots"]) == 2:
                port_boot_assets.annotate(world, row["boots"],
                                          require_clean=report.get("require_clean_served_pack", False))
            audit_boot(row["boots"], row["hashes"], require_process_exit=True,
                       require_resource_pack_fetch=report.get("require_resource_pack_fetch", False),
                       require_clean_served_pack=report.get("require_clean_served_pack", False))

        capture = capture_boot if report.get("pack_boot") else None
        preflight = {}
        if report.get("asset_mode") == "pinned-sources-preflight":
            def record_preflight(receipt):
                row["asset_preflight"] = verify_pinned_asset_receipt(report["releases"], receipt)

            preflight["pinned_asset_preflight"] = record_preflight
        port_trial.build_and_run(directory, [], scenario, args, jars, reuse=not args.no_cache,
                                 fail_fast=True, capture=capture, packaged_assets_only=packaged_only, **preflight)
        if current_digest() != row["sha256"]:
            raise ValueError(f"{scenario.name} changed during check")
        row.update(result(log, row["hashes"]))
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        row.update(status="failed", first=first_failure(log, error, steps=steps))
        if report.get("pack_boot") and "boots" not in row:
            retain_partial_boot(row, directory / "server.log")
    # Each scenario stages private copies. The original kit remains available for replay.
    port_prune.prune_payloads(directory, staged_only=True)
    if steps and report.get("family"):
        row["observations"] = port_check_steps.observations(row, steps)
    row["seconds"] = round(time.monotonic() - start, 2)


def examples_for(row):
    return next((row[name] for _, _, _, name in families().values() if name in row), None)


def inputs(report, args):
    if not report["cases"]:
        return {}
    for release in report["releases"]:
        if port_server.digest(Path(release["jar"])) != release["sha256"]:
            raise ValueError(f"{release['jar']} changed during checks")
    names = sorted({n for row in report["cases"] if row["status"] != "blocked" for n in row["packages"]})
    if not names:
        return {}
    return dict(binaries={p.name: port_server.digest(p) for p in port_trial.binaries(args)},
                harness=port_server.digest(port_trial.ROOT / "scripts/scenario.ps1"),
                packages={n: port_server.digest(port_jar.safe_path(args.verify_actions / f"{n}.mmc")) for n in names})


def changed_inputs(before, after):
    changes = []
    if before.get("harness") != after.get("harness"):
        changes.append("scenario.ps1")
    for group in ("binaries", "packages"):
        left, right = before.get(group, {}), after.get(group, {})
        changes.extend(name for name in sorted(left.keys() | right.keys()) if left.get(name) != right.get(name))
    return changes


def preflight(entries, directory, rows):
    checked = {}
    for row in rows:
        if row["status"] == "blocked":
            continue
        names = tuple(row["packages"])
        helpers = tuple(row.get("fixtures", ()))
        key = (names, helpers)
        if key not in checked:
            try:
                if directory is None:
                    graph = workspace_dependencies(entries, names, helpers)
                else:
                    missing = [n for n in names if not (directory / f"{n}.mmc").is_file()]
                    if missing:
                        raise ValueError("missing packages: " + ", ".join(missing))
                    graph = boot_dependencies(directory, names)
                checked[key] = dict(dependencies=graph)
            except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
                checked[key] = dict(status="blocked", reason=str(error))
        row.update(checked[key])


def verify(entries, args):
    report = select(entries, args)
    retry_cases(report, getattr(args, "retry_from", None))
    if "retry" in report:
        args = copy(args)
        args.no_cache = True
        if not args.json:
            retry_scope(report)
    preflight(entries, args.verify_actions, report["cases"])
    if args.list_scenarios:
        report["status"] = "listed"
        report["counts"] = dict(Counter(row["status"] for row in report["cases"]))
        unlinked = [site for release in report["releases"] for site in release.get("unlinked", [])]
        if args.json:
            print(json.dumps(report, sort_keys=True))
        else:
            for row in report["cases"]:
                print(row["scenario"], row.get("reason") or ", ".join(row["packages"]))
            if unlinked:
                print("No linked server scenario for", ", ".join(unlinked))
            if report["client"]:
                print("Separate client checks:", ", ".join(report["client"]))
            if report.get("pack_boot"):
                print(f"Asset mode: {report['asset_mode']}")
            print(f"{report['counts'].get('pending', 0)} available, {report['counts'].get('blocked', 0)} blocked")
        return int(bool(unlinked) or any(row["status"] == "blocked" for row in report["cases"]))
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="actions-", dir=parent))
    path = root / "results.json"
    replay_args = replay(args, report)
    if args.verify_actions is None:
        ready = [row for row in report["cases"] if row["status"] != "blocked"]
        names = {n for row in ready for n in row["packages"]}
        if names:
            port_trial.binaries(args)
            print(f"Building {', '.join(sorted(names))} in {root}", flush=True)
            helpers = {n for row in ready for n in row.get("fixtures", ())}
            failures = port_trial.build_workspace_mods(root, names - helpers)
            if helpers:
                failures.update(port_check_fixtures.build(root, helpers))
            for row in report["cases"]:
                if failed := [n for n in row["packages"] if n in failures]:
                    row.update(status="blocked", reason="; ".join(f"{n}: {failures[n]}" for n in failed))
            report["built"] = sorted(names - failures.keys())
        args = copy(args)
        args.verify_actions = root / "mods"
    report.update(runtime=inputs(report, args), status="pending", replay=replay_args)

    def save():
        path.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    save()
    print(f"Action results: {path}", flush=True)
    for release in report["releases"]:
        if untested := release.get("untested"):
            why = ("swimming profiles lack a unique egg or reviewed water check" if getattr(args, "motion", False)
                   else "movement goals lack a reviewed carrier" if getattr(args, "movement", False)
                   else "breeding goals lack a reviewed carrier" if getattr(args, "breeding", False)
                   else "selected food predicates lack an adult feeding check")
            print(f"{release['package']}: {len(untested)} {why}. First missing: {untested[0]}")
    pending = sum(not (action or {}).get("scenarios") for release in report["releases"]
                  for action in release.get("actions", {}).values())
    runnable = [row for row in report["cases"] if row["status"] != "blocked"]
    with port_capacity.batch_workers(args, len(runnable), "native", root, default=1) as jobs:
        _run_cases(root, report, args, runnable, jobs, save)
    if pending:
        print(f"{pending} selected handlers have no linked server check. Review results.json.")
    if not report["cases"]:
        print("No matching server scenario to run.")
    if report["client"]:
        print("Separate client checks:", ", ".join(report["client"]))
    try:
        if changed := changed_inputs(report["runtime"], inputs(report, args)):
            raise ValueError("inputs changed during checks: " + ", ".join(changed))
    except (OSError, ValueError) as error:
        report.update(status="invalidated", reason=str(error))
        save()
        raise
    report["status"] = outcome(report)
    save()
    print(report["status"])
    return int(report["status"] != "server checks passed")


def _run_cases(root, report, args, runnable, jobs, save):
    if jobs == 1 or len(runnable) <= 1:
        for row in report["cases"]:
            if row["status"] != "blocked":
                run(root, row, args, report)
                save()
            show_case(row)
    else:
        for row in report["cases"]:
            if row["status"] == "blocked":
                show_case(row)
        io_lock = threading.Lock()

        def run_one(row, port):
            case_args = copy(args)
            case_args.port_number = port
            run(root, row, case_args, report)
            with io_lock:
                save()
                show_case(row)

        port_capacity.run_on_ports(runnable, jobs, args.port_number, 4, run_one)


def replay(args, report):
    """Record arguments as data. Never execute a command from saved results."""
    command = ["python", "-B", "scripts/port_batch.py", str(args.manifest), "--verify-actions"]
    if args.verify_actions is not None:
        command.append(str(args.verify_actions))
    command.extend(["--port-number", str(args.port_number), "--no-cache"])
    if family := report.get("family"):
        command.append("--" + family)
    if report.get("pack_boot"):
        command.append("--pack-boot")
        if report.get("require_resource_pack_fetch"):
            command.append("--require-resource-pack-fetch")
        if report.get("require_clean_served_pack"):
            command.append("--require-clean-served-pack")
        if report.get("asset_mode") == "packaged-only":
            command.append("--packaged-assets-only")
        elif report.get("asset_mode") == "pinned-sources-preflight":
            command.append("--pinned-asset-sources-only")
    for flag in ("bin_dir", "port_dir", "against", "select", "scenario", "with_package", "retry_from"):
        value = getattr(args, flag, None)
        for item in value if isinstance(value, list) else [value]:
            if item is not None:
                command.extend(["--" + flag.replace("_", "-"), str(item)])
    return command


def show_case(row):
    if row["status"] == "blocked":
        print(f"{row['scenario']} blocked ({row['reason']})")
        return
    count = f" ({len(examples)} species)" if (examples := examples_for(row)) else ""
    if "total_steps" in row:
        count = f" ({row['steps']}/{row['total_steps']} client steps passed)"
    elif "steps" in row:
        count = f" ({row['steps']} client steps)"
    totals = Counter(r["status"] for r in row.get("observations", ()))
    detail = ", ".join(f"{n} {k}" for k, n in sorted(totals.items()))
    suffix = f", actions: {detail}" if detail else ""
    print(f"{row['scenario']}{count} {row['status']} ({row.get('seconds', 0)}s){suffix}", flush=True)
    if failure := row.get("first"):
        if line := failure.get("line"):
            action = "" if failure["phase"] in ("client", "server") else "  " + failure.get("action", "shared")
            print(f"  {failure.get('source', row['directory'])} line {line}  {failure['phase']}{action}")
        if kind := failure.get("species"):
            print(f"  {kind} (isolate with --select {kind})")
        if previous := failure.get("previous"):
            print(f"  after {previous}")
        print(f"  {failure['step']}   {failure['reason']}", flush=True)
        for reply in dict.fromkeys(failure.get("replies", ())):
            print(f"  observed {reply}")


def inspect(path, limit, as_json):
    """Review existing evidence offline, including results written before scoped selection."""
    report = port_jar.decode(path.read_bytes(), path)[0]
    try:
        status = report["status"]
        if status == "server checks passed":
            status = outcome(report)
        elif status == "client checks passed" and (
                report.get("kind") != "client" or not report["cases"] or report.get("reason")
                or any(r["status"] != "passed" or not r.get("steps") or r["steps"] != r.get("total_steps")
                       for r in report["cases"])):
            status = "review"
        if as_json:
            print(json.dumps(dict(report, assessment=status), indent=2, sort_keys=True))
        else:
            print(f"Recorded {report['status']}. Assessment: {status}.")
            retry_scope(report)
            if report.get("reason"):
                print(report["reason"])
            for release in report["releases"]:
                if "requested" in release:
                    print(f"{release['package']}  {len(release['requested'])} requested, "
                          f"{len(release['excluded'])} outside scope")
                if missing := release.get("untested"):
                    print(f"{release['package']}  {len(missing)} untested: {', '.join(missing[:limit])}")
            rows = sorted(report["cases"], key=lambda r: r["status"] in ("cached", "passed"))
            for row in rows[:limit]:
                show_case(row)
            if report["client"]:
                print("Separate client checks:", ", ".join(report["client"][:limit]))
            if report.get("replay") and status != "server checks passed":
                print("Fresh replay arguments:", json.dumps(report["replay"]))
    except (KeyError, TypeError, AttributeError) as error:
        raise ValueError(f"{path}: expected action results") from error
    return int(status not in {"server checks passed", "client checks passed"})


def outcome(report):
    """A green scenario is evidence only for its own selection."""
    if any(c["status"] == "failed" for c in report["cases"]):
        return "failed"
    if not report["cases"] or any(c["status"] not in ("passed", "cached") for c in report["cases"]):
        return "review"
    for release in report["releases"]:
        if release.get("untested") or any(not (a or {}).get("scenarios") for a in release.get("actions", {}).values()):
            return "review"
    return "server checks passed"
