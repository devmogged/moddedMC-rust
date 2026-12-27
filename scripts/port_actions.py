"""Associate reviewed native checks with Java handlers and trace likely update impact."""

import re
from collections import defaultdict, deque
from pathlib import Path

from port_jar import decode, safe_path

TESTS = Path(__file__).resolve().parents[1] / "tests"
SCENARIO = re.compile(r"[a-z0-9_-]+")
CLIENT_SCENARIO = re.compile(r"(?:[a-z0-9_-]+/)*[a-z0-9_-]+")


def key(hook):
    return hook["owner"] + "." + hook["method"]


def mechanics(*, notes=False):
    """Index named checkboxes. A moved line remains valid, a renamed or ambiguous gap needs review."""
    result = defaultdict(list)
    heading = current = None
    path = safe_path(TESTS.parent / "docs/MECHANICS.md")
    for line, text in enumerate(path.read_text(encoding="utf-8-sig").splitlines(), 1):
        if text.startswith("## "):
            heading = text[3:].strip()
            current = None
        elif heading and (match := re.fullmatch(r"- \[([ xX])\] (.+)", text)):
            current = dict(heading=heading, label=match[2].strip(), line=line, checked=match[1] != " ")
            result[heading, current["label"]].append(current)
        elif notes and current and text.startswith("  "):
            current.setdefault("notes", []).append(text.strip())
        elif text.strip():
            current = None
    return result


def bind(row):
    """Bindings are local review notes. An archive cannot choose a path to run."""
    actions, stale = bindings(Path(row["port"]), {key(hook) for hook in row.get("hooks", ())})
    if actions:
        row["actions"] = actions
    if stale:
        row["stale"] = stale


def bindings(port, sites=None):
    """Read checked-in links. Only a hook scan can validate release sites."""
    path = port / "hook-checks.json"
    if not path.exists():
        return {}, []
    rules, _ = decode(safe_path(path).read_bytes(), path)
    if not isinstance(rules, dict) or not rules:
        raise ValueError(f"{path}: expected a nonempty map of JVM handlers")
    stale = []
    checklist = None
    for site, action in rules.items():
        if (not isinstance(action, dict) or action.keys() - {"rust", "scenarios", "client", "review", "mechanic"}
                or not isinstance(action.get("review"), str) or not action["review"].strip()):
            raise ValueError(f"{path}: expected review notes for {site}")
        if "mechanic" in action:
            gap = action["mechanic"]
            if not isinstance(gap, list) or len(gap) != 2 or not all(isinstance(x, str) and x for x in gap):
                raise ValueError(f"{path}: expected a heading and a checkbox for {site}")
            if checklist is None:
                checklist = mechanics()
            matches = checklist[tuple(gap)]
            if len(matches) != 1:
                stale.append(f"{site}: missing or ambiguous mechanic {gap}")
            else:
                action["mechanic"] = matches[0]
        if sites is not None and site not in sites:
            stale.append(f"{site}: handler not found")
        paths = []
        if "rust" in action:
            module = action["rust"]
            if not isinstance(module, str) or not re.fullmatch(r"src/(?:[a-z0-9_]+/)*[a-z0-9_]+\.rs", module):
                raise ValueError(f"{path}: invalid Rust path for {site}")
            paths.append(port / module)
        for kind in ("scenarios", "client"):
            tests = action.get(kind, [])
            pattern = CLIENT_SCENARIO if kind == "client" else SCENARIO
            if (not isinstance(tests, list)
                    or not all(isinstance(name, str) and pattern.fullmatch(name) for name in tests)):
                raise ValueError(f"{path}: invalid {kind} for {site}")
            paths.extend(TESTS / kind / (name + ".txt") for name in tests)
        for source in paths:
            if not safe_path(source).is_file():
                stale.append(f"{site}: missing {source}")
    return rules, stale


def summary(action):
    tests = action.get("scenarios", []) + action.get("client", [])
    prefix = f"{action['rust']} ({len(tests)} checks) " if "rust" in action else ""
    return prefix + action["review"]


def impact(row, old, methods):
    """One shortest static dependency path per affected hook, across both release graphs."""
    reverse = defaultdict(set)
    seeds = set()
    for path, diff in methods.items():
        if diff["status"] == "normalized":
            continue
        owner = path.removesuffix(".class")
        if diff["status"] != "changed" or diff["metadata"]:
            seeds.add(owner)
        for kind in ("added", "changed", "removed"):
            for method in diff.get(kind, ()):
                seeds.add(owner + "." + method)

    for release in (row, old):
        for method, refs in release["links"].items():
            reverse[method.partition(".")[0]].add(method)
            for ref in refs:
                # Changing a writer can affect a reader, including a config initializer.
                member = ref.removeprefix(">").removeprefix("<")
                reverse[member.partition(".")[0]].add(member)
                if ref.startswith(">"):
                    reverse[method].add(member)
                else:
                    reverse[member].add(method)
    # Keep declaration changes (priority, side, cancellation, target) even with equal bodies.
    delta = row["changes"]
    seeds.update(key(h) for kind in ("added", "removed") for h in delta[kind])
    seeds.update(delta.get("modules", ()))
    seeds.update(delta.get("config", ()))
    sites = {}
    for release in (old, row):
        for hook in release["hooks"]:
            site = key(hook)
            sites[site] = hook
            reverse[hook["owner"]].add(site)

    queue = deque(sorted(seeds))
    cause = dict.fromkeys(queue)
    while queue:
        member = queue.popleft()
        for dependent in sorted(reverse.get(member, ())):
            if dependent not in cause:
                cause[dependent] = member
                queue.append(dependent)

    affected = []
    for site in sorted(sites.keys() & cause.keys()):
        hook = sites[site]
        chain = [site]
        while len(chain) < 16 and cause[chain[-1]] is not None:
            chain.append(cause[chain[-1]])
        result = dict(handler=site, phase=hook.get("phase", hook["kind"]),
                      client_only=hook["client_only"], path=chain)
        if cause[chain[-1]] is not None:
            result["truncated"] = True
        affected.append(result)
    current = {key(hook) for hook in row["hooks"]}
    stale = {reason.partition(": ")[0] for reason in row.get("stale", ())}
    checks, skipped = [], []
    for item in affected:
        handler = item["handler"]
        action = row.get("actions", {}).get(handler, {})
        if not (action.get("scenarios") or action.get("client")):
            continue
        reason = ("handler no longer present" if handler not in current
                  else "stale binding" if handler in stale else None)
        if reason:
            skipped.append(dict(handler=handler, reason=reason))
        else:
            checks.append(action)
    return dict(handlers=affected, scenarios=sorted({s for a in checks for s in a.get("scenarios", [])}),
                client=sorted({s for a in checks for s in a.get("client", [])}),
                skipped_checks=skipped,
                warnings=sorted(set(old["review"] + row["review"])),
                nested=sorted(set(old["nested"] + row["nested"])))
