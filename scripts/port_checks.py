"""Select reviewed gameplay checks and run them against explicit native packages."""

import hashlib
import json
import re
import tempfile
import time
from collections import defaultdict
from pathlib import Path

import port_actions
import port_hooks
import port_jar
import port_probe
import port_server
import port_trial

COMMAND_SPECIES = re.compile(r'(?:moddedmc:\{mob:"|moddedmc goals |summon |type=)([\w.-]+:[\w./-]+)')


def fixture(name):
    """Never take a filesystem path or an executable command from a release."""
    if not re.fullmatch(r"[a-z0-9_-]+", name):
        raise ValueError(f"invalid scenario name {name!r}")
    path = port_jar.safe_path(port_actions.TESTS / "scenarios" / f"{name}.txt")
    if not path.is_file():
        raise ValueError(f"missing scenario {path}")
    return path


def packages(path):
    names = set()
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        words = line.split()
        if not words or words[0].lower() != "mods":
            continue
        for value in words[1:]:
            match = re.fullmatch(r"target/mods/([a-z][a-z0-9_-]{0,62})\.mmc", value.replace("\\", "/"))
            if not match or not port_jar.identifier(match[1]):
                raise ValueError(f"{path.name}: expected named target/mods packages, got {value!r}")
            names.add(match[1])
    if not names:
        raise ValueError(f"{path.name}: no explicit native packages")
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


def generated(entries, patterns, support, family):
    """Select actions from reviewed rules, factoring in changes to upstream dependencies."""
    import port_diet_checks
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
        expected = {k for k, roles in chosen.items() if family != "diets" or "food" in roles}
        release = dict(package=package, jar=row["jar"], sha256=row["sha256"],
                       untested=sorted(expected - examples.keys()))
        releases.append(release)
        if "changes" in row:
            release.update(against_sha256=row["changes"]["previous_sha256"])
            if family in ("movement", "entities"):
                # Spawns and movement can change through helpers outside the registration method.
                release["recheck"] = sorted(chosen) if release["against_sha256"] != row["sha256"] else []
            else:
                release["changed"] = row[family]["changed"]
        if patterns:
            selected = port_diet_checks.filter_cases(examples, patterns, matched)
        else:
            affected = set(release.get("recheck", release.get("changed", examples)))
            selected = {k: v for k, v in examples.items() if k in affected}
        if selected:
            raw = checks.scenario(package, selected)
            cases.append(dict(scenario=f"{name}-{package}", sha256=hashlib.sha256(raw).hexdigest(),
                              packages=sorted({package, *support}), status="pending", subject=package,
                              **{name: selected}))
    if missing := set(patterns) - matched:
        raise ValueError(f"no reviewed {name} check matched {min(missing)!r}")
    return dict(releases=releases, cases=cases, client=[])


def select(entries, args):
    for package in args.with_package:
        if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package) or not port_jar.identifier(package):
            raise ValueError(f"invalid support package {package!r}")
    for family in families():
        if getattr(args, family, False):
            return generated(entries, args.select, args.with_package, family)
    by_case = defaultdict(set)
    releases, clients = [], set()
    if args.scenario:
        if any("against" in e for e in entries):
            raise ValueError("use current releases for explicit --scenario checks")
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
        if args.scenario:
            continue
        release["actions"] = actions(row, bool(args.select))
        if "changes" in row:
            release["against_sha256"] = row["changes"]["previous_sha256"]
            release["impact"] = row["changes"]["impact"]
        for binding in release["actions"].values():
            if binding:
                clients.update(binding.get("client", []))
                for scenario in binding.get("scenarios", []):
                    by_case[scenario].add(name)
    for name in args.scenario:
        by_case.setdefault(name, set())
    references = {row["package"] for row in releases}
    cases = []
    for name, owners in sorted(by_case.items()):
        path = fixture(name)
        required = packages(path)
        if not owners <= required or not required & references:
            raise ValueError(f"{name}: scenario does not load its subject package")
        cases.append(dict(scenario=name, sha256=port_server.digest(path),
                          packages=sorted(required | set(args.with_package)), status="pending"))
    return dict(releases=releases, cases=cases, client=sorted(clients))


def first_failure(log, error, species=None):
    previous = step = ""
    replies = []
    context = {}
    if log.exists():
        with log.open(encoding="utf-8", errors="replace") as lines:
            for line in lines:
                if line.startswith("> "):
                    previous, step = step, line[2:].strip()[:240]
                    if species:
                        for kind in COMMAND_SPECIES.findall(line):
                            if kind in species:
                                context["species"] = kind
                                break
                    replies.clear()
                elif line.startswith("  observed: "):
                    replies.append(line[12:].strip()[:240])
                elif line.startswith("  FAIL:"):
                    return dict(previous=previous, step=step, reason=line.strip()[:300], replies=replies[-3:], **context)
    return dict(step=step, reason=str(error)[:400], **context)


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


def run(root, row, args, report):
    directory = Path(tempfile.mkdtemp(prefix="run-", dir=root))
    (directory / "mods").mkdir()
    log = directory / "scenario.log"
    row.update(directory=directory.name, hashes={})
    start = time.monotonic()
    try:
        for name in row["packages"]:
            row["hashes"][name] = port_probe.stage_package(name, directory, args.verify_actions, None)
            if row["hashes"][name] != report["runtime"]["packages"][name]:
                raise ValueError(f"{name} changed before {row['scenario']}")
        for _, module, _, key in families().values():
            if key not in row:
                continue
            scenario = directory / f"{key}.txt"
            scenario.write_bytes(module.scenario(row["subject"], row[key]))
            break
        else:
            scenario = fixture(row["scenario"])
        if port_server.digest(scenario) != row["sha256"] or packages(scenario) - row["hashes"].keys():
            raise ValueError(f"{scenario.name} changed during selection")
        jars = [r["jar"] for r in report["releases"]]
        port_trial.build_and_run(directory, [], scenario, args, jars, reuse=not args.no_cache, fail_fast=True)
        if port_server.digest(scenario) != row["sha256"]:
            raise ValueError(f"{scenario.name} changed during check")
        row.update(result(log, row["hashes"]))
    except (OSError, ValueError, RuntimeError) as error:
        row.update(status="failed", first=first_failure(log, error, examples_for(row)))
    row["seconds"] = round(time.monotonic() - start, 2)


def examples_for(row):
    return next((row[name] for _, _, _, name in families().values() if name in row), None)


def inputs(report, args):
    if not report["cases"]:
        return {}
    for release in report["releases"]:
        if port_server.digest(Path(release["jar"])) != release["sha256"]:
            raise ValueError(f"{release['jar']} changed during checks")
    names = sorted({n for row in report["cases"] for n in row["packages"]})
    return dict(binaries={p.name: port_server.digest(p) for p in port_trial.binaries(args)},
                harness=port_server.digest(port_trial.ROOT / "scripts/scenario.ps1"),
                packages={n: port_server.digest(port_jar.safe_path(args.verify_actions / f"{n}.mmc")) for n in names})


def verify(entries, args):
    report = select(entries, args)
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="actions-", dir=parent))
    path = root / "results.json"
    report.update(runtime=inputs(report, args), status="pending")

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
            print(f"{release['package']}: {len(untested)} {why}.")
    pending = sum(not (action or {}).get("scenarios") for release in report["releases"]
                  for action in release.get("actions", {}).values())
    for row in report["cases"]:
        run(root, row, args, report)
        save()
        examples = examples_for(row)
        count = f" ({len(examples)} species)" if examples else ""
        print(f"{row['scenario']}{count} {row['status']} ({row['seconds']}s)", flush=True)
        if failure := row.get("first"):
            if kind := failure.get("species"):
                print(f"  {kind} (retry with --select {kind})", flush=True)
            print(f"  {failure['step']}   {failure['reason']}", flush=True)
            for reply in dict.fromkeys(failure.get("replies", ())):
                print(f"  observed {reply}")
    if pending:
        print(f"{pending} selected handlers have no linked server check. Review results.json.")
    if not report["cases"]:
        print("No matching server scenario to run.")
    if report["client"]:
        print("Separate client checks:", ", ".join(report["client"]))
    try:
        if inputs(report, args) != report["runtime"]:
            raise ValueError("runtime or packages changed during checks")
    except (OSError, ValueError) as error:
        report.update(status="invalidated", reason=str(error))
        save()
        raise
    report["status"] = ("failed" if any(c["status"] == "failed" for c in report["cases"])
                        else "review" if pending or not report["cases"] else "server checks passed")
    save()
    print(report["status"])
    return int(report["status"] != "server checks passed")
