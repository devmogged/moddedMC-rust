#!/usr/bin/env python3
"""Check an owned frozen Mossback byte arm, not a live gameplay claim."""

import argparse
import hashlib
from pathlib import Path
import re
import uuid

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/saints-mossback-byte"
PLAYER = "mossback_byte"
EXPECTED_AGES = {
    "baseline": [0, 0, -24000, 0, 0, 0],
    "candidate": [0, 0, -24000, -24000, -24000, 0],
}
NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
)
UUID_REPLY = re.compile(
    r"following entity data: \[I;\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*\]$"
)
AGE_REPLY = re.compile(r"following entity data: (-?(?:0|[1-9]\d*))$")
CLOCK_REPLY = re.compile(r"Completed overworld game time (\d+): (0|[1-9]\d*) tick\(s\)$")
TIME_REPLY = re.compile(r"The game time is (0|[1-9]\d*) tick\(s\)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) saints-dragons\.mmc$")
PACKAGED = re.compile(
    r"\[scenario\] packaged-assets-only: 1 complete normal boots, "
    r"0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$"
)
ANSI = re.compile(r"\x1b\[[0-9;]*m")
LIMIT = 64 << 20


def expected_steps(arm):
    if arm not in EXPECTED_AGES:
        raise ValueError("unknown Mossback arm")
    return [
        line.strip() for line in (FIXTURE / f"{arm}.txt").read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    ]


def offline_player_uuid():
    raw = uuid.UUID(
        bytes=hashlib.md5(("OfflinePlayer:" + PLAYER).encode(), usedforsecurity=False).digest(),
        version=3,
    ).bytes
    return tuple(int.from_bytes(raw[i:i + 4], "big", signed=True) for i in range(0, 16, 4))


def actual_boot_range(raw, expected_sha):
    if re.fullmatch(r"[a-f0-9]{64}", expected_sha) is None:
        raise ValueError("invalid expected package digest")
    if any(marker in "\n".join(raw) for marker in NATIVE_STOP_FAILURES):
        raise ValueError("native stop failure in raw log")
    if any(re.search(r"panic|panicked|\[bot\] error", line, re.I) for line in raw):
        raise ValueError("runtime/bot failure in raw log")
    packages = [(i, PACKAGE.fullmatch(line)) for i, line in enumerate(raw)
                if line.startswith("[mods] SHA256 ")]
    boots = [(i, line) for i, line in enumerate(raw)
             if line.startswith("[scenario] packaged-assets-only=")]
    stops = [(i, line) for i, line in enumerate(raw)
             if line.startswith("[scenario] normal-stop exit-code=")]
    if len(packages) != 1 or len(boots) != 1 or len(stops) != 1:
        raise ValueError("expected one complete package/boot/stop receipt")
    package_at, package = packages[0]
    boot_at, boot = boots[0]
    stop_at, stop = stops[0]
    if (package is None or package[1].lower() != expected_sha
            or boot != "[scenario] packaged-assets-only=1 boot=1"
            or stop != "[scenario] normal-stop exit-code=0"
            or not package_at < boot_at < stop_at):
        raise ValueError("wrong package, boot order or normal stop")
    return boot_at + 1, stop_at


def verify(arm, transcript, log, expected_sha, exit_code):
    if exit_code != 0:
        raise ValueError("scenario process did not exit successfully")
    raw = [line.strip() for line in log.decode("utf-8-sig").splitlines()]
    raw_cursor, stop_at = actual_boot_range(raw, expected_sha)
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
        raise ValueError("transcript does not match the complete selected arm")
    if packaged != [(len(expected), hashlib.sha256(log).hexdigest())] or completed != [len(expected)]:
        raise ValueError("missing or mismatched terminal packaged-only receipt")

    active = False
    actor_reads = []
    player_reads = []
    actor_ages = []
    clocks = []
    times = []
    for step, outputs in groups:
        if step == "start frozen":
            if active:
                raise ValueError("overlapping boot")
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
                raise ValueError("receipt outside running boot")
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            matches = [value[4:] for value in outputs if value.startswith("ok: ")]
            if len(matches) != 1 or not re.search(pattern, matches[0], re.I):
                raise ValueError("missing or mismatched command/expectation receipt")
            reply = matches[0]
            # A marker suffix alone can also match a command echo or an adjacent
            # prefix. The pinned console say source announces "[Server] <marker>".
            if pattern.startswith("MB_"):
                marker = re.fullmatch(r"(MB_[A-Z0-9_]+)\$", pattern)
                if (marker is None or reply.startswith("[bot]")
                        or re.search(r"(?:^|\s)\[Server\] " + re.escape(marker[1]) + r"$", reply) is None):
                    raise ValueError("marker is not an exact server announcement")
            try:
                raw_cursor = raw.index(reply, raw_cursor, stop_at) + 1
            except ValueError as exc:
                raise ValueError("receipt absent/reordered in the raw boot log") from exc
            if step.endswith(" UUID"):
                match = UUID_REPLY.search(reply)
                if match is None:
                    raise ValueError("invalid UUID receipt")
                actual = tuple(int(field) for field in match.groups())
                if any(not -(1 << 31) <= field < (1 << 31) for field in actual):
                    raise ValueError("invalid UUID word")
                if step.endswith(f" {PLAYER} UUID"):
                    player_reads.append(actual)
                else:
                    actor_reads.append(actual)
            elif step.endswith(" Age"):
                match = AGE_REPLY.search(reply)
                if match is None:
                    raise ValueError("invalid saved age receipt")
                actor_ages.append(int(match[1]))
            elif " && tick query completed " in step:
                match = CLOCK_REPLY.fullmatch(reply)
                if match is None:
                    raise ValueError("invalid completed-clock receipt")
                clocks.append((int(match[1]), int(match[2])))
            elif step.endswith(" && time query gametime"):
                match = TIME_REPLY.fullmatch(reply)
                if match is None:
                    raise ValueError("invalid ordinary clock receipt")
                times.append(int(match[1]))
    if active or player_reads != [offline_player_uuid()]:
        raise ValueError("incomplete boot or altered offline player identity")
    if (len(actor_reads) != 12 or any(a != b for a, b in zip(actor_reads[::2], actor_reads[1::2]))
            or len(set(actor_reads[::2])) != 6 or player_reads[0] in actor_reads):
        raise ValueError("missing, repeated or changed actor UUID")
    if actor_ages != EXPECTED_AGES[arm]:
        raise ValueError("wrong six saved age outcomes")
    if ([token for token, _ in clocks] != list(range(701, 708))
            or times != [age for _, age in clocks] or len(set(times)) != 1):
        raise ValueError("not one unchanged completed/ordinary frozen clock")
    return tuple(actor_ages), tuple(actor_reads[::2]), times[0]


def read_bounded(path, limit=LIMIT):
    if not 0 < path.stat().st_size <= limit:
        raise ValueError("missing or oversized owned receipt")
    with path.open("rb") as source:
        data = source.read(limit + 1)
    if len(data) > limit:
        raise ValueError("oversized owned receipt")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arm", choices=tuple(EXPECTED_AGES))
    parser.add_argument("transcript", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("package_sha256")
    parser.add_argument("exit_code_file", type=Path)
    args = parser.parse_args()
    status = read_bounded(args.exit_code_file, 16).decode("ascii").strip()
    if status != "0":
        raise ValueError("scenario process exit code is not zero")
    ages, actors, game_time = verify(
        args.arm, read_bounded(args.transcript).decode("utf-8-sig"),
        read_bounded(args.log), args.package_sha256.lower(), int(status),
    )
    print(f"Validated {args.arm} six frozen saved-age receipts: {ages}, game time {game_time}")
    print(f"Six distinct actors: {actors}")
    print("Receipt structure only; matched actual source/package and runtime provenance still required.")


if __name__ == "__main__":
    main()
