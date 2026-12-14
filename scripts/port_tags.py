"""Check release tag memberships against an isolated boot of trusted native packages."""

from collections import defaultdict

import port_probe
from port_jar import reason, tag_member

PROBE = "port-tag-probe"
RESULTS = {"Y": "present", "N": "missing membership", "T": "unknown tag", "U": "unknown member",
           "R": "unregistered nested member", "E": "empty nested tag", "P": "partly registered nested tag"}
ACCEPT = {"present", "optional absent", "registered subset"}


def collect(release, paths, budget):
    checks, review = [], []
    for path in paths:
        value = release.data[path][0]
        problem = release.issues.get(path) or reason(path, value, set())
        if problem or not value["values"]:
            review.append(dict(path=path, reason=problem or "empty tag"))
            continue
        if len(checks) + len(value["values"]) > budget:
            raise ValueError("more than 250000 tag entries, narrow the selection")
        namespace, _, registry, name = path[:-5].split("/", 3)
        tag = f"{namespace}:{name}"
        for member in value["values"]:
            entry, required = tag_member(member)
            checks.append(dict(path=path, registry=registry, tag=tag, member=entry, required=required))
    return checks, review


def prepare(entries, directory, packages, patterns):
    reports = []
    total = 0

    def accepts(path):
        return path.split("/")[1:3] in (["tags", "block"], ["tags", "item"])

    for report, release, paths in port_probe.stage(entries, directory, packages, patterns, PROBE, accepts):
        checks, review = collect(release, paths, 250_000 - total)
        reports.append(dict(report, checks=checks, review=review))
        total += len(checks)
    queries = build(directory, (check for report in reports for check in report["checks"]))
    return reports, queries


def build(directory, checks):
    groups = defaultdict(lambda: defaultdict(list))
    for check in checks:
        key = check["registry"], check["tag"]
        groups[key][check["member"]].append(check)
    rows, queries = [], []
    for (registry, tag), members in sorted(groups.items()):
        rows.append("\t".join([registry, tag, *members]) + "\n")
        queries.extend(members.values())
    port_probe.build_probe(directory, PROBE, "tags", rows)
    return queries


def member_status(status, required):
    if not required:
        if status in {"unknown member", "unregistered nested member", "empty nested tag"}:
            return "optional absent"
        if status == "partly registered nested tag":
            return "registered subset"
    return status


def apply_results(log, queries):
    for group, status in port_probe.responses("tags", log, queries, RESULTS):
        for check in group:
            check["status"] = member_status(status, check["required"])


def verify(entries, args):
    return port_probe.run("tags", PROBE, entries, args, prepare, apply_results, ACCEPT)
