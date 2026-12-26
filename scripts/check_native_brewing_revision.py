#!/usr/bin/env python3
"""Verify retained future native brewing-revision scenario receipts, not launch a game."""

import argparse
import hashlib
import re
from pathlib import Path

LIMIT = 64 << 20
FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/native-brewing-revision/scenario.txt"
ANSI = re.compile(r"\x1b\[[0-9;]*m")
READY = re.compile(r"^(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?Started server; took(?:\s|$)")
STOP = "[scenario] normal-stop exit-code=0"
FORBIDDEN = re.compile(
    r"\[mods\] SHA256 |moddedmc: loaded \S+ \S+ from|moddedmc: loaded [1-9]\d* mods in"
    r"|moddedmc: (?:using local |cannot read local asset JAR)|panicked|failed to register|\[bot\] error",
    re.IGNORECASE,
)
CLOCK = re.compile(r"The game time is ([0-9]+) tick\(s\)$")
SPRINT = re.compile(r"cmd tick sprint ([0-9]+)t$")
TIME_QUERY = "execute in minecraft:overworld run time query gametime"
MARKER = re.compile(r" run say (BREW_REV_[A-Z_]+)$")
PASS = re.compile(r"all checks passed; log: .+[/\\]scenario\.log$")


def read(path):
    with path.open("rb") as source:
        data = source.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        raise ValueError("missing or oversized scenario receipt")
    return data


def lines(text):
    return [ANSI.sub("", line).strip() for line in text.splitlines()]


def steps(scene):
    return [line for line in lines(scene) if line and not line.startswith("#")]


def boot_logs(raw):
    """Require two actual clean readiness-to-stop ranges and no mod/fallback admission."""
    boots = []
    active = None
    for line in lines(raw):
        if FORBIDDEN.search(line):
            raise ValueError("mod, local-resource or failure output in the no-mod raw log")
        if READY.match(line):
            if active is not None:
                raise ValueError("overlapping native readiness")
            active = []
        elif line.startswith("[scenario] normal-stop exit-code="):
            if active is None or line != STOP:
                raise ValueError("unexpected or failed normal stop")
            boots.append(active)
            active = None
        elif active is not None:
            active.append(line)
    if active is not None or len(boots) != 2:
        raise ValueError("expected exactly two actual complete normal boots")
    return boots


def expectation(step):
    if step.startswith("await-cmd "):
        pattern, query = step.split(" && ", 1)
        return pattern.split(" ", 2)[2], query
    if step.startswith("await "):
        return step.split(" ", 2)[2], None
    return None


def verify(scene, transcript, log):
    """Match every literal step and actual ordered readback in its own native boot."""
    expected = steps(scene)
    boots = boot_logs(log.decode("utf-8-sig"))
    traversed = []
    pending = None
    active = None
    starts = stops = successes = 0
    raw_cursor = 0
    markers = []
    time_before = None
    requested = None
    ticks = []
    for line in lines(transcript):
        if line.startswith("FAIL:") or "check(s) failed;" in line:
            raise ValueError("scenario transcript contains a failure")
        if line.startswith("> "):
            if pending is not None:
                raise ValueError("missing command-owned acknowledgement")
            step = line[2:]
            if len(traversed) >= len(expected) or step != expected[len(traversed)]:
                raise ValueError("unexpected, out-of-order or modified scenario step")
            traversed.append(step)
            if step in ("start", "start frozen"):
                if active is not None or starts >= len(boots):
                    raise ValueError("unexpected scenario start")
                active = boots[starts]
                starts += 1
                raw_cursor = 0
            elif step == "stop":
                if active is None or time_before is not None or requested is not None:
                    raise ValueError("stop before complete measured sprint")
                active = None
                stops += 1
            elif step.startswith("reject-log "):
                pending = ("reject", None, None)
            elif match := SPRINT.fullmatch(step):
                if active is None or time_before is None or requested is not None:
                    raise ValueError("sprint without bound initial clock")
                requested = int(match[1])
            elif check := expectation(step):
                if active is None:
                    raise ValueError("query outside native boot")
                pending = ("await", *check)
            continue
        if line.startswith("ok: "):
            if pending is None:
                raise ValueError("unexpected or duplicate acknowledgement")
            kind, pattern, query = pending
            pending = None
            response = line[4:]
            if kind == "reject":
                if response != "none":
                    raise ValueError("whole-log rejection did not succeed")
                continue
            if not re.search(pattern, response, re.IGNORECASE):
                raise ValueError("acknowledgement does not match its actual command")
            # Every accepted reply in the console must occur in the same boot
            # of the retained normalized raw log, in order and never reused.
            while raw_cursor < len(active) and active[raw_cursor] != response:
                raw_cursor += 1
            if raw_cursor == len(active):
                raise ValueError("missing or reordered raw command acknowledgement")
            raw_cursor += 1
            if query and (match := MARKER.search(query)):
                # Even though the scenario's PowerShell regex is case-insensitive,
                # exact markers must be acknowledged, not a nearby command echo.
                name = match[1]
                if not re.search(r"\b" + re.escape(name) + r"$", response):
                    raise ValueError("wrong named phase receipt")
                markers.append(name)
            elif query and query == TIME_QUERY:
                match = CLOCK.fullmatch(response)
                if match is None:
                    raise ValueError("invalid actual world clock")
                now = int(match[1])
                if time_before is None:
                    time_before = now
                else:
                    if requested is None or now - time_before != requested:
                        raise ValueError("actual game clock did not advance by requested sprint")
                    ticks.append(requested)
                    time_before = requested = None
        elif PASS.fullmatch(line):
            if active is not None or pending is not None or traversed != expected:
                raise ValueError("claimed success before complete scenario")
            successes += 1
    wanted_markers = [MARKER.search(step)[1] for step in expected if MARKER.search(step)]
    wanted_ticks = [int(SPRINT.fullmatch(step)[1]) for step in expected if SPRINT.fullmatch(step)]
    if (traversed != expected or active is not None or pending is not None
            or time_before is not None or requested is not None or starts != 2 or stops != 2
            or successes != 1 or markers != wanted_markers or ticks != wanted_ticks):
        raise ValueError("incomplete actual native brewing revision receipt")
    return {"boots": starts, "markers": markers, "sprint_ticks": ticks,
            "acknowledged_steps": sum(expectation(step) is not None for step in expected),
            "log_sha256": hashlib.sha256(log).hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path, help="Retained scenario.ps1 console output")
    parser.add_argument("log", type=Path, help="Retained scenario.log, same run")
    args = parser.parse_args()
    try:
        result = verify(FIXTURE.read_text(encoding="utf-8"),
                        read(args.transcript).decode("utf-8-sig"), read(args.log))
    except (OSError, ValueError) as exc:
        parser.exit(1, f"Receipt refused: {exc}\n")
    print(f"Complete native brewing receipt: {result['boots']} boots, "
          f"{len(result['markers'])} named phases, {result['acknowledged_steps']} actual replies, "
          f"sprint ticks {result['sprint_ticks']}, raw log SHA256={result['log_sha256']}")


if __name__ == "__main__":
    main()
