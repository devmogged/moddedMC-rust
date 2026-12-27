"""Plan admitted releases in their original groups. Never run a mod or write to a port."""

from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import subprocess

import port_audit
import port_batch
from port_intake_local import ARCHIVE_ERRORS
from port_jar import MAX_TOTAL, safe_path, write_files
from port_native import MAX_BATCH


def groups(entries):
    """Modrinth inputs have project identities but no local loader graph."""
    batch, libraries = [], set()
    for entry in entries:
        library = entry["port"].replace("-", "_")
        if batch and (len(batch) == MAX_BATCH or library in libraries):
            yield batch
            batch, libraries = [], set()
        libraries.add(library)
        batch.append(entry)
    if batch:
        yield batch


def pin(name):
    """Bridge a Modrinth SHA-512 snapshot to the planner's SHA-256 in the same read."""
    if not name:
        return None
    path = safe_path(Path(name))
    if len(path.stem) == 64:
        return path.stem  # local intake already verified the digest
    expected, actual = hashlib.sha512(), hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1 << 20):
            if stream.tell() > MAX_TOTAL:
                raise ValueError("intake snapshot exceeds archive limit")
            expected.update(chunk)
            actual.update(chunk)
    if expected.hexdigest() != path.stem:
        raise ValueError(f"changed Modrinth snapshot {path}")
    return actual.hexdigest()


def analyze(entries):
    pins = [(e["port"], pin(e["jar"]), pin(e.get("against"))) for e in entries]
    plan = port_batch.plan_report(entries, set())
    actual = [(r["port"], r["sha256"], r["previous_sha256"]) for r in plan["releases"]]
    if pins != actual:
        raise ValueError("plan release or baseline differs from the admitted intake pins")
    return plan


def summarize(row):
    settings = row["settings"]
    data = Counter(c["status"] for c in row["candidates"])
    summary = dict(port=row["port"], sha256=row["sha256"], previous_sha256=row["previous_sha256"],
                   existing=row["existing"], drift=sum(r["status"] != "matches" for r in row["generated"]),
                   warnings=len(row["warnings"]), nested=len(row["nested"]), unresolved=row["hooks"]["unresolved"],
                   settings_drafts=len(settings.get("suggestions", {})), settings_fields=settings.get("fields", 0),
                   data_changes=data["add"] + data["update"], goal_drafts=len(row["goals"]["suggestions"]),
                   **{key: len(row[key]["supported"]) for key in ("items", "blocks", "crops")})
    if "changes" in row["hooks"]:
        impact = row["hooks"]["changes"]["impact"]
        summary["impact"] = dict(handlers=len(impact["handlers"]), skipped=len(impact["skipped_checks"]),
                                 native=impact["scenarios"], stock=impact["client"],
                                 warnings=len(impact["warnings"]), nested=len(impact["nested"]))
    return summary


def shared_work(plan, shared):
    """Rank repeated gaps across batch boundaries by distinct affected port."""
    for category, rows, label in (("registration", plan["registrations"], "reason"),
                                  ("goal", plan["goal_constructors"], "constructor"),
                                  ("unmapped_hook", plan["hooks"]["unmapped"], "target"),
                                  ("sdk_candidate", plan["hooks"]["candidates"], "candidate")):
        for row in rows:
            key = category, row.get("kind"), row[label]
            shared[key].update(row["ports"])


def save(path, data):
    write_files({path: (json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n").encode()})


def run(out, batches, review):
    index = dict(format=1, intake_review=review, groups=[], releases=[], failures=[], splits=[],
                 scope="Static planning only. Check every intake finding, release warning and actual gameplay.")
    shared = defaultdict(set)

    def plan_group(entries, name, *, reduced=False):
        try:
            plan = analyze(entries)
        except (*ARCHIVE_ERRORS, subprocess.SubprocessError) as error:
            issue = dict(group=name, ports=[e["port"] for e in entries],
                         reason=" ".join(str(error).splitlines())[:500])
            # An unavailable toolchain is not an archive-specific failure.
            tool = getattr(error, "filename", None)
            if len(entries) == 1 or (tool and Path(tool).stem.lower() in ("java", "javac")):
                index["failures"].append(issue)
                return
            index["splits"].append(issue)
            middle = len(entries) // 2
            plan_group(entries[:middle], name + "a", reduced=True)
            plan_group(entries[middle:], name + "b", reduced=True)
            return

        path = f"plans/{name}.json"
        if reduced:
            plan["incomplete_peer_set"] = True
        save(out / path, plan)
        index["groups"].append(dict(path=path, reduced=reduced, count=len(entries),
                                    registry_checked=bool(plan["registry_sha256"])))
        for row in plan["releases"]:
            index["releases"].append(dict(summarize(row), plan=path, reduced=reduced))
        if not reduced:
            shared_work(plan, shared)

    for i, entries in enumerate(batches, 1):
        plan_group(entries, f"{i:04}")
    rows = index["releases"]
    index["shared"] = [dict(category=category, kind=kind, name=name, ports=sorted(ports))
                       for (category, kind, name), ports in sorted(shared.items(), key=lambda item: (
                           -len(item[1]), item[0][0], item[0][1] or "", item[0][2])) if len(ports) > 1]
    counts = index["counts"] = dict(planned=len(rows), failed=sum(len(f["ports"]) for f in index["failures"]),
                                    reduced=sum(r["reduced"] for r in rows),
                                    **{key: sum(r[key] for r in rows) for key in
                                       ("drift", "settings_fields", "settings_drafts", "goal_drafts", "warnings")})
    index["incomplete"] = bool(index["splits"] or index["failures"] or review.get("rejected")
                               or review.get("alternatives"))
    save(out / "plan.json", index)
    print(f"{len(rows)} static release plans, {counts['failed']} failed, {counts['reduced']} with reduced peers, "
          f"{counts['drift']} drift findings. See {out / 'plan.json'}.")
    port_audit.measure("intake-plan", {**counts, **review})
    return int(index["incomplete"] or bool(counts["drift"]))
