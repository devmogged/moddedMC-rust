#!/usr/bin/env python3
"""Validate an owned Ivy restock interval scenario receipt, not a game run."""

import argparse
import hashlib
from pathlib import Path
import re
import uuid

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/saints-ivy-restock"
STEPS = ROOT / "tests/fixtures/scenario-steps"
STEP_NAMES = {"saints-ivy-restock-open", "saints-ivy-restock-cold"}
PLAYER = "ivy_restock"
ACTOR = (5771, 20261228, 17, 91)
INTERVAL = {"low": 19, "high": 72001}
BOUNDS = {"low": 20, "high": 72000}
STOP_FAILURES = (
    "Failed to save",
    "Failed flushing chunk data",
    "Failed flushing entity data",
    "Failed flushing due regions",
    "Failed syncing idle regions",
    "Failed writing Chunk to disk",
    "Failed writing region file",
    "Failed to join map save task during shutdown",
)
FAILURE = re.compile(r"panic|panicked|failed to register|\[bot\] error", re.I)
ANSI = re.compile(r"\x1b\[[0-9;]*m")
UUID_REPLY = re.compile(
    r"following entity data: \[I;\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*\]$"
)
LONG_REPLY = re.compile(r"following entity data: (-?(?:0|[1-9]\d*))L$")
CLOCK_REPLY = re.compile(r"Completed overworld game time (\d+): (0|[1-9]\d*) tick\(s\)$")
TIME_REPLY = re.compile(r"The game time is (0|[1-9]\d*) tick\(s\)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) saints-dragons\.mmc$")
PACKAGED = re.compile(
    r"\[scenario\] packaged-assets-only: 2 complete normal boots, "
    r"0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$"
)
LIMIT = 64 << 20


def offline_uuid():
    raw = uuid.UUID(
        bytes=hashlib.md5(("OfflinePlayer:" + PLAYER).encode(), usedforsecurity=False).digest(),
        version=3,
    ).bytes
    return tuple(int.from_bytes(raw[i:i + 4], "big", signed=True) for i in range(0, 16, 4))


def expected_config(bound):
    return f"[ivy]\nivyRestockInterval = {INTERVAL[bound]}\n".encode("ascii")


def expected_steps(bound):
    if bound not in INTERVAL:
        raise ValueError("unknown restock config")
    if (FIXTURE / f"{bound}.toml").read_bytes() != expected_config(bound):
        raise ValueError("authored config no longer matches the declared control")

    def lines(path):
        return [
            line.strip() for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip() and not line.lstrip().startswith("#")
        ]

    result = []
    for line in lines(FIXTURE / f"{bound}.txt"):
        if line.startswith("steps "):
            name = line[6:]
            if name not in STEP_NAMES:
                raise ValueError("unexpected shared restock fixture")
            result.extend(lines(STEPS / f"{name}.txt"))
        else:
            result.append(line)
    return result


def actual_boot_ranges(raw, expected_sha):
    if re.fullmatch(r"[a-f0-9]{64}", expected_sha) is None:
        raise ValueError("invalid expected package digest")
    if any(marker in "\n".join(raw) for marker in STOP_FAILURES):
        raise ValueError("native stop failure in raw log")
    if any(FAILURE.search(line) for line in raw):
        raise ValueError("runtime/bot failure in raw log")
    if any(re.search(r"moddedmc: (?:using local |cannot read local asset JAR)", line, re.I)
           for line in raw):
        raise ValueError("local asset admission/failure in raw log")
    pending = False
    active = None
    ranges = []
    for i, line in enumerate(raw):
        if line.startswith("[mods] SHA256 "):
            match = PACKAGE.fullmatch(line)
            if pending or active is not None or match is None or match[1].lower() != expected_sha:
                raise ValueError("wrong, extra or repeated actual boot package")
            pending = True
        elif line.startswith("[scenario] packaged-assets-only="):
            if (not pending or active is not None
                    or line != f"[scenario] packaged-assets-only=1 boot={len(ranges) + 1}"):
                raise ValueError("missing or misplaced actual boot package")
            active = i + 1
            pending = False
        elif line.startswith("[scenario] normal-stop exit-code="):
            if active is None or line != "[scenario] normal-stop exit-code=0":
                raise ValueError("missing or failed normal stop")
            ranges.append((active, i))
            active = None
    if pending or active is not None or len(ranges) != 2:
        raise ValueError("expected two exact normal boot/stop receipts")
    return ranges


def verify(product, bound, transcript, log, expected_sha, exit_code, retained_config):
    if product not in ("baseline", "candidate") or bound not in INTERVAL:
        raise ValueError("unknown product or config arm")
    if exit_code != 0 or retained_config != expected_config(bound):
        raise ValueError("scenario exit or retained config does not match the arm")
    # Compare actual retained raw bytes; normalized lines only correlate output.
    raw = [line.strip() for line in log.decode("utf-8-sig").splitlines()]
    limits = actual_boot_ranges(raw, expected_sha)
    groups = []
    packaged = []
    completed = []
    for original in transcript.splitlines():
        line = ANSI.sub("", original).strip()
        if line.startswith("FAIL:"):
            raise ValueError("scenario transcript contains a failure")
        if line.startswith("> "):
            groups.append((line[2:], []))
        elif groups:
            groups[-1][1].append(line)
        if match := PACKAGED.fullmatch(line):
            packaged.append((len(groups), match[1].lower()))
        if line.startswith("all checks passed; log:"):
            completed.append(len(groups))
    expected = expected_steps(bound)
    if [step for step, _ in groups] != expected:
        raise ValueError("transcript does not match the complete selected scenario")
    if packaged != [(len(expected), hashlib.sha256(log).hexdigest())] or completed != [len(expected)]:
        raise ValueError("missing or mismatched terminal packaged-only receipt")

    boot = -1
    active = False
    raw_cursor = 0
    actors, players, inventory, clocks, times = [], [], [], [], []
    generations, deadlines, dialog_ids, clicks = [], [], [], []
    for step, outputs in groups:
        if step in ("start", "start frozen"):
            if active:
                raise ValueError("overlapping scenario boots")
            boot += 1
            if boot >= len(limits):
                raise ValueError("unexpected scenario boot")
            raw_cursor, _ = limits[boot]
            active = True
        elif step == "stop":
            if not active:
                raise ValueError("stop without active boot")
            active = False
        elif step.startswith("reject-log "):
            if active or outputs.count("ok: none") != 1:
                raise ValueError("missing post-stop rejection check")
        elif step.startswith(("await ", "await-cmd ")):
            if not active:
                raise ValueError("receipt outside a running boot")
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            matches = [value[4:] for value in outputs if value.startswith("ok: ")]
            if len(matches) != 1 or not re.search(pattern, matches[0], re.I):
                raise ValueError("missing or mismatched command/expectation receipt")
            reply = matches[0]
            if pattern.startswith("IR_"):
                marker = re.fullmatch(r"(IR_[A-Z_]+)\$", pattern)
                if (marker is None or reply.startswith("[bot]")
                        or re.search(r"(?:^|\s)\[Server\] " + re.escape(marker[1]) + r"$", reply) is None):
                    raise ValueError("marker is not an exact server announcement")
            try:
                raw_cursor = raw.index(reply, raw_cursor, limits[boot][1]) + 1
            except ValueError as exc:
                raise ValueError("receipt absent/reordered in its raw boot log") from exc
            if step.endswith(" UUID"):
                m = UUID_REPLY.search(reply)
                if m is None:
                    raise ValueError("invalid UUID receipt")
                actual = tuple(int(field) for field in m.groups())
                (players if step.endswith(f" {PLAYER} UUID") else actors).append((boot, actual))
            elif step.endswith(f" {PLAYER} Inventory"):
                if re.search(r"following entity data: \[\s*\]$", reply) is None:
                    raise ValueError("nonempty player inventory")
                inventory.append(boot)
            elif step.endswith(".generation") or step.endswith(".next_restock"):
                m = LONG_REPLY.search(reply)
                if m is None or not -(1 << 63) <= int(m[1]) < (1 << 63):
                    raise ValueError("missing or non-Long restock field")
                target = generations if step.endswith(".generation") else deadlines
                target.append((boot, int(m[1])))
            elif " && tick query completed " in step:
                m = CLOCK_REPLY.search(reply)
                if m is None or int(m[1]) != int(step.rsplit(" ", 1)[1]):
                    raise ValueError("wrong completed-clock token")
                clocks.append((boot, int(m[2])))
            elif step.endswith(" && time query gametime"):
                m = TIME_REPLY.search(reply)
                if m is None:
                    raise ValueError("missing ordinary game time")
                times.append((boot, int(m[1])))
            elif pattern.startswith(r"\[bot\] dialog:"):
                choice = int(pattern.rsplit("/", 1)[1])
                ids = re.findall(r"saintsdragons:ivy/(\d+)/" + str(choice) + r"(?!\d)", reply)
                if len(set(ids)) != 1 or len(ids) != 1:
                    raise ValueError("dialog did not expose one exact selected action")
                dialog_ids.append((boot, int(ids[0]), choice))
            elif pattern.startswith(r"^\[bot\] matched dialog action:"):
                m = re.fullmatch(r"\[bot\] matched dialog action: saintsdragons:ivy/(\d+)/([012])", reply)
                if m is None:
                    raise ValueError("wrong actual selected action")
                clicks.append((boot, int(m[1]), int(m[2])))

    if active or boot != 1:
        raise ValueError("incomplete normal boot sequence")
    if actors != [(0, ACTOR), (0, ACTOR), (1, ACTOR)]:
        raise ValueError("missing or altered exact Ivy identity")
    player = offline_uuid()
    if players != [(0, player), (1, player)] or player == ACTOR or inventory != [0, 0, 1]:
        raise ValueError("wrong player identity or no-payment inventory receipt")
    if (len(dialog_ids) != 3 or dialog_ids != clicks
            or [(b, choice) for b, _, choice in clicks] != [(0, 2), (0, 1), (0, 0)]
            or len({nonce for _, nonce, _ in clicks}) != 3):
        raise ValueError("ordinary selected dialogue route changed")
    if (len(clocks) != 3 or clocks != times or [b for b, _ in clocks] != [0, 0, 1]
            or clocks[0] != clocks[1]):
        raise ValueError("opening did not stay on one frozen, completed overworld tick")
    elapsed = 24000 if product == "baseline" else BOUNDS[bound]
    expected_deadline = clocks[0][1] + elapsed
    if (len(generations) != 2 or generations != [(0, generations[0][1]), (1, generations[0][1])]
            or deadlines != [(0, expected_deadline), (1, expected_deadline)]):
        raise ValueError("wrong initial interval or altered cold-generation/deadline")
    return elapsed, expected_deadline


def read_bounded(path, limit=LIMIT):
    if not 0 < path.stat().st_size <= limit:
        raise ValueError("missing or oversized owned receipt")
    with path.open("rb") as source:
        data = source.read(limit + 1)
    if len(data) > limit:
        raise ValueError("oversized owned receipt")
    return data


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("product", choices=("baseline", "candidate"))
    p.add_argument("bound", choices=INTERVAL)
    p.add_argument("transcript", type=Path)
    p.add_argument("log", type=Path)
    p.add_argument("package_sha256")
    p.add_argument("exit_code_file", type=Path)
    p.add_argument("retained_config", type=Path)
    args = p.parse_args()
    status = read_bounded(args.exit_code_file, 16).decode("ascii").strip()
    if status != "0":
        raise ValueError("scenario process exit code is not zero")
    delta, deadline = verify(
        args.product, args.bound, read_bounded(args.transcript).decode("utf-8-sig"),
        read_bounded(args.log), args.package_sha256.lower(), int(status),
        read_bounded(args.retained_config, 4096),
    )
    print(f"Validated owned {args.product}/{args.bound} receipt: interval {delta}, deadline {deadline}")
    print("Two normal boots, exact actor/player identity and retained saved deadline.")
    print("No actual expiry, payment, RNG or graphical qualification inferred by the verifier.")


if __name__ == "__main__":
    main()
