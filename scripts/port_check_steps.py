"""Associate generated server checks with their scenario lines, including shared phases."""

import re
from collections import Counter


def obligations(family, cases):
    """Select the required variants before reading the generated fixture."""
    from port_goal_checks import actions

    for kind, case in cases.items():
        if family == "movement":
            for goal in case["goals"]:
                for action in actions(goal["sdk"]):
                    yield kind, action
        elif family == "motion":
            yield kind, "water"
            if case["lava"]:
                yield kind, "lava"
        else:
            yield kind, {"entities": "spawn", "breeding": "birth", "diets": "feed"}[family]


def index(raw, family, cases):
    """Use the same line order and comment handling as scenario.ps1."""
    expected = Counter(obligations(family, cases))
    checks, reloads = Counter(), set()
    phase = "setup"
    subject = None
    steps = []
    for line, text in enumerate(raw.decode("utf-8-sig").splitlines(), 1):
        text = text.strip()
        if text.startswith("# @case "):
            _, _, kind, action, phase = text.split()
            subject = kind, action
            if subject not in expected:
                raise ValueError(f"unexpected action at line {line}: {text}")
        elif text.startswith("# @shared "):
            _, _, phase = text.split()
            subject = None
        if not text or text.startswith("#"):
            continue
        step = dict(line=line, phase=phase, text=text)
        if subject:
            step.update(species=subject[0], action=subject[1])
            if re.match(r"^(?:await|await-cmd|expect) ", text):
                if phase == "check":
                    checks[subject] += 1
                elif phase == "reload":
                    reloads.add(subject)
        steps.append(step)
    for subject, count in expected.items():
        kind, action = subject
        if count != 1 or not checks[subject]:
            raise ValueError(f"{kind}: duplicate or missing {action} check")
        if action in {"birth", "follow_parent"} and subject not in reloads:
            raise ValueError(f"{kind}: missing {action} reload check")
    return steps


def observations(row, steps):
    """A failed batch cannot certify any of its individual checks."""
    status = row["status"]
    failed = row.get("first", {})
    reached = failed.get("line", 0)
    result = {}
    for step in steps:
        if "species" not in step:
            continue
        key = step["species"], step["action"]
        if status == "failed":
            result.setdefault(key, "blocked")
            if step["line"] <= reached:
                result[key] = "failed" if step["line"] == reached else "incomplete"
        else:
            result[key] = status
    return [dict(species=kind, action=action, status=value) for (kind, action), value in result.items()]
