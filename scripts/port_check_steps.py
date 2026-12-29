"""Associate generated server checks with their scenario lines, including shared phases."""

import re
from collections import Counter


def paired_fragments(candidate):
    """Render only explicit reviewed marker predicates and completed-clock fences.

    This is authoring, not fixture syntax checking or an admission decision.
    Physical actions, server tick requests, phase boundaries and other assertions
    remain separately authored and independently checked.
    """
    def exact_fields(value, fields):
        if not isinstance(value, dict) or set(value) != set(fields):
            raise ValueError("unexpected paired fragment fields")

    def integer(value, minimum, maximum, label):
        if type(value) is not int or not minimum <= value <= maximum:
            raise ValueError(f"invalid paired fragment {label}")
        return value

    exact_fields(candidate, {"format", "actors", "rows"})
    integer(candidate["format"], 1, 1, "format")
    actors, rows = candidate["actors"], candidate["rows"]
    if not isinstance(actors, dict) or len(actors) > 16:
        raise ValueError("invalid paired fragment actors")
    names = {"native": set(), "stock": set()}
    for label, pair in actors.items():
        if not isinstance(label, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,31}", label):
            raise ValueError("invalid paired fragment actor label")
        exact_fields(pair, names)
        for lane, seen in names.items():
            name = pair[lane]
            if (not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9_]{1,16}", name)
                    or name.casefold() in seen):
                raise ValueError("invalid or duplicate paired fragment actor name")
            seen.add(name.casefold())
    if not isinstance(rows, list) or not 1 <= len(rows) <= 512:
        raise ValueError("expected 1..512 paired fragment rows")

    used, markers, receipts = set(), set(), set()
    result = []
    for row in rows:
        if not isinstance(row, dict):
            raise ValueError("invalid paired fragment row")
        kind = row.get("kind")
        if kind == "marker":
            exact_fields(row, {"kind", "marker", "command", "native_timeout"})
            marker, command = row["marker"], row["command"]
            timeout = integer(row["native_timeout"], 1, 180, "timeout")
            if (not isinstance(marker, str) or not re.fullmatch(r"[A-Za-z][A-Za-z0-9_]{0,95}", marker)
                    or marker.casefold() in markers):
                raise ValueError("invalid or duplicate paired fragment marker")
            markers.add(marker.casefold())
            if (not isinstance(command, str) or not command.isprintable() or command.strip() != command
                    or len(command.encode("utf-8")) > 8192 or " && " in command
                    or not (
                        command.startswith(("execute if ", "execute unless "))
                        or re.match(
                            r"execute at @e\[type=minecraft:marker,tag=[a-z][a-z0-9_]{0,63},limit=1\] "
                            r"(?:if|unless) ", command,
                        )
                    )
                    or command.count(" run ") != 1 or not command.endswith(f" run say {marker}")):
                raise ValueError("expected one explicit conditional marker command ending in its literal say")

            def expand(lane):
                def substitute(match):
                    actor = match[1]
                    if actor not in actors:
                        raise ValueError("unknown paired fragment actor")
                    used.add(actor)
                    return actors[actor][lane]

                expanded = re.sub(r"(?<![A-Za-z0-9_])@PORT_([A-Z][A-Z0-9_]{0,31})@(?![A-Za-z0-9_])",
                                  substitute, command)
                if re.search(r"@PORT_", expanded, re.IGNORECASE):
                    raise ValueError("malformed paired fragment actor token")
                return expanded

            pattern = rf"\b{marker}$"
            result.append(dict(kind=kind, marker=marker,
                               native=[f"await-cmd {timeout} {pattern} && {expand('native')}"],
                               stock=[f"cmd {expand('stock')}", f"expect {pattern}"]))
        elif kind == "clock":
            exact_fields(row, {"kind", "age", "native_receipt_id", "native_timeout", "native_ack"})
            age = integer(row["age"], 0, (1 << 63) - 1, "age")
            receipt = integer(row["native_receipt_id"], 1, (1 << 31) - 1, "receipt ID")
            timeout = integer(row["native_timeout"], 1, 180, "timeout")
            if receipt in receipts:
                raise ValueError("duplicate paired fragment receipt ID")
            receipts.add(receipt)
            ack = row["native_ack"]
            if not isinstance(ack, dict):
                raise ValueError("invalid paired fragment acknowledgement")
            mode = ack.get("mode")
            native = []
            if mode == "none":
                exact_fields(ack, {"mode"})
            elif mode in ("prejoin", "joined", "joined_either"):
                exact_fields(ack, {"mode", "timeout"})
                wait = integer(ack["timeout"], 1, 180, "acknowledgement timeout")
                pattern = {
                    "prejoin": r"^The game is sprinting$",
                    "joined": r"commands\.tick\.sprint\.report",
                    "joined_either": r"(?:commands\.tick\.sprint\.report|Sprint completed with )",
                }[mode]
                native.append(f"await {wait} {pattern}")
            else:
                raise ValueError("invalid paired fragment acknowledgement mode")
            native.append(rf"await-cmd {timeout} ^Completed overworld game time {receipt}: "
                          rf"{age} tick\(s\)$ && tick query completed {receipt}")
            result.append(dict(kind=kind, age=age, native_receipt_id=receipt, native=native,
                               stock=["completed-clock", "cmd time query gametime",
                                      rf"expect ^The game time is {age} tick\(s\)$"]))
        else:
            raise ValueError("invalid paired fragment kind")
    if used != set(actors):
        raise ValueError("unused paired fragment actor")
    return result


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
