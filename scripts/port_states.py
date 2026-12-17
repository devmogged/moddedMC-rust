"""Check declared variant and multipart property assignments in a live native registry."""

import itertools
import json
import re
from collections import Counter
from fnmatch import fnmatchcase

import port_art_trial
import port_model_report
import port_probe
import port_trial
from port_jar import Release, decode

MAX_SELECTORS = 4096


def variants(value):
    if not isinstance(value, dict) or not value:
        raise ValueError("expected nonempty variants")
    for key in value:
        if len(key) > 512:
            raise ValueError("oversized variant")
        terms = key.split(",") if key else []
        if not all(re.fullmatch("[a-z0-9_]+=[a-z0-9_]+", term) for term in terms):
            raise ValueError(f"invalid variant {key[:100]!r}")
        if len({t.split("=")[0] for t in terms}) != len(terms):
            raise ValueError("repeated variant property")
        yield ",".join(sorted(terms))


def multipart(value):
    if not isinstance(value, list) or not value:
        raise ValueError("expected nonempty multipart")
    for part in value:
        if not isinstance(part, dict) or "apply" not in part:
            raise ValueError("missing multipart application")
        if "when" not in part:
            continue
        when = part["when"]
        branches = when["OR"] if isinstance(when, dict) and when.keys() == {"OR"} else [when]
        if not isinstance(branches, list) or not branches:
            raise ValueError("expected a list of multipart alternatives")
        for branch in branches:
            if not isinstance(branch, dict) or not 1 <= len(branch) <= 32:
                raise ValueError("expected 1 to 32 multipart conditions")
            choices = []
            for name, values in sorted(branch.items()):
                if isinstance(values, bool):
                    values = str(values).lower()
                if (len(name) > 512 or not re.fullmatch("[a-z0-9_]+", name) or not isinstance(values, str) or len(values) > 512
                        or not re.fullmatch(r"[a-z0-9_]+(?:\|[a-z0-9_]+)*", values)):
                    raise ValueError(f"unsupported multipart condition on {name[:80]}")
                choices.append([f"{name}={v}" for v in values.split("|")])
            # Only combine fields of the same condition. Arms can be independent layers.
            for terms in itertools.product(*choices):
                yield ",".join(terms)


def selectors(value):
    if isinstance(value, dict) and value.keys() == {"variants"}:
        source = variants(value["variants"])
    elif isinstance(value, dict) and value.keys() == {"multipart"}:
        source = multipart(value["multipart"])
    else:
        raise ValueError("expected variants or multipart")
    result = set()
    for index, selector in enumerate(source):
        if index >= MAX_SELECTORS or len(selector) > 512:
            raise ValueError("too many or oversized selectors")
        result.add(selector)
    return sorted(result) or [""]


def scan(path, patterns, matched):
    blocks, review = {}, []
    count = 0

    def visit(_kind, name, raw):
        nonlocal count
        if not (m := re.fullmatch(r"assets/([^/]+)/blockstates/(.+)\.json", name)):
            return
        key = f"{m[1]}:{m[2]}"
        hits = [p for p in patterns if fnmatchcase(key, p)]
        if patterns and not hits:
            return
        matched.update(hits)
        if not port_model_report.valid_id(key):
            review.append(dict(path=name, reason="invalid block ID"))
            return
        try:
            blocks[key] = selectors(decode(raw, name)[0])
        except ValueError as error:
            review.append(dict(path=name, reason=str(error)))
            blocks[key] = [""]
        count += len(blocks[key])
        if count > 250_000:
            raise ValueError("more than 250000 state checks, narrow --select")

    return Release(path, visit, normalize=False), (blocks, review)


def compare(key, expected, native):
    if key not in native["blocks"]:
        return [dict(id=key, status="missing block")]
    if key not in native["states"]:
        raise ValueError(f"{key}: server did not report registered states")
    states = [properties for properties, _ in native["states"][key]]
    result = []
    for selector in expected:
        if not selector:
            result.append(dict(id=key, status="registered only"))
            continue
        # Selectors omit properties with identical models (e.g. waterlogged). All
        # declared properties must occur together on one registered state.
        fields = dict(term.split("=") for term in selector.split(","))
        status = "matches" if any(fields.items() <= s.items() for s in states) else "missing combination"
        check = dict(id=key, properties=fields, status=status)
        if status != "matches":
            values = {k: sorted({s[k] for s in states if k in s}) for k in fields}
            if any(not v for v in values.values()):
                check["status"] = "missing property"
            elif any(v not in values[k] for k, v in fields.items()):
                check["status"] = "missing value"
            check["available"] = values
        result.append(check)
    return result


def registry(directory, args, names, keys):
    """Split large state sets without treating a truncated or changed registry as complete."""
    pending = [sorted(keys)]
    loaded, batches, checks = None, [], {}
    while pending:
        group = pending.pop()
        if len(",".join(group)) <= port_trial.MAX_MODEL_SELECTION:
            capture = port_art_trial.capture(directory, args, names, states=group)
            if loaded is not None and loaded != capture["packages"]:
                raise ValueError("packages changed between state checks")
            loaded = capture["packages"]
            try:
                native = port_model_report.read(capture["report"], capture["sha256"])
            except port_model_report.ReportTooLarge:
                if len(group) == 1:
                    raise
            else:
                if "states" not in native:
                    raise ValueError("server does not report block state properties")
                for key in group:
                    checks[key] = compare(key, keys[key], native)
                batches.append(dict(first=group[0], last=group[-1], pack_sha256=capture["sha256"]))
                continue
        mid = len(group) // 2
        pending.extend((group[mid:], group[:mid]))
    return checks, loaded, batches


def verify(entries, args):
    if any("against" in e for e in entries):
        raise ValueError("--verify-states takes the current release only, omit against")
    directory = port_trial.new_workspace("states-")
    matched = set()
    indexed = (scan(e["jar"], args.select, matched) for e in entries)
    reports = [dict(report, blocks=blocks, review=review)
               for report, _, (blocks, review) in
               port_probe.stage_releases(entries, directory, args.verify_states, "", indexed)]
    if missing := set(args.select) - matched:
        raise ValueError(f"no blockstate matched {min(missing)!r}")
    keys = {}
    for report in reports:
        if overlap := keys.keys() & report["blocks"].keys():
            raise ValueError(f"multiple releases define blockstates for {min(overlap)}")
        keys.update(report["blocks"])
    if not keys:
        raise ValueError("no blockstate definitions selected")
    for name in args.with_package:
        port_probe.stage_package(name, directory, args.verify_states, "")
    names = {r["package"] for r in reports} | set(args.with_package)
    observed, loaded, batches = registry(directory, args, names, keys)
    totals = Counter()
    for report in reports:
        checks = [c for key in sorted(report.pop("blocks")) for c in observed[key]]
        counts = Counter(c["status"] for c in checks)
        counts["review"] = len(report["review"])
        report.update(checks=checks, counts=counts)
        totals.update(counts)
    result = dict(output=str(directory), packages=reports, counts=totals, loaded=loaded, batches=batches)
    text = json.dumps(result, sort_keys=True, indent=2)
    (directory / "results.json").write_text(text, encoding="utf-8")
    if args.json:
        print(text)
    else:
        for report in reports:
            print(report["package"], ", ".join(f"{n} {k}" for k, n in report["counts"].items() if n) or "no entries")
        print(f"See {directory / 'results.json'} for property differences and skipped files.")
    return int(any(k.startswith("missing") and n for k, n in totals.items()))
