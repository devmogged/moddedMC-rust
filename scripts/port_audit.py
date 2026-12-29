"""Local importer timings and failure groups. Never replay a receipt or authorize a pass."""

import argparse
from collections import Counter, defaultdict
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import re
import sys
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
MODES = ("prepare-native", "prepare-stock", "run-cohort", "verify-actions", "verify-client",
         "verify-art", "render-locked-json-settings", "render-locked-machine-results",
         "render-locked-native-machine-envelopes", "render-locked-native-pose-rows",
         "render-locked-saved-banks", "render-locked-native-screen-slots",
         "render-locked-boolean-variants",
         "render-locked-native-stack-limits",
         "render-locked-native-machine-owner-unions", "render-locked-native-armor-components", "initial-modules",
         "render-locked-native-item-fuel-defaults",
         "modules", "plan", "hooks", "verify-installed", "verify",
         "verify-items", "verify-mobs", "verify-targets", "verify-blocks", "verify-worldgen",
         "verify-states", "verify-tags", "verify-filters", "verify-recipes", "batch", "suite")
PREVIEWS = ("modules-preview", "initial-modules-preview", "render-locked-json-settings-preview",
            "render-locked-native-item-fuel-defaults-preview",
            "render-locked-machine-results-preview",
            "render-locked-native-machine-envelopes-preview", "render-locked-native-pose-rows-preview",
            "render-locked-saved-banks-preview", "render-locked-native-screen-slots-preview",
            "render-locked-boolean-variants-preview",
            "render-locked-native-stack-limits-preview",
            "render-locked-native-machine-owner-unions-preview", "render-locked-native-armor-components-preview")
LINK_ERRORS = ("NoSuchMethodError", "NoSuchFieldError", "NoClassDefFoundError", "AbstractMethodError",
               "IncompatibleClassChangeError", "UnsupportedClassVersionError", "IllegalAccessError")
JAVA_LAUNCH_ERRORS = (*LINK_ERRORS, "OutOfMemoryError")
LAUNCH_ERRORS = (*JAVA_LAUNCH_ERRORS, "MissingEGL", "MissingFlite")
MODES_EXTRA = ("prepare-native-run", "prepare-stock-run", "next", "slice", "method", "callers", "checks",
               "intake", "intake-plan", "stock-inputs", *PREVIEWS)
MEASURES = {
    "stock-inputs": ("objects_verified", "missing", "changed"),
    "checks": ("selected", "issues", "standalone", "needs_kit", "unchecked_stock_syntax"),
    "plan": ("planned", "drift"),
    "intake-plan": ("planned", "failed", "reduced", "drift", "rejected", "alternatives",
                    "settings_drafts", "settings_fields", "goal_drafts"),
}
HINTS = {
    "stock-inputs": "Run mmc_port.py stock-inputs --gradle-home HOME. Restore the pinned files before a stock build.",
    "linkage": "Inspect the launcher exception and check testkit classes, Companion and dependency versions before rerunning.",
    "client-memory": "Inspect JVM heap and process memory pressure in the failed client run.",
    "disconnect": "Check launcher.log and client exit before interpreting the last step as a gameplay failure.",
    "readiness": "Inspect launcher.log and the client exit before retrying. No gameplay assertion ran at this boot.",
    "registration": "Inspect the actual registration failure and any exact observed duplicate block ID in the current boot. Check both registration owners before retrying; code 2 alone does not identify the registry or cause.",
    "stock-graphics": "The retained first-boot launcher reports a failed forced OpenGL EGL load. Verify the exact EGL/Mesa dependency and real authenticated Xvfb software-renderer context before retrying; do not widen the readiness timeout.",
    "stock-narrator": "The exact strict render assertion and retained launcher report failed native Flite loading. Verify the signed versioned runtime library and actual Linux Narrator initialization before repeating Stock; keep the strict render assertion.",
    "reply-timeout": "Check the client thread, launcher and last reply before changing the deadline.",
    "inventory": "Compare the observed slot, count and menu generation with the previous action.",
    "terrain": "Check visible sections, missing chunks and the camera before adjusting a timeout.",
    "entity": "Check the carrier, selector cell, nearest position and tracking range.",
    "slot": "Inspect the active container and slot layout before clicking.",
    "parser": "Validate the edited fixture with the matching runner before launching.",
    "checkout": "Check the clean revision and engine pin in this checkout.",
    "companion": "Verify the offline Companion build with --prepare-stock --build-companion in a new draft. Keep the original pins.",
    "inputs": "Compare the planned digests and exact package set with the kit. Restore the inputs or prepare a new plan.",
    "artifact": "Check the missing file, offline cache or kit before starting another build.",
    "claimed": "Use --status on the original plan and reconcile its receipts.",
    "admission": "Inspect the rejected inputs or failed prerequisite before retrying.",
    "assertion": "Compare the observed replies with the fixture step before retrying.",
    "runner": "Inspect the task receipt and launcher stderr.",
}
_current = None


def emit(event, **fields):
    if _current is None:
        return
    try:
        directory = ROOT / "run/importer-audit"
        if directory.parent.is_symlink() or directory.is_symlink() or directory.resolve() != directory:
            raise OSError("redirected audit directory")
        directory.mkdir(parents=True, exist_ok=True)
        now = time.time()
        path = directory / (datetime.fromtimestamp(now, timezone.utc).date().isoformat() + ".jsonl")
        if path.is_symlink() or path.exists() and not path.is_file():
            raise OSError("invalid audit file")
        row = dict(v=1, id=_current, at=now, event=event, **fields)
        # One append per event so concurrent CLI invocations can share a checkout.
        raw = (json.dumps(row, separators=(",", ":")) + "\n").encode()
        flags = os.O_WRONLY | os.O_APPEND | os.O_CREAT | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
        fd = os.open(path, flags, 0o600)
        try:
            if os.write(fd, raw) != len(raw):
                raise OSError("short audit write")
        finally:
            os.close(fd)
    except (OSError, ValueError, TypeError, RuntimeError) as error:
        print(f"Importer audit unavailable ({type(error).__name__})", file=sys.stderr)


def run(main, tool):
    """Wrap CLI entry points only. Preserve stdout, exceptions and exit status."""
    global _current
    args = sys.argv[1:]
    if any(x in args for x in ("--audit", "--status", "--capacity", "--results", "--help", "-h", "--prune")):
        return main()
    import port_capacity
    flags = {x.partition("=")[0] for x in args}
    mode = next((name for name in MODES if "--" + name in flags), tool)
    if tool == "intake" and mode == "plan":
        mode = "intake-plan"
    if mode.startswith("prepare-") and "--run" in args:
        mode += "-run"
    if mode in ("modules", "initial-modules", "render-locked-json-settings",
                "render-locked-native-item-fuel-defaults",
                "render-locked-machine-results",
                "render-locked-native-machine-envelopes", "render-locked-native-pose-rows",
                "render-locked-saved-banks", "render-locked-native-screen-slots",
                "render-locked-boolean-variants",
                "render-locked-native-stack-limits",
                "render-locked-native-machine-owner-unions", "render-locked-native-armor-components") and "--write" not in args:
        mode += "-preview"
    try:
        resources = port_capacity.snapshot(ROOT)
    except (OSError, ValueError, RuntimeError, OverflowError):
        resources = {}
    _current = uuid.uuid4().hex
    started = time.monotonic()
    emit("start", mode=mode, pid=os.getpid(), **resources)
    code = 1
    try:
        result = main()
        code = result if isinstance(result, int) else int(result is not None)
        return result
    except SystemExit as exc:
        code = exc.code if isinstance(exc.code, int) else int(exc.code is not None)
        raise
    except KeyboardInterrupt:
        code = 130
        raise
    finally:
        emit("end", exit=code, elapsed_s=round(time.monotonic() - started, 3))
        _current = None


def check_blockers(report):
    """Use full-selection counts, including when a pinned checkout predates the CLI exit gate."""
    if not isinstance(report, dict) or any(type(report.get(k)) is not int or report[k] < 0
                                          for k in MEASURES["checks"]):
        return {"invalid": "Expected the complete mmc_port.py checks count fields."}
    blockers = {}
    if not report["selected"]:
        blockers["empty"] = "No linked fixtures. Supply --native NAME or --stock NAME, or add the missing links."
    if report["issues"]:
        blockers["issues"] = "Fix the reported cases or check an independent selection by exact name."
    if report["needs_kit"]:
        blockers["needs_kit"] = "Supply --mods-directory KIT or declare exact fixture packages."
    if report["standalone"]:
        blockers["standalone"] = "Run standalone cases separately from the cohort."
    if report["unchecked_stock_syntax"]:
        blockers["unchecked_stock_syntax"] = "Pass --harness PATH to parse the selected stock fixtures."
    if not blockers and report.get("ok", True) is not True:
        blockers["rejected"] = "Importer preflight did not pass."
    return blockers


def measure(mode, report):
    """Only record counts. Inputs, class names and evidence stay in their own reports."""
    emit("counts", mode=mode, counts={name: report.get(name, 0) for name in MEASURES[mode]})


def module_exit(rows, write):
    """Mark only successfully computed previews. An arbitrary exit 1 is not enough."""
    pending = 0 if write else sum(len(row["changes"]) for row in rows)
    if pending:
        emit("preview", changes=pending)
    return int(bool(pending))


def failure_group(detail, status):
    signal = detail.get("launcher_signal") if isinstance(detail, dict) else detail
    if signal == "MissingEGL":
        return "stock-graphics"
    if signal == "MissingFlite":
        return "stock-narrator"
    if isinstance(detail, FileNotFoundError):
        return "artifact"
    reason = detail.get("reason", "") if isinstance(detail, dict) else detail
    if isinstance(reason, str) and re.match(
        r"(?:FAIL: )?moddedmc: [a-z0-9][a-z0-9_.-]{0,63} failed to register \(code -?[0-9]{1,10}\)", reason
    ):
        return "registration"
    if isinstance(detail, dict):
        detail = " ".join(str(detail.get(field, "")) for field in ("launcher_signal", "reason", "step", "replies"))
    text = str(detail).lower()
    if "input hash mismatch" in text and "moddedmc-companion-" in text:
        return "companion"
    for group, patterns in (
        ("stock-inputs", ("stock game inputs incomplete", "offline gradle cache is missing", "stock wrapper is missing")),
        ("client-memory", ("outofmemoryerror",)),
        ("linkage", tuple(name.lower() for name in LINK_ERRORS)),
        ("readiness", ("client launcher exited before readiness", "client readiness deadline exceeded")),
        ("disconnect", ("client disconnected before replying",)),
        ("reply-timeout", ("client reply deadline exceeded",)),
        ("claimed", ("already claimed",)),
        ("checkout", ("checkout is dirty", "checkout revision", "engine pin")),
        ("companion", ("companion pin changed", "companion preparation failed", "missing companion jar",
                       "different companion", "missing actual companion receipt")),
        ("inputs", ("input hash mismatch", "package set mismatch", "unreviewed or changed plan")),
        ("artifact", ("no such file", "cache is missing", "invalid or empty kit")),
        ("parser", ("regex parse error", "unsupported capsule", "parser preflight", "unsupported strict",
                    "unknown bot-await", "requires an earlier botstart", "unsupported python assertion")),
        ("inventory", ("expected bot slot", "expect inventory")),
        ("terrain", ("wait_chunks", "terrain did not become ready")),
        ("entity", ("entity_bounds", "not tracked by the client", "no unique tracked")),
        ("slot", ("slot is not active",)),
        ("assertion", ("fail:", "assertion:", "did not match")),
    ):
        if any(pattern in text for pattern in patterns):
            return group
    return "admission" if status == "blocked" else "runner"


def failure_fields(row, state):
    first = state.get("first") or state.get("report", {}).get("first") or {}
    if not isinstance(first, dict):
        first = {}
    group = failure_group(first or state.get("reason"), state["status"])
    fields = dict(group=group)
    case = first.get("case") or row.get("scenario")
    step = first.get("step")
    if isinstance(case, str) and isinstance(step, str) and case and step:
        # Keep the broad step signature stable across revisions and changing observations.
        key = json.dumps([row["kind"], case, step, group])
        fields["signature"] = hashlib.sha256(key.encode()).hexdigest()[:16]
        reason, replies = first.get("reason"), first.get("replies", [])
        if (state["status"] == "failed" and isinstance(reason, str) and reason
                and isinstance(replies, list) and all(isinstance(reply, str) for reply in replies)):
            observed = json.dumps([key, reason, replies, first.get("launcher_signal")])
            fields.update(evidence=hashlib.sha256(observed.encode()).hexdigest(), has_replies=bool(replies))
    if type(first.get("line")) is int:
        fields["line"] = first["line"]
    return fields


def task(plan_id, revision, row, state):
    if _current is None or state["status"] in ("running", "eligible"):
        return
    status = state["status"]
    fields = dict(plan=plan_id, revision=revision, kind=row["kind"], task=row["id"], status=status)
    if "dispatched" in state and "eligible" in state:
        fields.update(queue_s=round(max(0, state["dispatched"] - state["eligible"]), 3),
                      run_s=round(max(0, state["at"] - state["dispatched"]), 3))
    if type(state.get("peak_jobs")) is int:
        fields["peak_jobs"] = state["peak_jobs"]
    if status != "passed":
        fields.update(failure_fields(row, state))
    emit("task", **fields)


def coverage(intervals):
    end = total = 0
    for a, b in sorted(intervals):
        total += max(0, b - max(end, a))
        end = max(end, b)
    return round(total, 3)


def recorded_evidence(row, roots):
    if row["status"] != "failed":
        return None
    fields = row
    if "evidence" not in row and row["root"]:
        # Older logs contain only the step signature. Read the matching local claim, never a path in a receipt.
        from importer_cohort import digest_obj, read_json
        from port_jar import safe_path
        folder = roots[row["root"] - 1] / "run/importer-cohorts" / row["plan"]
        try:
            plan = read_json(safe_path(folder / "plan.json"))
            if digest_obj(plan) != row["plan"] or plan["revision"] != row["revision"]:
                return None
            spec, = (t for t in plan["tasks"] if t["id"] == row["task"])
            state = read_json(safe_path(folder / row["task"] / "state.json"))
            if spec["kind"] != row["kind"] or state["status"] != row["status"]:
                return None
            fields = failure_fields(spec, state)
            if any(fields.get(key) != row.get(key) for key in ("signature", "group", "line")):
                return None
        except (OSError, ValueError, TypeError, KeyError, AttributeError, RuntimeError, OverflowError):
            return None
    value = fields.get("evidence")
    if isinstance(value, str) and re.fullmatch("[a-f0-9]{64}", value) and type(fields.get("has_replies")) is bool:
        return value, fields["has_replies"]


def repeat_reports(groups, roots):
    """Rank by later task durations. Compare recorded errors and replies, independent of input identity."""
    def reference(row):
        return {k: row[k] for k in ("root", "plan", "revision", "task", "group", "line", "signature")
                if row.get(k) is not None}

    ranked = []
    for rows in groups.values():
        if len(rows) > 1:
            rows.sort(key=lambda r: (r["at"], r["id"], r["task"]))
            ranked.append((sum(r.get("run_s", 0) for r in rows[1:]), rows))
    reports = []
    for seconds, rows in sorted(ranked, key=lambda pair: pair[0], reverse=True)[:10]:
        prior, latest = rows[-2:]
        comparison = "unavailable"
        if evidence := recorded_evidence(latest, roots):
            for candidate in reversed(rows[:-1]):
                observed = recorded_evidence(candidate, roots)
                if observed == evidence:
                    prior = candidate
                    comparison = "same_reason_and_replies" if evidence[1] else "same_reason_no_replies"
                    break
                if comparison == "unavailable" and observed:
                    prior = candidate
                    comparison = "different_evidence"
        advice = HINTS[latest["group"]]
        if comparison == "unavailable":
            advice = "Inspect both claims with mmc_port.py diagnose PLAN --task TASK before interpreting a repeated step."
        elif comparison == "same_reason_no_replies" and latest["group"] == "assertion":
            if latest["kind"] == "stock":
                advice = "Compare cmd/probe result.output in both report.json files and the relevant boot's console log."
            else:
                advice = "Check both case logs for bot errors and missing output. Run any diagnostic probe separately."
        elif comparison == "same_reason_and_replies":
            advice += " Check both package digests and the preceding action before another build."
        reports.append(dict(count=len(rows), after_first_run_s=round(seconds, 3), latest=reference(latest),
                            compare_with=reference(prior), comparison=comparison, advice=advice))
    return reports


def summarize(files, since, until, *, roots=()):
    starts, ends, tasks, rejected = {}, {}, {}, {}
    previews, measurements = {}, {}
    sources = {root / "run/importer-audit": n for n, root in enumerate(roots, 1)}
    invalid = 0
    for path in files:
        if path.is_symlink() or not path.is_file():
            continue
        with path.open("rb") as stream:
            while raw := stream.readline(8192):
                if not raw.endswith(b"\n"):
                    while raw and not raw.endswith(b"\n"):
                        raw = stream.readline(8192)
                    invalid += 1
                    continue
                try:
                    row = json.loads(raw)
                    if type(row["at"]) in (float, int) and math.isfinite(row["at"]) and row["at"] >= until:
                        continue
                    if row["v"] != 1 or not math.isfinite(row["at"]) or not re.fullmatch("[a-f0-9]{32}", row["id"]):
                        raise ValueError
                    key = row["id"]
                    if row["event"] == "start" and row["mode"] in MODES + MODES_EXTRA:
                        starts[key] = row
                    elif row["event"] == "end" and type(row["exit"]) is int:
                        ends[key] = row
                    elif row["event"] == "preview" and type(row["changes"]) is int and row["changes"] > 0:
                        previews[key] = row
                    elif row["event"] == "counts":
                        values = row["counts"]
                        if (not isinstance(values, dict) or values.keys() != set(MEASURES[row["mode"]])
                                or not all(type(v) is int and 0 <= v < 2**63 for v in values.values())):
                            raise ValueError
                        measurements[key] = row
                    elif row["event"] == "rejected" and row["group"] in HINTS:
                        if since <= row["at"] < until:
                            rejected[key] = row["group"]
                    elif row["event"] == "task" and since <= row["at"] < until:
                        if (row["kind"] not in ("native", "stock", "modules", "check")
                                or row["status"] not in ("passed", "blocked", "failed", "interrupted")
                                or not re.fullmatch("[a-z][a-z0-9_-]{0,79}", row["task"])
                                or not re.fullmatch("[a-f0-9]{64}", row["plan"])
                                or not re.fullmatch("[a-f0-9]{40}", row["revision"])
                                or not all(0 <= row.get(k, 0) <= 365 * 86400 for k in ("queue_s", "run_s"))
                                or "line" in row and type(row["line"]) is not int
                                or "group" in row and row["group"] not in HINTS
                                or "signature" in row and ("group" not in row
                                                           or not re.fullmatch("[a-f0-9]{16}", row["signature"]))):
                            raise ValueError
                        row["root"] = sources.get(path.parent)
                        tasks[key, row["task"]] = row
                    elif row["event"] != "task":
                        raise ValueError
                except (KeyError, TypeError, ValueError, OverflowError, RecursionError):
                    invalid += 1
    modes, outcomes, groups = Counter(), Counter(), Counter()
    nonzero_modes, group_seconds, mode_seconds = Counter(), Counter(), Counter()
    intervals = []
    totals = defaultdict(Counter)
    check_outcomes = Counter()
    nonzero = unconfirmed = pending = reviewed = choices = 0
    for key, start in starts.items():
        end = ends.get(key)
        if not end or end["at"] >= until or end["at"] < start["at"]:
            unconfirmed += int(since <= start["at"] < until)
            continue
        if end["at"] >= since:
            modes[start["mode"]] += 1
            counts = {}
            if (sample := measurements.get(key)) and sample["mode"] == start["mode"] and (
                    start["at"] <= sample["at"] <= end["at"]):
                counts = sample["counts"]
                totals[start["mode"]].update(counts)
                if start["mode"] == "checks":
                    if check_blockers(counts):
                        check_outcomes["blocked" if end["exit"] else "false_success"] += 1
                    elif end["exit"] == 0:
                        check_outcomes["passed"] += 1
            if end["exit"] != 0:
                nonzero += 1
                nonzero_modes[start["mode"]] += 1
                if (start["mode"] in PREVIEWS and end["exit"] == 1 and key in previews
                        and start["at"] <= previews[key]["at"] <= end["at"]):
                    pending += 1
                if end["exit"] == 1 and not any(counts.get(k) for k in ("failed", "reduced", "rejected")):
                    if counts.get("alternatives"):
                        choices += 1
                    elif counts.get("drift"):
                        reviewed += 1
            clipped = max(start["at"], since)
            intervals.append((clipped, end["at"]))
            mode_seconds[start["mode"]] += end["at"] - clipped
    repeats = defaultdict(list)
    for row in tasks.values():
        outcomes[row["kind"] + "." + row["status"]] += 1
        if "group" in row:
            group = row["group"]
            groups[group] += 1
            group_seconds[group] += row.get("run_s", 0)
        if "signature" in row:
            repeats[row["signature"]].append(row)
    return dict(completed=len(intervals), nonzero=nonzero, unconfirmed=unconfirmed,
                previews_with_changes=pending, plans_with_drift_only=reviewed, plans_needing_selection=choices,
                other_nonzero=nonzero - pending - reviewed - choices,
                counts=dict(totals), check_outcomes=check_outcomes,
                unmatched_ends=sum(since <= end["at"] < until and key not in starts for key, end in ends.items()),
                recorded_wall_s=coverage(intervals), modes=modes, nonzero_modes=nonzero_modes,
                mode_run_s={k: round(v, 3) for k, v in mode_seconds.items()},
                task_outcomes=outcomes, rejections=Counter(rejected.values()),
                task_queue_s=round(sum(r.get("queue_s", 0) for r in tasks.values()), 3),
                task_run_s=round(sum(r.get("run_s", 0) for r in tasks.values()), 3),
                first_failure_groups=groups, group_run_s={k: round(v, 3) for k, v in group_seconds.items()},
                advice={group: HINTS[group] for group in set(groups).union(rejected.values())},
                repeats=repeat_reports(repeats, roots),
                invalid_rows=invalid)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", action="append", type=Path,
                        help="checkout root, repeat for workers. References number these in order from 1.")
    parser.add_argument("--hours", type=float, default=2)
    args = parser.parse_args(argv)
    if not 0 < args.hours <= 24 * 365:
        parser.error("hours must be positive and at most one year")
    now = time.time()
    since = now - args.hours * 3600
    files = []
    roots = [root.resolve() for root in args.root or [ROOT]]
    for root in roots:
        folder = root / "run/importer-audit"
        if not folder.parent.is_symlink() and not folder.is_symlink():
            files.extend(p for p in folder.glob("????-??-??.jsonl") if p.stat().st_mtime >= since - 86400)
    print(json.dumps(dict(since=since, until=now, **summarize(files, since, now, roots=roots)), indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
