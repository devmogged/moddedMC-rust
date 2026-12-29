"""Find a mechanic, inspect a release, diagnose an importer run, or run a fail-fast verify loop."""

import argparse
from collections import Counter, defaultdict
import hashlib
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import zipfile

import port_audit
import port_context as context
from port_jar import safe_path, unique


def next_rows(args):
    heading, _, _ = context.port_info(args.mod)
    rows = context.checklist(heading)
    hits = context.select([r for r in rows if args.all or not r["checked"]], args.topic)
    end = args.offset + args.limit
    return dict(heading=heading, source="docs/MECHANICS.md", open=sum(not r["checked"] for r in rows),
                matches=len(hits), rows=[context.short(row) for row in hits[args.offset:end]],
                next_offset=end if end < len(hits) else None,
                next="Use slice with a quoted @key or a topic. Source order indicates no priority.")


def intake_rows(data, view):
    """Group declared needs by loader and ID without treating bundled names as proof."""
    releases = {row["sha256"]: row for row in data["releases"]}
    if view == "review":
        for item in data["rejected"]:
            yield dict(category="rejected", name=item["path"], reason=item["reason"])
        blocked = set(data["cycle_or_blocked"])
        for digest, row in releases.items():
            reasons = [row["review"]] if "review" in row else []
            if digest in blocked:
                reasons.append("cycle or blocked")
            if row.get("bundle_issues"):
                reasons.append("inspect bundle")
            if reasons:
                yield dict(category="release", name=row["filename"], port=row["port"], sha256=digest,
                           loaders=sorted(row["loaders"]), reasons=reasons,
                           bundle_issues=row.get("bundle_issues", [])[:2])
        for key, pins in data["shared_libraries"].items():
            yield dict(category="shared library", name=key, ports=sorted({releases[p]["port"] for p in pins}),
                       releases=len(pins))
        for digest in data["removed"]:
            yield dict(category="removed", sha256=digest)
        return

    groups, providers = defaultdict(set), defaultdict(list)
    for dep in data["missing_dependencies"]:
        groups[dep["loader"], dep["id"], dep["reason"]].add(dep["source"])
    for digest, row in releases.items():
        for lead in row.get("bundled", []):
            for mod in lead["ids"]:
                providers[lead["loader"], mod].append((digest, lead))
    for (loader, mod, reason), sources in sorted(groups.items(), key=lambda x: (-len(x[1]), x[0])):
        options = providers[loader, mod]
        # A consumer's own bundle is often the most useful place to inspect.
        options = sorted(options, key=lambda x: x[0] not in sources)
        yield dict(category=loader, name=mod, reason=reason, consumers=len(sources),
                   ports=sorted({releases[p]["port"] for p in sources}), bundled_count=len(options),
                   bundled=[dict(port=releases[p]["port"], sha256=p, member=lead["member"],
                                 environment=lead["environment"], consumer=p in sources,
                                 review=releases[p].get("review")) for p, lead in options[:3]])


def pack(args):
    """Page through a saved intake index without following paths from it or rescanning any JAR."""
    from port_jar import MAX_MEMBER, decode

    local = args.view in ("dependencies", "review")
    path = safe_path(Path(os.path.abspath(args.folder)) / ("work.json" if local else "plan.json"))
    with path.open("rb") as stream:
        raw = stream.read(MAX_MEMBER + 1)
    if len(raw) > MAX_MEMBER:
        raise ValueError("oversized pack index")
    data, _ = decode(raw, path)
    required = ("missing_dependencies", "rejected", "cycle_or_blocked") if local else ("shared", "failures", "splits")
    if (not isinstance(data, dict) or type(data.get("format")) is not int or data["format"] != 1 or
            (local and not isinstance(data.get("shared_libraries"), dict)) or
            not all(isinstance(data.get(key), list) for key in ("releases", *required))):
        raise ValueError(f"invalid importer index {path.name}")
    if local:
        rows = intake_rows(data, args.view)
    else:
        rows = data["releases"] if args.view in ("releases", "drift", "updates") else data[args.view]
    query = args.query.casefold()
    found, page = 0, []
    for row in rows:
        if not isinstance(row, dict):
            raise ValueError("invalid pack index row")
        if ((args.view == "drift" and not row["drift"]) or
                (args.view == "updates" and not row["previous_sha256"])):
            continue
        names = [row.get(key) or "" for key in ("name", "category", "port", "sha256", "group")]
        ports = row.get("ports", [])
        if not isinstance(ports, list) or not all(isinstance(v, str) for v in (*names, *ports)):
            raise ValueError("invalid pack index labels")
        matches = [port for port in ports if query in port.casefold()] if query else []
        if query and not matches and not any(query in value.casefold() for value in names):
            continue
        found += 1
        if found <= args.offset or len(page) == args.limit:
            continue
        item = dict(row)
        if "ports" in item:
            sample = list(dict.fromkeys(matches[:5] + ports[:5]))[:5]
            item.update(port_count=len(ports), ports=sample, omitted_ports=len(ports) - len(sample))
        if "impact" in item:
            impact = item["impact"]
            for key in ("native", "stock"):
                impact["omitted_" + key] = max(0, len(impact[key]) - 5)
                impact[key] = impact[key][:5]
        if len(json.dumps(item)) > 4096:
            item = dict(preview=json.dumps(item)[:1024], truncated=True)
        page.append(item)
    end = args.offset + len(page)
    result = dict(counts=data["counts"], view=args.view, matches=found, rows=page,
                  next_offset=end if end < found else None)
    if local:
        return dict(result, bundled_index=all("bundled" in row for row in data["releases"]),
                    scope="Local work.json only. Check all loader, side and version constraints. "
                          "Up to three direct bundle candidates per dependency. No dependency resolved by name.")
    return dict(result, intake_review=data["intake_review"], incomplete=data["incomplete"], splits=len(data["splits"]),
                scope="Saved static index. Review the full group and work.json or intake.lock.json before acting.")


def trusted_harness(path):
    harness = safe_path(Path(os.path.abspath(path)))
    if not harness.is_file() or not os.access(harness, os.X_OK):
        raise ValueError("supply the trusted moddedmc-harness executable")
    return harness


def draft_paired_fragments(args):
    """Read a separately pinned draft and emit expanded authoring fragments only."""
    from port_check_steps import paired_fragments
    from port_delta import DEFAULT_MAX_PLAN_BYTES, read_exact_receipt
    from port_jar import decode

    if args.limit != 5 or args.offset:
        raise ValueError("paired fragments always render the full ordered draft")
    path = Path(os.path.abspath(args.input))
    if path.suffix != ".json":
        raise ValueError("expected an explicit local paired fragment JSON draft")
    raw = read_exact_receipt(path.parent, path.name, expected_bytes=args.bytes,
                             expected_sha256=args.sha256, max_bytes=DEFAULT_MAX_PLAN_BYTES)
    candidate, _ = decode(raw, path)
    fragments = paired_fragments(candidate)
    return dict(ok=True, draft=True, admission=False, syntax_checked=False, gameplay="not_run",
                input_bytes=len(raw), input_raw_sha256=hashlib.sha256(raw).hexdigest(),
                fragments=fragments)


def check_selection(args):
    """Preflight authored links or explicit cases on the working tree without preparing a launch."""
    import native_batch
    import port_actions
    import port_checks
    import port_clients
    import port_screen_art

    heading, port, _ = context.port_info(args.mod)
    report = dict(port=port.name)
    sources = {}
    if args.topic:
        row, sources = context.mechanic_links(heading, port, args.topic)
        report["mechanic"] = context.short(row)
    for kind, names, pattern in (("scenarios", args.native, native_batch.CASE),
                                 ("client", args.stock, port_actions.CLIENT_SCENARIO)):
        for name in names:
            if not pattern.fullmatch(name):
                raise ValueError(f"expected a fixture name relative to tests/{kind} without .txt")
            sources.setdefault((kind, name), "explicit")
    if not args.topic and not sources:
        raise ValueError("supply one mechanic or explicit --native or --stock fixtures")

    kit = directory = None
    installed = []
    if args.mods_directory:
        directory = safe_path(Path(os.path.abspath(args.mods_directory)), directory=True)
        files = sorted(p for p in directory.iterdir() if p.suffix.lower() == ".mmc")
        if not files or any(not native_batch.MOD.fullmatch(p.name) for p in files):
            raise ValueError("expected a kit of named .mmc files")
        kit = report["packages"] = [p.name for p in files]
        installed = [p.stem for p in files]
        port_checks.boot_dependencies(directory, installed)

    cases, stock = [], []
    for (kind, name), source in sources.items():
        lane = "native" if kind == "scenarios" else "stock"
        case = dict(lane=lane, name=name, source=source)
        cases.append(case)
        try:
            case.update(context.fixture(kind, name, source))
            if not case.pop("exists"):
                case["issue"] = f"missing tests/{kind}/{name}.txt"
            elif problem := case.pop("kit_issue", None):
                case["issue"] = problem
            elif "v3_issue" in case and "runner" not in case:
                case["issue"] = case["v3_issue"]
            elif kit and (declared := case.get("declared_packages")) and kit != declared:
                case["issue"] = "Kit differs from the declared packages."
                case["missing"] = sorted(set(declared) - set(kit))
                case["extra"] = sorted(set(kit) - set(declared))
            if lane == "stock" and "issue" not in case:
                path = safe_path(context.ROOT / "tests/client" / (name + ".txt"))
                raw = path.read_bytes()
                lines = raw.decode("utf-8-sig").splitlines()
                setup = port_clients.setup_resources(lines)
                screens = port_screen_art.required_screens(lines)
                if screens:
                    case["required_screens"] = [f"{ns}:{key}" for ns, key in screens]
                    if kit:
                        port_screen_art.check_screens(screens, files)
                if not any(re.match(r"^\s*client(?:-step)?\s+", line) for line in lines):
                    case["issue"] = "A stock result requires a client or client-step interaction."
                    continue
                if any(re.search(r'"rig"\s*:\s*true\b', line) for line in lines if not line.lstrip().startswith("#")):
                    case["check_rigs"] = True
                stock.append(dict(scenario=name, sha256=hashlib.sha256(raw).hexdigest(), setup=setup,
                                  status="pending", case=case))
        except (OSError, RuntimeError, ValueError) as error:
            case["issue"] = str(error)[:800]
    for row, missing in port_clients.setup_packages(stock, installed, directory):
        case = row["case"]
        case["setup_leads"] = missing
        if kit:
            case["issue"] = "Check missing setup resources against the selected kit."
    if args.harness:
        port_clients.preflight_syntax([r for r in stock if r["status"] == "pending"], trusted_harness(args.harness))
    for row in stock:
        case = row["case"]
        if row["status"] == "blocked":
            case["issue"] = row["reason"][:800]
        elif args.harness:
            case["syntax_checked"] = True
        if not (kit or case.get("declared_packages")):
            case["needs_kit"] = True

    return group_checks(args, report, cases, kit)


def group_checks(args, report, cases, kit):
    """Suggest only complete, compatible selections. Never batch a guessed kit."""
    totals = Counter(case["lane"] for case in cases)
    groups = defaultdict(list)
    for case in cases:
        if "issue" in case or "standalone" in case or case.get("needs_kit"):
            continue
        packages = tuple(case.get("declared_packages") or kit)
        groups[case["lane"], case.get("runner", "stock"), packages].append(case)
    batches = []
    end = args.offset + args.limit
    page = cases[args.offset:end]
    for (lane, runner, packages), group in groups.items():
        shown = [case for case in group if case in page]
        if not shown:
            continue
        batch = dict(lane=lane, runner=runner, count=len(group), packages=list(packages))
        if runner == "pwsh-v2":
            batch["requires"] = "--pwsh PATH to trusted PowerShell 7. Check the full script before use."
        if lane == "stock" and not args.harness:
            batch["requires"] = "--harness PATH to trusted moddedmc-harness for parser preflight."
        if len(shown) < len(group):
            batch["omitted"] = len(group) - len(shown)
        if args.topic and len(group) == totals[lane] and all(case["source"] != "explicit" for case in group):
            batch["selection_args"] = ["--mechanic", args.mod, report["mechanic"]["key"]]
        elif len(shown) == len(group):
            batch["selection_args"] = [word for case in shown for word in ("--scenario", case["name"])]
        else:
            batch["review"] = "Collect every scenario in this group across pages before preparing the batch."
        batches.append(batch)
    report.update(selected=len(cases), issues=sum("issue" in case for case in cases),
                  unlinked=[lane for lane in ("native", "stock") if not totals[lane]],
                  batches=batches, batch_count=len(groups), needs_kit=sum(bool(c.get("needs_kit")) for c in cases),
                  standalone=sum("standalone" in c for c in cases),
                  unchecked_stock_syntax=sum(c["lane"] == "stock" and not c.get("syntax_checked")
                                             and "issue" not in c for c in cases),
                  omitted=len(cases) - len(page),
                  cases=page, next_offset=end if end < len(cases) else None,
                  scope="Working tree only. Verify every group, kit, asset and rig. Prepare on a clean commit.")
    report["blockers"] = port_audit.check_blockers(report)
    report["ok"] = not report["blockers"]
    if report["issues"]:
        index, case = next((i, c) for i, c in enumerate(cases) if "issue" in c)
        report["first_issue"] = dict(offset=index, lane=case["lane"], name=case["name"], issue=case["issue"])
    port_audit.measure("checks", report)
    return report


def slice_port(args):
    heading, port, mod = context.port_info(args.mod)
    rows = context.select(context.checklist(heading), args.topic)
    if (args.method and not args.owner or args.owner and not args.jar or
            (args.callers or args.offset) and not args.method):
        raise ValueError("--callers and --offset need --method, which needs --owner and --jar")
    if not args.topic and not args.owner:
        raise ValueError("supply a topic, a quoted @key from next, or --owner with --jar")
    if not args.topic:
        rows = []
    selected = rows if len(rows) == 1 else []
    text = args.topic if not args.topic.startswith("@") else ""
    if selected:
        text += " " + selected[0]["label"].split("](")[0]
    tokens = context.focus(text.strip() or args.owner.rsplit("/", 1)[-1])
    sources, handlers, bound, stale = context.local_links(port, selected)
    pin, generated = context.ownership(port)
    limit = args.limit
    report = dict(port=port.relative_to(context.ROOT).as_posix(), source="docs/MECHANICS.md",
                  matches=len(rows), rows=[context.short(row) for row in rows[:limit]])
    gaps = []
    if not rows:
        gaps.append("No checklist match selected. Record newly discovered behavior separately.")
    if len(rows) > 1:
        gaps.append("Multiple rows. Use one @key for its documented links.")
    if selected:
        notes = " ".join(selected[0].get("notes", []))
        if notes:
            report["note_tail"] = notes if len(notes) <= 480 else "... " + notes[-480:].partition(" ")[2]
    if handlers:
        report["local_hook_notes"] = handlers[:limit]
        gaps.append("Run --verify-actions to validate hook notes against this release.")
    if stale:
        gaps.append(f"{len(stale)} stale local links. First: {stale[0][:240]}")
    candidates = []
    if args.jar:
        import port_slice
        jar = safe_path(Path(os.path.abspath(args.jar)))
        java = report["java"] = port_slice.evidence(port, jar, tokens, handlers, pin, args)
        candidates = {target for method in java.get("methods", []) for target in method.get("sdk_candidates", [])}
        if java["lock"] != "matches":
            gaps.append("Release digest differs from the local lock or has no pin. Check version and dependencies.")
        if java["nested"]:
            gaps.append("Nested libraries need independent review.")
    else:
        gaps.append("Supply --jar PATH for static evidence from a verified release.")
    rust, calls, owned = context.rust_leads(port, tokens, bound, generated, limit)
    report["rust_search"] = rust
    if owned:
        report["linked_generated"] = owned[:limit]
    report["sdk_search"] = context.sdk_leads(tokens, calls, candidates, limit)
    report["checks"] = context.checks(tokens, port, mod, sources, limit)
    if args.harness:
        from importer_cohort import stock_syntax
        harness = trusted_harness(args.harness)
        clients = report["checks"]["client"]
        scenes = [safe_path(context.ROOT / "tests/client" / (item["name"] + ".txt"))
                  for item in clients["matches"] if item["exists"]]
        if scenes:
            try:
                stock_syntax(harness, scenes, context.ROOT)
            except (ValueError, subprocess.TimeoutExpired) as exc:
                clients["syntax_issue"] = str(exc)[:500]
                gaps.append("Stock parser rejected the selection or timed out. Check the reported fixture and harness.")
            else:
                clients["syntax_checked"] = len(scenes)
    for kind, tests in report["checks"].items():
        if not tests["linked"]:
            gaps.append(f"No direct {kind} link for this selection.")
        if tests["linked"] > limit:
            gaps.append(f"More {kind} links in the checklist or hook notes.")
        if any(not row["exists"] for row in tests["matches"]):
            gaps.append(f"A linked {kind} fixture is missing from the checkout.")
    if any(row.get("v3_issue") for row in report["checks"]["scenarios"]["matches"]):
        gaps.append("Inspect v3 syntax issues. Crash and datapack cases can require a different runner.")
    report["gaps"] = gaps
    report["scope"] = ("Static observations and search leads only. Verify dynamic dispatch, side effects, "
                       "refusals, persistence and actual client behavior. Leave generated files to the importer.")
    return report


def cell_observation(reason):
    """Interpret the testkit's last sample without treating a nearby carrier as the target."""
    match = re.search(r"No unique tracked ([a-z0-9_.-]+:[a-z0-9_./-]+) in requested cell: (\{.*)", reason[:800])
    if not match:
        return None
    try:
        data, _ = json.JSONDecoder(object_pairs_hook=unique).raw_decode(match[2])
        if data == {"level": False} and data["level"] is False:
            return dict(carrier=match[1], finding="no client level")
        cell = data["cell"]
        loaded, count, nearest = data["chunk_loaded"], data["matches"], data["nearest_of_type"]
        if (not re.fullmatch(r"-?\d{1,10},\s*-?\d{1,10},\s*-?\d{1,10}", cell)
                or type(loaded) is not bool or type(count) is not int or count < 0):
            return None
        target = list(map(int, cell.split(",")))
        info = dict(carrier=match[1], requested=target, chunk_loaded=loaded, matches=count)
        if nearest is not None:
            if (not isinstance(nearest, list) or len(nearest) != 3 or
                    not all(type(v) in (int, float) and math.isfinite(v) and abs(v) < 2**31 for v in nearest)):
                return None
            position = list(map(math.floor, nearest))
            delta = [a - b for a, b in zip(position, target)]
            info.update(nearest_of_type=nearest, nearest_cell=position, cell_delta=delta)
        if not loaded:
            finding = "requested chunk unloaded"
        elif count > 1:
            finding = "multiple carriers in cell"
        elif count:
            finding = "one match at final sample, check timing"
        elif nearest is None:
            finding = "no tracked carrier of this type"
        elif max(map(abs, delta)) == 1:
            finding = "nearest carrier in adjacent cell"
        elif any(delta):
            finding = "nearest carrier several cells away"
        else:
            finding = "nearest position and tracked cell disagree"
        return dict(info, finding=finding)
    except (KeyError, ValueError, TypeError, RecursionError, OverflowError):
        return None


def prior_stock(root, digest, spec, case, first):
    """Look for missing observations only in the matching run of an older stock claim."""
    import importer_cohort as cohort
    import port_clients
    task = spec["id"]
    state = cohort.read_json(safe_path(root / "run/importer-cohorts" / digest / task / "state.json"))
    if "scenarios" in spec:
        reports = state.get("reports", [])
        if case not in spec["scenarios"] or len(reports) != len(spec["scenarios"]):
            return {}
        report = reports[spec["scenarios"].index(case)]
    else:
        if case != spec["scenario"]:
            return {}
        report = state.get("report", {})
    trial = root / "cache/importer-cohorts" / digest / task
    scene = root / "tests/client" / (case + ".txt")
    return port_clients.prior_context(trial, report.get("run"), scene, first)


def claim(root, name, task, sha256=None):
    import importer_cohort as cohort
    identity = re.fullmatch("[a-f0-9]{64}", name)
    path = (root / "run/importer-cohorts" / name / "plan.json" if identity else Path(os.path.abspath(name)))
    plan = cohort.read_json(safe_path(path), sha256)
    digest = cohort.digest_obj(plan)
    if identity and digest != name:
        raise ValueError("cohort directory does not match its recorded plan")
    status = cohort.status(plan, root)
    if task and task not in status["tasks"]:
        raise ValueError("unknown task in this cohort")
    return plan, digest, status


def diagnose(args):
    def checkout(folder, default):
        return safe_path(Path(os.path.abspath(folder)), directory=True) if folder else default

    root = checkout(getattr(args, "root", None), context.ROOT)
    plan, digest, status = claim(root, args.plan, args.task, args.sha256)
    prior = defaultdict(list)
    comparison = {}
    if getattr(args, "compare_with", None):
        other = checkout(args.compare_root, root)
        previous, key, recorded = claim(other, args.compare_with, args.compare_task)
        if key == digest and other == root:
            raise ValueError("choose a different claim for comparison")
        comparison = dict(compare_with=key, prior_revision=previous["revision"], prior_status=recorded["status"])
        for spec in previous["tasks"]:
            if args.compare_task and spec["id"] != args.compare_task:
                continue
            task = recorded["tasks"][spec["id"]]
            if task["status"] != "failed" or task["kind"] not in ("native", "stock"):
                continue
            for first in [task.get("first") or {}, *task.get("other_failures", [])]:
                if case := first.get("case") or spec.get("scenario"):
                    prior[task["kind"], case].append((other, key, previous["revision"], spec, task, first))
    elif getattr(args, "compare_root", None) or getattr(args, "compare_task", None):
        raise ValueError("--compare-root and --compare-task require --compare-with")
    findings, count = [], 0
    specs = {task["id"]: task for task in plan["tasks"]}
    for name, task in status["tasks"].items():
        if args.task and name != args.task:
            continue
        if task["status"] == "passed":
            continue
        details = [task.get("first") or {}, *task.get("other_failures", [])]
        for first in details:
            count += 1
            if count <= args.offset or len(findings) >= args.limit:
                continue
            entry = dict(task=name, kind=task["kind"], status=task["status"])
            for key in ("run_s", "queue_s", "after", "exit"):
                if key in task:
                    entry[key] = task[key]
            entry["receipt"] = f"run/importer-cohorts/{digest}/{name}/state.json"
            reason = first.get("reason") or task.get("reason")
            case = first.get("case") or specs[name].get("scenario")
            captured = first
            if reason or first:
                if task["kind"] == "stock" and first and "console" not in first and "launcher_signal" not in first:
                    first = {**prior_stock(root, digest, specs[name], case, first), **first}
                group = port_audit.failure_group(first or reason, task["status"])
                signal = first.get("launcher_signal")
                if signal in port_audit.LAUNCH_ERRORS:
                    entry["launcher_signal"] = signal
                    group = port_audit.failure_group(signal, task["status"])
                entry.update(group=group, advice=port_audit.HINTS[group])
                if reason:
                    entry["reason"] = str(reason)[:400]
                    if group == "entity" and (cell := cell_observation(str(reason))):
                        entry["cell"] = cell
                        entry["advice"] = "Check spawn, motion and tracking. The nearest carrier may be a different entity."
            if case:
                entry["case"] = str(case)[:160]
            if comparison and task["status"] == "failed" and task["kind"] in ("native", "stock"):
                import port_failure
                matches = prior[task["kind"], case]
                if len(matches) == 1:
                    current = (root, digest, plan["revision"], specs[name], task, captured)
                    entry["comparison"] = port_failure.compare(current, matches[0], case)
                else:
                    entry["comparison"] = dict(unavailable="No matching failed case." if not matches else
                                               "Multiple matching failed cases. Supply --compare-task.")
            for key in ("source", "line", "previous", "step"):
                if key in first:
                    entry[key] = str(first[key])[:300]
            if first.get("replies"):
                entry["observed"] = [str(line)[:240] for line in first["replies"][-3:]]
            if task["kind"] == "native" and first:
                import port_failure
                entry.update(port_failure.explain(root, digest, specs[name], plan["revision"], first))
            if isinstance(first.get("console"), dict):
                entry["console"] = {k: v for k, v in first["console"].items()
                                    if k in ("line", "output_lines", "boot") and type(v) is int}
                if entry["console"].get("output_lines") == 0:
                    query = first.get("previous", "")
                    if query.startswith("cmd execute if loaded "):
                        entry["advice"] = ("No marker was emitted. Verify each required chunk after forceload "
                                           "and tick advancement before moving the player. Keep the full loaded check.")
                    elif "OnGround:" in query or "Pos:[" in query:
                        entry["advice"] = ("Read TestClient Pos and OnGround after teleport and check support "
                                           "at the destination before the action. Keep the exact position assertion.")
                    elif query.startswith("cmd execute "):
                        import port_failure
                        if task["kind"] == "stock":
                            entry.update(port_failure.stock_conditions(root, case, task, first))
                        entry["advice"] = ("The command returned no marker. Probe the individual conditions "
                                           "at the same tick before changing the combined assertion.")
            if task.get("unresolved"):
                entry["unresolved_cases"] = len(task["unresolved"])
            findings.append(entry)
    return dict(**comparison, plan=digest, revision=plan["revision"], status=status["status"],
                findings=count, details=findings,
                scope="Recorded evidence only. Check the original claim and revision before any retry.")


def guide(args):
    path = safe_path(context.ROOT / "docs/PORT-IMPORT.md")
    lines = path.read_text(encoding="utf-8-sig").splitlines()
    headings = [(n, line.lstrip("# ")) for n, line in enumerate(lines) if line.startswith("##")]
    terms = context.focus(args.topic)
    ranked = sorted((-context.score(terms, title), i) for i, (_, title) in enumerate(headings))
    matches = [i for score, i in ranked if score < 0]
    if not matches:
        raise ValueError("no matching guide heading in docs/PORT-IMPORT.md")
    i = matches[0]
    start = headings[i][0] + args.offset
    stop = headings[i + 1][0] if i + 1 < len(headings) else len(lines)
    if start >= stop:
        raise ValueError("offset beyond the selected section")
    return dict(source="docs/PORT-IMPORT.md", line=start + 1, section=headings[i][1],
                excerpt="\n".join(lines[start:min(start + 25, stop)])[:4000],
                related=[dict(line=headings[j][0] + 1, title=headings[j][1]) for j in matches[1:args.limit + 1]])


def stock_inputs(args):
    import port_stock_inputs as stock
    runtime_inputs = (args.runtime_manifest, args.runtime_manifest_sha256, args.runtime_pf_emi_mirror)
    closure_inputs = (args.runtime_source_head, args.runtime_standalone_log, args.runtime_linked_log)
    capability_inputs = (getattr(args, "capability_jdk", None), getattr(args, "capability_jdk_archive", None))
    capability_output = getattr(args, "verify_linux_client_capabilities", None)
    if capability_output is not None:
        if (any(value is not None for value in (*runtime_inputs, *closure_inputs, args.archive, args.archive_sha256,
                args.modal_volume, args.modal_profile, args.modal_remote_path, args.drive_id, args.archive_url)) or not all(capability_inputs)):
            raise ValueError("Linux client capability check requires only the explicit local JDK, original archive and private output")
        return stock.verify_linux_stock_client_capabilities(args.gradle_home, *capability_inputs, capability_output)
    if any(value is not None for value in capability_inputs):
        raise ValueError("Linux client capability inputs require --verify-linux-client-capabilities")
    if args.verify_runtime_closure is not None:
        if (args.runtime_manifest is not None or args.runtime_pf_emi_mirror is not None or
                any(value is not None for value in (args.archive, args.archive_sha256, args.modal_volume,
                    args.modal_profile, args.modal_remote_path, args.drive_id, args.archive_url))):
            raise ValueError("runtime closure verification cannot use staging or recovery inputs")
        if not args.runtime_manifest_sha256 or not all(closure_inputs):
            raise ValueError("runtime closure requires its reviewed manifest pin, exact source revision and both actual logs")
        return stock.verify_restored_runtime(args.gradle_home, args.verify_runtime_closure,
            args.runtime_standalone_log, args.runtime_linked_log,
            manifest_sha256=args.runtime_manifest_sha256, source_head=args.runtime_source_head)
    if any(value is not None for value in closure_inputs):
        raise ValueError("runtime closure inputs require --verify-runtime-closure")
    if args.stage_runtime_archive is not None:
        if any(value is not None for value in (args.archive, args.archive_sha256, args.modal_volume,
                                               args.modal_profile, args.modal_remote_path, args.drive_id, args.archive_url)):
            raise ValueError("local runtime staging cannot use game archive or remote source options")
        if not all(runtime_inputs):
            raise ValueError("runtime staging requires the reviewed manifest, its SHA-256 and exact PF-EMI mirror")
        report = stock.verify_worker(args.gradle_home)
        report.update(stock.stage_runtime_archive(args.gradle_home, args.runtime_pf_emi_mirror,
                                                   args.runtime_manifest, args.runtime_manifest_sha256,
                                                   args.stage_runtime_archive))
        report["wrapper_present"] = True
        return report
    if any(value is not None for value in runtime_inputs):
        raise ValueError("runtime staging inputs require --stage-runtime-archive")
    if args.export_assets:
        report = stock.stage(args.gradle_home, args.export_assets, assets_only=True)
        report["next"] = "Keep parts private. Use --restore-assets DIR only on an authorized isolated worker."
        return report
    if args.stage_to:
        report = stock.stage(args.gradle_home, args.stage_to)
        report["staged_game_files"] = True
    elif args.backup_to_modal:
        report = stock.backup_to_modal_volume(
            args.gradle_home,
            volume=args.modal_volume or os.environ.get("MMC_STOCK_MODAL_VOLUME", "").strip() or stock.DEFAULT_MODAL_STOCK_VOLUME,
            profile=args.modal_profile or (os.environ.get("MMC_STOCK_MODAL_PROFILE", "").strip() or None),
            remote_path=args.modal_remote_path or os.environ.get("MMC_STOCK_MODAL_REMOTE_PATH", "").strip() or stock.DEFAULT_MODAL_STOCK_REMOTE_PATH,
        )
        return report
    elif args.auto_recover:
        report = stock.auto_recover(
            args.gradle_home,
            archive_path=args.archive or (os.environ.get("MMC_STOCK_ASSETS_ARCHIVE", "").strip() or None),
            modal_volume=args.modal_volume or (os.environ.get("MMC_STOCK_MODAL_VOLUME", "").strip() or None),
            modal_profile=args.modal_profile or (os.environ.get("MMC_STOCK_MODAL_PROFILE", "").strip() or None),
            modal_remote_path=args.modal_remote_path or os.environ.get("MMC_STOCK_MODAL_REMOTE_PATH", "").strip() or stock.DEFAULT_MODAL_STOCK_REMOTE_PATH,
            drive_id=args.drive_id or (os.environ.get("MMC_STOCK_ASSETS_DRIVE_ID", "").strip() or None),
            url=args.archive_url or (os.environ.get("MMC_STOCK_ASSETS_URL", "").strip() or None),
            expected_sha256=args.archive_sha256 or (os.environ.get("MMC_STOCK_ASSETS_SHA256", "").strip() or None),
            parts_dir=os.environ.get("MMC_STOCK_ASSETS_PARTS_DIR", "").strip() or None,
        )
    else:
        report = stock.inspect(args.gradle_home, restore=args.restore_assets)
        report["wrapper_present"] = stock.wrapper_present(args.gradle_home)
    if report["client_verified"] and report["required_parts"] and not report["changed"]:
        report["next"] = "Supply the listed private parts and rerun with --restore-assets DIR or --auto-recover."
    elif report["missing"] or report["changed"]:
        report["next"] = "Restore the exact files from a verified private source."
    else:
        report["next"] = "Verify the isolated wrapper and offline verifyStockRuntimeArtifacts before stock gameplay."
    return report



CRATE_NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$")


def _parse_crates(raw_list):
    crates = []
    for entry in raw_list or []:
        for part in entry.split(","):
            name = part.strip()
            if not name:
                continue
            if not CRATE_NAME_RE.match(name):
                raise ValueError(f"invalid crate name: {name!r}")
            crates.append(name)
    return list(dict.fromkeys(crates))


def _tail_text(text, max_lines=40, max_chars=2400):
    lines = [line for line in text.splitlines() if line.strip()]
    if not lines:
        return ""
    clipped = "\n".join(lines[-max_lines:])
    return clipped[-max_chars:]


_FMT_FAILURE_REPORT_MAX_BYTES = 64 << 10


def _fmt_failure_report(stdout, stderr):
    """Retain exact formatter output only when both complete streams fit."""
    streams = {"stdout": stdout, "stderr": stderr}
    report = dict(byte_limit=_FMT_FAILURE_REPORT_MAX_BYTES, complete=False, truncated=None)
    for name, raw in streams.items():
        report[name] = (dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest())
                        if isinstance(raw, bytes) else dict(bytes=None, sha256=None))
    if not all(isinstance(raw, bytes) for raw in streams.values()):
        report["reason"] = "raw_capture_unavailable"
        return report
    report["truncated"] = sum(len(raw) for raw in streams.values()) > _FMT_FAILURE_REPORT_MAX_BYTES
    if report["truncated"]:
        report["reason"] = "byte_limit"
        return report
    try:
        text = {name: raw.decode("utf-8", errors="strict") for name, raw in streams.items()}
    except UnicodeDecodeError:
        report["reason"] = "not_utf8"
        return report
    for name, value in text.items():
        report[name]["text"] = value
    report.update(complete=True, encoding="utf-8")
    return report


def _run_verify_stage(name, cmd, cwd, *, expected_checks=None):
    start = time.monotonic()
    # Formatter receipts need original bytes, including line endings and ANSI
    # escapes. All other stage capture remains unchanged.
    proc = subprocess.run(cmd, cwd=cwd, capture_output=True, text=name != "fmt-check", check=False)
    elapsed = round(time.monotonic() - start, 3)
    result = dict(stage=name, ok=proc.returncode == 0, exit_code=proc.returncode,
                  elapsed_s=elapsed, cmd=cmd)
    if name in ("checks", "checks-after-pack"):
        try:
            report = json.loads(proc.stdout)
        except ValueError:
            report = None
        result["blockers"] = port_audit.check_blockers(report)
        if expected_checks is not None and (not isinstance(report, dict) or report.get("selected") != expected_checks):
            result["blockers"]["selection_mismatch"] = "Paired preflight did not report every explicit selected case."
        if result["blockers"]:
            result["ok"] = False
        if isinstance(report, dict) and "first_issue" in report:
            result["first_issue"] = report["first_issue"]
    if proc.returncode != 0:
        err, out = proc.stderr, proc.stdout
        if name == "fmt-check":
            result["fmt_report"] = _fmt_failure_report(out, err)
            # Only the legacy display tails may replace invalid UTF-8.
            err = err.decode("utf-8", errors="replace") if isinstance(err, bytes) else err if isinstance(err, str) else ""
            out = out.decode("utf-8", errors="replace") if isinstance(out, bytes) else out if isinstance(out, str) else ""
        err_tail = _tail_text(err)
        out_tail = _tail_text(out)
        if err_tail:
            result["stderr_tail"] = err_tail
        if out_tail:
            result["stdout_tail"] = out_tail
    return result


def _paired_harness(harness, digest):
    import native_batch

    path = trusted_harness(harness)
    if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest) or native_batch.sha(path) != digest:
        raise ValueError("paired fixture harness SHA-256 differs")
    return path


def _paired_fixture_pins(revision, names):
    import native_batch
    from importer_cohort import tracked

    return {name: native_batch.sha(tracked(context.ROOT, revision, name)) for name in names}


def _paired_kit_options(args, crates):
    values = tuple(getattr(args, name, None) for name in
                   ("paired_kit_output", "paired_harness_sha256", "paired_source_revision",
                    "paired_source_tree", "paired_engine_gitlink"))
    if not any(value is not None for value in values):
        return None
    import native_batch
    import pack_mod
    import port_actions

    if (not all(value is not None for value in values) or not args.strict or not args.pack
            or args.fast or args.fmt or args.test_filter or args.native or args.out_dir or not args.preflight):
        raise ValueError("paired kit requires strict pack, all explicit pins and preflight; no mutable out-dir or native plan")
    preflight = list(args.preflight)
    if (not preflight[0] or preflight[0].startswith("-") or len(preflight[1:]) % 2):
        raise ValueError("paired kit preflight needs a mod and explicit --native/--stock/--harness pairs")
    cases = {"--native": [], "--stock": [], "--harness": []}
    for flag, value in zip(preflight[1::2], preflight[2::2], strict=True):
        if flag not in cases or not value or value.startswith("-"):
            raise ValueError("paired kit preflight accepts only explicit --native, --stock and --harness")
        cases[flag].append(value)
    if (not cases["--native"] or not cases["--stock"] or len(cases["--harness"]) != 1
            or len(cases["--native"]) != len(set(cases["--native"]))
            or len(cases["--stock"]) != len(set(cases["--stock"]))
            or any(not native_batch.CASE.fullmatch(name) for name in cases["--native"])
            or any(not port_actions.CLIENT_SCENARIO.fullmatch(name) for name in cases["--stock"])):
        raise ValueError("paired kit needs both distinct explicit Native and Stock fixtures and one pinned harness")
    harness = _paired_harness(cases["--harness"][0], args.paired_harness_sha256)
    preflight[preflight.index("--harness") + 1] = str(harness)
    selected = pack_mod.postbuild_crates(crates)
    source = pack_mod.postbuild_source_identity(context.ROOT, selected, args.paired_source_revision,
                                                 args.paired_source_tree, args.paired_engine_gitlink)
    kit = pack_mod.postbuild_destination(context.ROOT, args.paired_kit_output)
    names = [*("tests/scenarios/" + name + ".txt" for name in cases["--native"]),
             *("tests/client/" + name + ".txt" for name in cases["--stock"])]
    fixtures = _paired_fixture_pins(source["revision"], names)
    return dict(kit=kit, source=source, crates=selected, preflight=preflight, harness=harness,
                harness_sha256=args.paired_harness_sha256, expected_cases=len(names), fixtures=fixtures)


def verify(args):
    """Run an ordered fail-fast verification loop (fmt -> check -> clippy -> test -> pack -> native)."""
    do_fmt = args.fmt
    do_fmt_check = args.fmt_check
    do_check = args.check
    do_clippy = args.clippy
    do_test = args.test
    do_pack = args.pack
    if args.fast:
        if not do_fmt_check:
            do_fmt = True
        do_check = True
        do_test = True
        do_pack = True
    if args.strict:
        if do_fmt:
            raise ValueError("pass either --fmt/--fast or --fmt-check/--strict, not both")
        do_fmt_check = True
        do_check = True
        do_clippy = True
        do_test = True
    if do_fmt and do_fmt_check:
        raise ValueError("pass either --fmt or --fmt-check, not both")

    crates = _parse_crates(args.crates)
    needs_crates = any((do_fmt, do_fmt_check, do_check, do_clippy, do_test, do_pack))
    if needs_crates and not crates:
        raise ValueError("expected at least one crate via --crates/-c")

    paired = _paired_kit_options(args, crates)
    pkg_args = [arg for crate in crates for arg in ("-p", crate)]
    stages = []
    if do_fmt:
        stages.append(("fmt", ["cargo", "fmt", *pkg_args]))
    elif do_fmt_check:
        stages.append(("fmt-check", ["cargo", "fmt", *pkg_args, "--", "--check"]))
    if do_check:
        stages.append(("check", ["cargo", "check", "--tests", *pkg_args]))
    if do_clippy:
        stages.append(("clippy", ["cargo", "clippy", "--all-targets", *pkg_args, "--", "-D", "warnings"]))
    if do_test:
        test_cmd = ["cargo", "test", *pkg_args]
        if args.test_filter:
            test_cmd.extend(["--", args.test_filter])
        stages.append(("test", test_cmd))
    if do_pack:
        pack_cmd = [sys.executable, "-B", str(context.ROOT / "scripts/pack_mod.py"),
                    "-c", ",".join(crates), "--profile", args.profile]
        if paired:
            source = paired["source"]
            pack_cmd.extend(["--postbuild-kit", str(paired["kit"]),
                             "--postbuild-source-revision", source["revision"], "--postbuild-source-tree", source["tree"],
                             "--postbuild-engine-gitlink", source["engine_gitlink"]])
        elif args.out_dir:
            pack_cmd.extend(["--out-dir", str(args.out_dir)])
        stages.append(("pack", pack_cmd))

    plan_path = None
    plan_digest = None
    if args.native:
        plan_path = safe_path(args.native)
        if not plan_path.is_file():
            raise ValueError(f"native cohort plan not found: {plan_path}")
        from importer_cohort import read_pinned_json
        _, plan_digest = read_pinned_json(plan_path)
        stages.append(("native", [sys.executable, "-B", str(context.ROOT / "scripts/port_batch.py"),
                                  "--run-cohort", str(plan_path), "--sha256", plan_digest]))

    if not stages:
        raise ValueError("select at least one stage (--fast, --strict, --fmt, --fmt-check, --check, --clippy, --test, --pack, or --native)")

    if args.preflight is not None:
        if not args.preflight:
            raise ValueError("put checks MOD arguments after --preflight")
        check_args = paired["preflight"] if paired else args.preflight
        checks = [sys.executable, "-B", str(context.ROOT / "scripts/mmc_port.py"), "checks", *check_args]
        stages.insert(0, ("checks", checks))
        if paired:
            stages.append(("checks-after-pack", [*checks, "--mods-directory", str(paired["kit"] / "mods")]))

    t0 = time.monotonic()
    results = []
    failed_stage = None
    postbuild = None
    for name, cmd in stages:
        if paired and name in ("checks", "checks-after-pack"):
            try:
                _paired_harness(paired["harness"], paired["harness_sha256"])
                if _paired_fixture_pins(paired["source"]["revision"], paired["fixtures"]) != paired["fixtures"]:
                    raise ValueError("paired fixture pins changed")
            except (OSError, ValueError, subprocess.SubprocessError) as exc:
                stage_result = dict(stage=name, ok=False, exit_code=None, elapsed_s=0, cmd=cmd, error=str(exc)[:512])
            else:
                stage_result = _run_verify_stage(name, cmd, context.ROOT, expected_checks=paired["expected_cases"])
                try:
                    _paired_harness(paired["harness"], paired["harness_sha256"])
                    if _paired_fixture_pins(paired["source"]["revision"], paired["fixtures"]) != paired["fixtures"]:
                        raise ValueError("paired fixture pins changed during checks")
                except (OSError, ValueError, subprocess.SubprocessError) as exc:
                    stage_result["ok"] = False
                    stage_result["paired_input_error"] = str(exc)[:512]
        else:
            stage_result = _run_verify_stage(name, cmd, context.ROOT)
        if paired and (name == "checks-after-pack" or name == "pack" and stage_result["ok"]):
            import pack_mod

            try:
                current = pack_mod.verify_postbuild_kit(context.ROOT, paired["kit"], paired["crates"],
                                                        args.profile, paired["source"])
                if postbuild is not None and current != postbuild:
                    raise ValueError("postbuild package or manifest changed during paired checks")
                postbuild = current
                stage_result["postbuild_kit"] = dict(manifest=current["manifest"], sha256=current["manifest_sha256"])
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile) as exc:
                postbuild = None
                stage_result["ok"] = False
                stage_result["postbuild_error"] = str(exc)[:512]
        if not stage_result["ok"] and name == "native" and plan_path is not None:
            try:
                diag_args = argparse.Namespace(
                    plan=str(plan_path), sha256=plan_digest, task=None, root=None,
                    compare_with=None, compare_root=None, compare_task=None,
                    limit=args.limit, offset=0,
                )
                stage_result["diagnosis"] = diagnose(diag_args)
            except (ValueError, OSError, KeyError, TypeError, RuntimeError) as exc:
                stage_result["diagnosis_error"] = str(exc)[:512]
        results.append(stage_result)
        if not stage_result["ok"]:
            failed_stage = name
            break

    total_elapsed = round(time.monotonic() - t0, 3)
    report = dict(
        ok=failed_stage is None,
        crates=crates,
        profile=args.profile,
        failed_stage=failed_stage,
        total_elapsed_s=total_elapsed,
        stages=results,
    )
    if paired:
        report["paired_checks"] = dict(fixtures=paired["fixtures"], harness_sha256=paired["harness_sha256"],
                                       expected_cases=paired["expected_cases"])
        report["postbuild_kit"] = postbuild
    return report

def main(argv=None):
    raw_argv = sys.argv[1:] if argv is None else list(argv)
    if raw_argv[:1] == ["queue"]:
        import port_queue
        return port_queue.main(raw_argv[1:])
    if raw_argv[:1] == ["preflight"]:
        import port_preflight
        return port_preflight.main(raw_argv[1:])
    if raw_argv[:1] == ["sweep"]:
        import port_sweep
        return port_sweep.main(raw_argv[1:])
    if raw_argv[:1] == ["modal"]:
        import modal_proxy
        return modal_proxy.main(raw_argv[1:])
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(required=True)
    for name, function, summary in (
            ("pack", pack, "inspect a saved intake plan by port, release or shared gap"),
            ("next", next_rows, "list open checklist entries and stable keys"),
            ("slice", slice_port, "find local evidence and optional JAR method details"),
            ("checks", check_selection, "preflight exact linked or explicitly named fixtures"),
            ("paired-fragments", draft_paired_fragments, "draft explicit paired marker and clock fragments, not preflight"),
            ("stock-inputs", stock_inputs, "verify pinned Minecraft inputs before preparing a stock cohort"),
            ("diagnose", diagnose, "explain a cohort claim without replay"),
            ("guide", guide, "read one matching importer guide section"),
            ("verify", verify, "run a fail-fast fmt, check, clippy, test, pack and native loop")):
        sub = commands.add_parser(name, help=summary, allow_abbrev=False)
        sub.set_defaults(run=function)
        sub.add_argument("--limit", type=int, default=5, help="matches per section (1..12)")
        sub.add_argument("--offset", type=int, default=0, help="skip matches, method operations or guide lines")
        if name in ("next", "slice", "checks"):
            sub.add_argument("mod", help="port directory name, mod ID or exact checklist heading")
            sub.add_argument("topic", nargs="?", default="", help="quoted topic or @key")
        if name == "pack":
            sub.add_argument("folder", type=Path, help="local intake for review and dependencies, otherwise --plan output")
            sub.add_argument("query", nargs="?", default="", help="filter by port, SHA-256 or shared work")
            sub.add_argument("--view", default="releases",
                             choices=("releases", "shared", "drift", "updates", "failures", "splits",
                                      "dependencies", "review"))
        elif name == "stock-inputs":
            sub.add_argument("--gradle-home", required=True, type=Path, help="explicit source Gradle home")
            mode = sub.add_mutually_exclusive_group()
            mode.add_argument("--stage-to", type=Path, help="copy only verified game inputs into a new private directory")
            mode.add_argument("--export-assets", type=Path, help="write verified object parts into a new private directory")
            mode.add_argument("--restore-assets", type=Path, help="fill missing objects from local private parts")
            mode.add_argument("--auto-recover", action="store_true",
                              help="idempotently verify or auto-recover stock assets from pinned archive/Modal/Drive/env")
            mode.add_argument("--backup-to-modal", action="store_true",
                              help="verify local stock assets and upload pinned archive to a private Modal Volume")
            mode.add_argument("--stage-runtime-archive", type=Path,
                              help="stage one separate reviewed private Gradle code-cache tar without uploading")
            mode.add_argument("--verify-runtime-closure", type=Path,
                              help="read-only verify original runtime artifact logs and exact files in this Stock checkout")
            mode.add_argument("--verify-linux-client-capabilities", type=Path,
                              help="actual local Linux EGL/Narrator prerequisites in a new private output, no game")
            sub.add_argument("--capability-jdk", type=Path, help="exact installed local original Java 25 JDK")
            sub.add_argument("--capability-jdk-archive", type=Path, help="exact original already verified private JDK archive")
            sub.add_argument("--runtime-source-head", help="exact current checked out Stock source revision")
            sub.add_argument("--runtime-standalone-log", type=Path, help="actual standalone offline runtime artifact task stdout")
            sub.add_argument("--runtime-linked-log", type=Path, help="actual linked offline runtime artifact task stdout")
            sub.add_argument("--runtime-manifest", type=Path, help="reviewed fixed runtime code file inventory")
            sub.add_argument("--runtime-manifest-sha256", help="exact separate SHA-256 of the approved runtime manifest")
            sub.add_argument("--runtime-pf-emi-mirror", type=Path, help="exact private two-file PF-EMI mirror")
            sub.add_argument("--archive", type=Path, default=None, help="local verified stock-assets archive (.tar.gz/.zip)")
            sub.add_argument("--archive-sha256", default=None, help="pinned SHA-256 checksum for stock-assets archive")
            sub.add_argument("--modal-volume", default=None, help="private Modal Volume name for Drive-free stock backup/recovery")
            sub.add_argument("--modal-profile", default=None, help="Modal profile name in ~/.modal.toml for stock volume")
            sub.add_argument("--modal-remote-path", default=None, help="archive path inside the Modal Volume")
            sub.add_argument("--drive-id", default=None, help="Google Drive file ID for pinned stock-assets archive")
            sub.add_argument("--archive-url", default=None, help="HTTPS URL for pinned stock-assets archive")
        elif name == "next":
            sub.add_argument("--all", action="store_true", help="include checked entries")
        elif name == "checks":
            sub.add_argument("--native", action="append", default=[], help="include a named Native fixture")
            sub.add_argument("--stock", action="append", default=[], help="include a named client fixture")
            sub.add_argument("--mods-directory", type=Path, help="compare a local kit and check package dependencies")
            sub.add_argument("--harness", type=Path, help="trusted moddedmc-harness for stock parser preflight")
        elif name == "paired-fragments":
            sub.add_argument("input", type=Path, help="explicit reviewed paired fragment JSON draft")
            sub.add_argument("--bytes", type=int, required=True, help="independently pinned raw draft byte count")
            sub.add_argument("--sha256", required=True, help="independently pinned raw draft SHA-256")
        elif name == "slice":
            sub.add_argument("--jar", type=Path, help="verified local release")
            sub.add_argument("--harness", type=Path, help="trusted moddedmc-harness to parse displayed client fixtures")
            sub.add_argument("--owner", help="unique class name or internal class path")
            sub.add_argument("--method", help="exact method name or name and JVM descriptor")
            sub.add_argument("--callers", action="store_true", help="also trace incoming edges across the JAR")
        elif name == "diagnose":
            sub.add_argument("plan", help="path to a cohort JSON file or 64-character claim ID")
            sub.add_argument("--sha256", help="expected digest of the supplied plan file")
            sub.add_argument("--task", help="one recorded task ID")
            sub.add_argument("--root", type=Path, help="checkout containing the current claim")
            sub.add_argument("--compare-with", help="prior claim ID or plan for comparison by case")
            sub.add_argument("--compare-root", type=Path, help="other checkout containing the prior claim")
            sub.add_argument("--compare-task", help="restrict the prior claim to one task")
        elif name == "guide":
            sub.add_argument("topic", help="heading keywords")
        elif name == "verify":
            sub.add_argument("--preflight", nargs=argparse.REMAINDER,
                             help="run checks before all stages, put checks MOD arguments last")
            sub.add_argument("--paired-kit-output", type=Path, help="new exclusive postbuild kit with paired before/after checks")
            sub.add_argument("--paired-harness-sha256", help="exact trusted harness for paired fixture syntax checks")
            sub.add_argument("--paired-source-revision", help="exact selected source commit")
            sub.add_argument("--paired-source-tree", help="exact selected source tree")
            sub.add_argument("--paired-engine-gitlink", help="exact selected engine gitlink, not nested engine custody")
            sub.add_argument("-c", "--crates", action="append", default=[],
                             help="comma-separated or repeated crate names to verify")
            sub.add_argument("--fast", action="store_true",
                             help="inner-loop preset: --fmt --check --test --pack (profile dev-pack)")
            sub.add_argument("--strict", action="store_true",
                             help="qualification preset: --fmt-check --check --clippy --test")
            sub.add_argument("--fmt", action="store_true", help="auto-format crates with cargo fmt")
            sub.add_argument("--fmt-check", action="store_true", help="verify formatting with cargo fmt --check")
            sub.add_argument("--check", action="store_true", help="run cargo check --tests before clippy")
            sub.add_argument("--clippy", action="store_true", help="run cargo clippy --all-targets -D warnings")
            sub.add_argument("--test", action="store_true", help="run cargo test for all listed crates")
            sub.add_argument("--test-filter", help="optional test name filter passed to cargo test")
            sub.add_argument("--pack", action="store_true", help="batch-pack all listed crates in one pack_mod.py call")
            sub.add_argument("--profile", default="dev-pack", choices=("dev-pack", "pack"),
                             help="Cargo profile for --pack (default: dev-pack for fast inner loop)")
            sub.add_argument("-o", "--out-dir", type=Path, help="optional output directory forwarded to pack_mod.py")
            sub.add_argument("--native", type=Path,
                             help="cohort plan JSON to execute via port_batch.py with inline diagnose on failure")
    args = parser.parse_args(argv)
    if not 1 <= args.limit <= 12 or args.offset < 0:
        parser.error("expected --limit 1..12 and nonnegative --offset")
    try:
        report = args.run(args)
        if args.run is stock_inputs:
            port_audit.measure("stock-inputs", report)
            if (report["missing"] or report["changed"] or report.get("wrapper_present") is False
                    or report.get("status") == "linux_client_capability_failed"):
                port_audit.emit("rejected", group="stock-inputs")
                print(json.dumps(report, indent=2))
                return 1
        print(json.dumps(report, indent=2, allow_nan=False))
        return 0 if report.get("ok", True) else 1
    except (ValueError, OSError, KeyError, TypeError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile) as exc:
        if args.run is stock_inputs:
            port_audit.emit("rejected", group="stock-inputs")
        parser.exit(1, f"mmc_port: {str(exc)[:1024]}\n")


if __name__ == "__main__":
    if sys.argv[1:2] == ["slice"]:
        mode = "callers" if "--callers" in sys.argv else "method" if "--method" in sys.argv else "slice"
        sys.exit(port_audit.run(main, mode))
    if sys.argv[1:2] in (["next"], ["checks"], ["stock-inputs"], ["verify"]):
        sys.exit(port_audit.run(main, sys.argv[1]))
    sys.exit(main())
