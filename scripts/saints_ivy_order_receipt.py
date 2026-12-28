#!/usr/bin/env python3
"""Check an owned Ivy order/payment arm's actual scenario transcript and raw log."""

import argparse
import hashlib
from pathlib import Path
import re
import uuid

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/saints-ivy-order"
STEPS = ROOT / "tests/fixtures/scenario-steps"
STEP_NAMES = {
    "saints-ivy-order-setup",
    "saints-ivy-order-paid",
    "saints-ivy-order-cold",
}
NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
)
ACTOR = (5736, 20261228, 11, 99)
PLAYER_NAME = "ivy_order"
UUID_REPLY = re.compile(
    r"following entity data: \[I;\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*\]$"
)
PACKAGE = re.compile(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) saints-dragons\.mmc$")
PACKAGED = re.compile(
    r"\[scenario\] packaged-assets-only: 2 complete normal boots, "
    r"0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$"
)
ANSI = re.compile(r"\x1b\[[0-9;]*m")
LIMIT = 64 << 20


def offline_player_uuid():
    raw = uuid.UUID(
        bytes=hashlib.md5(("OfflinePlayer:" + PLAYER_NAME).encode(), usedforsecurity=False).digest(),
        version=3,
    ).bytes
    return tuple(int.from_bytes(raw[i:i + 4], "big", signed=True) for i in range(0, 16, 4))


def expected_steps(arm):
    if arm not in ("baseline", "candidate"):
        raise ValueError("unknown Ivy arm")

    def lines(path):
        return [
            line.strip() for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip() and not line.lstrip().startswith("#")
        ]

    result = []
    for line in lines(FIXTURE / f"{arm}.txt"):
        if line.startswith("steps "):
            name = line[6:]
            if name not in STEP_NAMES:
                raise ValueError("unexpected shared Ivy fixture")
            result.extend(lines(STEPS / f"{name}.txt"))
        else:
            result.append(line)
    return result


def actual_boot_ranges(raw, expected_sha):
    if re.fullmatch(r"[a-f0-9]{64}", expected_sha) is None:
        raise ValueError("invalid expected package digest")
    if any(marker in "\n".join(raw) for marker in NATIVE_STOP_FAILURES):
        raise ValueError("native stop failure in raw log")
    if any(re.search(r"panic|panicked|\[bot\] error", line, re.I) for line in raw):
        raise ValueError("runtime/bot failure in raw log")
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


def verify(arm, transcript, log, expected_sha, exit_code):
    if exit_code != 0:
        raise ValueError("scenario process did not exit successfully")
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

    expected = expected_steps(arm)
    if [step for step, _ in groups] != expected:
        raise ValueError("scenario transcript does not match the complete selected arm")
    if packaged != [(len(expected), hashlib.sha256(log).hexdigest())] or completed != [len(expected)]:
        raise ValueError("missing or mismatched terminal packaged-only receipt")

    boot = -1
    active = False
    raw_cursor = 0
    actor_reads = []
    player_reads = []
    for step, outputs in groups:
        if step == "start":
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
            try:
                # The runner prints this actual matched line from the raw log.
                # Require unique forward-only use inside its own normal boot.
                raw_cursor = raw.index(reply, raw_cursor, limits[boot][1]) + 1
            except ValueError as exc:
                raise ValueError("receipt absent/reordered in its raw boot log") from exc
            if step.endswith(" UUID"):
                m = UUID_REPLY.search(reply)
                if m is None:
                    raise ValueError("invalid UUID receipt")
                actual = tuple(int(field) for field in m.groups())
                if step.endswith(f" {PLAYER_NAME} UUID"):
                    player_reads.append((boot, actual))
                else:
                    actor_reads.append((boot, actual))

    if active or boot != 1:
        raise ValueError("incomplete normal boot sequence")
    if actor_reads != [(0, ACTOR), (0, ACTOR), (1, ACTOR)]:
        raise ValueError("missing or altered exact Ivy identity")
    player = offline_player_uuid()
    if player_reads != [(0, player), (1, player)] or player == ACTOR:
        raise ValueError("missing or altered offline player identity")
    return player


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
    p.add_argument("arm", choices=("baseline", "candidate"))
    p.add_argument("transcript", type=Path)
    p.add_argument("log", type=Path)
    p.add_argument("package_sha256")
    p.add_argument("exit_code_file", type=Path)
    args = p.parse_args()
    status = read_bounded(args.exit_code_file, 16).decode("ascii").strip()
    if status != "0":
        raise ValueError("scenario process exit code is not zero")
    player = verify(
        args.arm, read_bounded(args.transcript).decode("utf-8-sig"),
        read_bounded(args.log), args.package_sha256.lower(), int(status),
    )
    print(f"Validated {args.arm} order/payment receipt; exact Ivy UUID {ACTOR}, player {player}")
    print("Two normal boots, matching package digest, same paid offer/inventory and cold identity.")
    print("Fixed authored offers only; no stochastic RNG or GUI qualification.")


if __name__ == "__main__":
    main()
