"""Review declared custom AI target selectors from a pinned port_goals batch.

Usage: python scripts/port_custom_target_review.py RELEASE_JAR POLICY_JSON
The policy identifies reviewed JVM owners and constructor classes; output
records normalized declarations, not operands, behavior, or runnable plans.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re

from port_jar import unique


def load_policy(path):
    policy = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)
    if (not isinstance(policy, dict) or set(policy) != {"sha256", "species"}
            or not isinstance(policy["sha256"], str)
            or not re.fullmatch("[0-9a-f]{64}", policy["sha256"])
            or not isinstance(policy["species"], dict) or not policy["species"]):
        raise ValueError("expected a pinned release and nonempty reviewed species")
    rows = {}
    for kind, row in policy["species"].items():
        if (not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", kind)
                or not isinstance(row, dict) or set(row) != {"owner", "constructor"}
                or any(not isinstance(v, str)
                       or not re.fullmatch(r"(?:[A-Za-z0-9_$]+/)+[A-Za-z0-9_$]+", v)
                       for v in row.values())):
            raise ValueError("invalid reviewed JVM identity")
        rows[kind] = (row["owner"], row["constructor"])
    return policy["sha256"], rows


def review_target_selectors(report, reviewed):
    result = {}
    for kind, (owner, constructor) in sorted(reviewed.items()):
        entity = report["entities"]["supported"].get(kind)
        if not entity or entity.get("class") != owner:
            continue
        rows = report["classes"].get(owner, [])
        targets = [g for g in rows if g.get("selector") == "targets"]
        hits = [g for g in targets if g.get("constructor") == constructor
                and g.get("review") in ("custom or unsupported goal", "needs custom Rust goal")
                and "sdk" not in g and type(g.get("priority")) is int
                and 0 <= g["priority"] <= 255]
        if not hits:
            continue
        priorities = Counter(g["priority"] for g in targets if type(g.get("priority")) is int)
        result[kind] = dict(
            owner=owner,
            sites=[dict(constructor=constructor, priority=g["priority"]) for g in hits],
            tied_priorities=sorted(x for x, n in priorities.items() if n > 1),
            unresolved_rows=sum("selector" not in g or type(g.get("priority")) is not int
                                for g in rows),
            evidence="custom selector declarations only",
        )
    return result


def review_release(jar, policy, scan):
    expected, reviewed = policy
    with jar.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != expected:
        raise ValueError("release digest does not match reviewed policy")
    row, = scan([dict(jar=str(jar))], with_sounds=True)["releases"]
    if row["sha256"] != expected:
        raise ValueError("scanner release digest does not match reviewed policy")
    result = review_target_selectors(row, reviewed)
    return dict(sha256=expected, review_only=True, species=result,
                not_observed=sorted(set(reviewed) - set(result)))


def main():
    from port_goals import batch

    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("jar", type=Path)
    cli.add_argument("policy", type=Path)
    args = cli.parse_args()
    try:
        print(json.dumps(review_release(args.jar, load_policy(args.policy), batch),
                         indent=2, sort_keys=True))
    except (ValueError, OSError, KeyError) as exc:
        cli.error(str(exc))


if __name__ == "__main__":
    main()
