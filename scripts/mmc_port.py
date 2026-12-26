"""Find a mechanic, inspect a release, or diagnose an existing importer run. Read only."""

import argparse
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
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
        harness = safe_path(Path(os.path.abspath(args.harness)))
        if not harness.is_file() or not os.access(harness, os.X_OK):
            raise ValueError("supply the trusted moddedmc-harness executable")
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


def diagnose(args):
    import importer_cohort as cohort
    root = context.ROOT
    identity = re.fullmatch("[a-f0-9]{64}", args.plan)
    path = (root / "run/importer-cohorts" / args.plan / "plan.json" if identity
            else Path(os.path.abspath(args.plan)))
    plan = cohort.read_json(safe_path(path), args.sha256)
    digest = cohort.digest_obj(plan)
    if identity and digest != args.plan:
        raise ValueError("cohort directory does not match its recorded plan")
    status = cohort.status(plan, root)
    if args.task and args.task not in status["tasks"]:
        raise ValueError("unknown task in this cohort")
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
            if task.get("unresolved"):
                entry["unresolved_cases"] = len(task["unresolved"])
            findings.append(entry)
    return dict(plan=digest, revision=plan["revision"], status=status["status"],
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


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(required=True)
    for name, function, summary in (
            ("next", next_rows, "list open checklist entries and stable keys"),
            ("slice", slice_port, "find local evidence and optional JAR method details"),
            ("diagnose", diagnose, "explain a cohort claim without replay"),
            ("guide", guide, "read one matching importer guide section")):
        sub = commands.add_parser(name, help=summary, allow_abbrev=False)
        sub.set_defaults(run=function)
        sub.add_argument("--limit", type=int, default=5, help="matches per section (1..12)")
        sub.add_argument("--offset", type=int, default=0, help="skip matches, method operations or guide lines")
        if name in ("next", "slice"):
            sub.add_argument("mod", help="port directory name, mod ID or exact checklist heading")
            sub.add_argument("topic", nargs="?", default="", help="quoted topic or @key")
        if name == "next":
            sub.add_argument("--all", action="store_true", help="include checked entries")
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
        elif name == "guide":
            sub.add_argument("topic", help="heading keywords")
    args = parser.parse_args(argv)
    if not 1 <= args.limit <= 12 or args.offset < 0:
        parser.error("expected --limit 1..12 and nonnegative --offset")
    try:
        report = args.run(args)
        print(json.dumps(report, indent=2, allow_nan=False))
        return 0
    except (ValueError, OSError, KeyError, TypeError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile) as exc:
        parser.exit(1, f"mmc_port: {str(exc)[:1024]}\n")


if __name__ == "__main__":
    if sys.argv[1:2] == ["slice"]:
        mode = "callers" if "--callers" in sys.argv else "method" if "--method" in sys.argv else "slice"
        sys.exit(port_audit.run(main, mode))
    if sys.argv[1:2] == ["next"]:
        sys.exit(port_audit.run(main, "next"))
    sys.exit(main())
