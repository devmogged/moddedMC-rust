"""Check release tag memberships against an isolated boot of trusted native packages."""

from collections import defaultdict
from fnmatch import fnmatchcase
from functools import cache
from pathlib import Path

import port_probe
from port_jar import reason, tag_member

PROBE = "port-tag-probe"
RESULTS = {"Y": "present", "N": "missing membership", "T": "unknown tag", "U": "unknown member",
           "R": "unregistered nested member", "E": "empty nested tag", "P": "partly registered nested tag"}
ENTITY_MEMBER = "entity membership only"
BIOME_MEMBER = "biome membership only"
MEMBERSHIP_ONLY = {"entity_type": ENTITY_MEMBER, "worldgen/biome": BIOME_MEMBER}
ACCEPT = {"present", "optional absent", "registered subset", *MEMBERSHIP_ONLY.values()}


@cache
def builtin_tags():
    """Read the same namespaces as pumpkin-codegen. A source-only checkout may omit the engine."""
    root = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/datapack/data"
    return frozenset(p.relative_to(root).as_posix() for registry in ("item", "block")
                     for p in root.glob(f"*/tags/{registry}/**/*.json"))


def preflight(checks, reports, dependencies):
    """Flag absent definitions only. The live probes decide actual membership and activation."""
    builtins = builtin_tags()
    available = {t["path"] for t in checks.get("tags", ())}
    for dep in dependencies:
        available.update(path for path in dep.data if "/tags/" in path)

    def missing(registry, entry):
        if not entry.startswith("#"):
            return None
        namespace, name = entry[1:].split(":", 1)
        if not builtins and namespace in ("minecraft", "c"):
            return None
        path = f"{namespace}/tags/{registry}/{name}.json"
        return path if path not in available and path not in builtins else None

    consumers = defaultdict(set)
    for t in checks.get("tags", ()):
        if t["required"] and (path := missing(t["registry"], t["member"])):
            consumers[path].add(t["path"])
    for recipe in checks.get("recipes", ()):
        if recipe.get("variation"):
            continue
        for cell in set(recipe["inputs"]) - {""}:
            paths = {missing("item", key) for key in cell.split(",")}
            if None not in paths:
                for path in paths:
                    consumers[path].add(recipe["path"])

    skipped = defaultdict(list)
    for package, report in sorted(reports.items()):
        for entry in report["review"]:
            if entry["path"] in consumers:
                skipped[entry["path"]].append(dict(package=package, **entry))
    rows = [dict(provider=p, consumers=sorted(paths), skipped=skipped[p]) for p, paths in consumers.items()]
    rows.sort(key=lambda row: (-len(row["consumers"]), row["provider"]))
    return dict(builtins=len(builtins), missing=rows)


def compare_preflight(preflight, issues):
    flagged = {p for row in preflight["missing"] for p in row["consumers"]}
    return dict(matched=len(flagged & issues.keys()), extra=sorted(flagged - issues.keys()),
                missed=sorted(issues.keys() - flagged))


def show_preflight(report):
    if preflight := report.get("tag_preflight"):
        rows = preflight["missing"]
        if rows:
            print(f"Missing tag definitions ({len(rows)}), subject to live verification:")
        for row in rows[:3]:
            source = row["skipped"][0] if row["skipped"] else {}
            detail = source.get("reason", "no staged declaration")
            if "missing_item" in source:
                detail += " (" + source["missing_item"] + ")"
            print(f"  {row['provider']} used by {len(row['consumers'])} paths: {detail}")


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
        if registry == "worldgen" and name.startswith("biome/"):
            registry, name = "worldgen/biome", name.removeprefix("biome/")
        tag = f"{namespace}:{name}"
        for member in value["values"]:
            entry, required = tag_member(member)
            checks.append(dict(path=path, registry=registry, tag=tag, member=entry, required=required))
    return checks, review


def prepare(entries, directory, packages, patterns):
    reports = []
    total = 0

    # Only an explicit registry selector opts in. Neither default, tags/*
    # nor worldgen/* should silently expand to membership-only checks.
    scopes = {registry: [p for p in patterns if f"/tags/{registry}/" in p]
              for registry in MEMBERSHIP_ONLY}

    def accepts(path):
        relative = path.partition("/")[2]
        if relative.startswith(("tags/item/", "tags/block/")):
            return True
        return any(relative.startswith(f"tags/{registry}/") and any(fnmatchcase(path, p) for p in selected)
                   for registry, selected in scopes.items())

    for report, release, paths in port_probe.stage(entries, directory, packages, patterns, PROBE, accepts):
        # This read-only membership probe may resolve a comment-only alias
        # when the caller names that exact entity tag. Wildcards stay review.
        release.resolve_entity_tag_comments(scopes["entity_type"])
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
            result = member_status(status, check["required"])
            if label := MEMBERSHIP_ONLY.get(check.get("registry")):
                # Membership does not prove entity registration, biome
                # generation, or that the natural spawn callback will fire.
                if result == "present":
                    result = label
                elif result == "unknown member":
                    result = "unknown nested tag"
            check["status"] = result


def verify(entries, args):
    return port_probe.run("tags", PROBE, entries, args, prepare, apply_results, ACCEPT)


def compatibility(legacy, current, results, port, selected):
    """Select a provider's original Forge contributions only for missing, required pack references."""
    from port_jar import decode, local_data, safe_path

    ids = port_probe.java_ids(current.source_path)
    if len(ids) != 1 or ids != port_probe.java_ids(legacy.source_path):
        raise ValueError("expected two loader releases of the same single mod")
    mod = next(iter(ids))
    name = port_probe.package_name(port)
    needed = defaultdict(set)
    verified = set()
    packages = decode(results.read_bytes(), results)[0]
    try:
        providers = []
        for row in packages["packages"]:
            provider = row["package"] == name and row["sha256"] == current.sha256
            if provider:
                providers.append(row["package_sha256"])
            for check in row["checks"]:
                if check["required"] is not True:
                    continue
                if check["status"] == "unknown member":
                    needed[check["registry"], check["member"]].add(check["path"])
                if provider and check["status"] == "present":
                    verified.add((check["path"], check["member"]))
    except (TypeError, KeyError) as error:
        raise ValueError("expected a --verify-tags results.json") from error
    if len(providers) != 1:
        raise ValueError(f"expected one --verify-tags result for {name} at the current release")
    local = local_data(port)

    def direct(release, path):
        if path not in release.data or path in release.issues or path in release.converted:
            return None
        value = release.data[path][0]
        if reason(path, value, set()) or not value["values"]:
            return None
        if all(isinstance(v, str) and v.startswith(mod + ":") for v in value["values"]):
            return value["values"]

    rows = []
    for path in selected:
        if not path.startswith(("forge/tags/item/", "forge/tags/block/")):
            continue
        _, _, registry, suffix = path[:-5].split("/", 3)
        consumers = needed.get((registry, "#forge:" + suffix))
        if not consumers:
            continue
        modern = "c/" + path.split("/", 1)[1]
        row = dict(path=path, current=modern, consumers=sorted(consumers))
        rows.append(row)
        values = direct(legacy, path)
        if path in current.data or not values or values != direct(current, modern):
            row["reason"] = "expected identical direct contributions under forge and c"
        elif (modern not in local or
              decode(safe_path(local[modern]).read_bytes(), modern)[1] != current.hashes["data", modern]):
            row["reason"] = "current tag missing or edited locally"
        elif not all((modern, item) in verified for item in values):
            row["reason"] = "current membership unverified"
    return dict(sha256=current.sha256, package_sha256=providers[0], tags=rows)
