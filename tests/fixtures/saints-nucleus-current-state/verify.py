#!/usr/bin/env python3
"""Bind the future controller stale-position scene to actual native receipts.

Authored source and synthetic tests are not an execution of this scene.
"""
import argparse
import hashlib
from pathlib import Path
import re
import struct

SCENE = Path(__file__).with_name("scenario.txt")
LIMIT = 64 << 20
PACKAGE_LIMIT = 512 << 20
A = "1026 200 1027"
B = "1026 200 1024"
TOKENS = (201, 202, 203, 204, 205, 206)
MARKERS = (
    "NG_ITEM_PLACEMENT", "NG_A_PLACED", "NG_B_PLACED", "NG_BEFORE_START",
    "NG_AFTER_START", "NG_BEFORE_REPLACE", "NG_ITEM_REPLACE", "NG_B_REPLACED",
    "NG_BEFORE_CANCEL", "NG_AFTER_CANCEL",
)
FENCES = ("NG_START_FENCE", "NG_CANCEL_FENCE")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
INFO = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(INFO + r"(?:\[Not Secure\]\s+)?\[Server\] (NG_[A-Z_]+)")
UUID = re.compile(
    r"tester has the following entity data: \[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\]"
)
BYTES = re.compile(r"\[(-?[0-9]+b(?:,\s*-?[0-9]+b){15})\]")
CLOCK = re.compile(r"The game time is (0|[1-9][0-9]*) tick\(s\)")
COMPLETED = re.compile(r"Completed overworld game time ([1-9][0-9]*): (0|[1-9][0-9]*) tick\(s\)")
LONG = re.compile(r"(0|[1-9][0-9]*)L")
READY = re.compile(INFO + r"Started server; took(?:\s|$)")
LOADED = re.compile(INFO + r"moddedmc: loaded (\S+) \S+ from (.+)")
SUMMARY = re.compile(INFO + r"moddedmc: loaded (\d+) mods in ")
STAMP = re.compile(
    r"\[scenario\] packaged-assets-only: 1 complete normal boots, "
    r"0 local asset JAR admission/failure lines, log SHA256=([0-9a-fA-F]{64})"
)

# The exact 8619 engine's save/flush failure paths can log without a
# nonzero process exit. Keep these storage prefixes case-sensitive.
DISK_FAILURE = re.compile(
    r"Failed to save|Failed flushing (?:chunk data|entity data|due regions)"
    r"|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file"
    r"|Failed to join map save task(?::| during shutdown:)"
)

FORBIDDEN = re.compile(
    r"moddedmc: (?:using local |cannot read local asset JAR|\S+(?:: registration failed| failed to register))"
    r"|panicked|could not register|\[bot\] error", re.IGNORECASE,
)


def directives():
    return [line.strip() for line in SCENE.read_text(encoding="utf-8").splitlines()
            if line.strip() and not line.lstrip().startswith("#")]


def normalized(line):
    return ANSI.sub("", line).strip()


def verify_package_epoch(log, expected):
    """Return only the one counted, ready-to-normal-stop package epoch."""
    if re.fullmatch(r"[0-9a-f]{64}", expected) is None:
        raise ValueError("invalid expected package digest")
    state = 0
    loaded = False
    summary = None
    epoch = []
    for raw in log.decode("utf-8-sig").splitlines():
        line = normalized(raw)
        if FORBIDDEN.search(line) or DISK_FAILURE.search(line):
            raise ValueError("forbidden native log admission/failure")
        if line.startswith("[mods] SHA256 "):
            match = re.fullmatch(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) saints-dragons\.mmc", line)
            if state != 0 or match is None or match[1].lower() != expected:
                raise ValueError("wrong, repeated or extra package stamp")
            state = 1
        elif line.startswith("[scenario] packaged-assets-only="):
            if state != 1 or line != "[scenario] packaged-assets-only=1 boot=1":
                raise ValueError("wrong packaged-only boundary")
            state = 2
        elif match := LOADED.fullmatch(line):
            name, path = match.groups()
            if (state != 2 or loaded or name != "saints-dragons" or
                    re.split(r"[/\\]", path)[-1] != "saints-dragons.mmc"):
                raise ValueError("wrong or extra loaded package")
            loaded = True
        elif match := SUMMARY.match(line):
            if state != 2 or summary is not None or match[1] != "1":
                raise ValueError("wrong actual package count")
            summary = line
        elif READY.match(line):
            if state != 2 or not loaded or not summary:
                raise ValueError("missing or repeated readiness")
            state = 3
        elif line.startswith("[scenario] normal-stop exit-code="):
            if state != 3 or line != "[scenario] normal-stop exit-code=0":
                raise ValueError("missing or unsuccessful normal stop")
            state = 4
        elif state == 3:
            epoch.append(line)
    if state != 4:
        raise ValueError("incomplete actual package epoch")
    return summary, epoch


def owner_bytes(reply, pos):
    prefix = ", ".join(pos.split()) + " has the following block data: "
    match = BYTES.fullmatch(reply.removeprefix(prefix)) if reply.startswith(prefix) else None
    if match is None:
        raise ValueError("wrong block or signed-byte owner reply")
    values = [int(v[:-1]) for v in match[1].split(",")]
    if any(not -128 <= v <= 127 for v in values):
        raise ValueError("invalid native signed owner byte")
    return bytes(v & 255 for v in values)


def number(regex, reply):
    match = regex.fullmatch(reply)
    if match is None or not 0 <= int(match[1]) < (1 << 31) - 1200:
        raise ValueError("invalid native age or bounded timer")
    return int(match[1])


def verify(transcript, log, package_sha):
    startup_summary, epoch = verify_package_epoch(log, package_sha)
    expected = directives()
    seen, markers, fences, clocks, completed = [], [], [], [], []
    owners = {A: [], B: []}
    timers = {"next_action": [], "cooldown_until": []}
    player = None
    phase = cursor = passed = terminal = 0
    pending = None
    boot_pending = False
    packaged = []
    for raw in transcript.splitlines():
        line = normalized(raw)
        if line.startswith("FAIL:"):
            raise ValueError("failed actual scenario step")
        if line.startswith("> "):
            if boot_pending:
                raise ValueError("missing actual startup summary receipt")
            if pending is not None:
                raise ValueError("missing action-owned receipt")
            directive = line[2:]
            if len(seen) >= len(expected) or directive != expected[len(seen)]:
                raise ValueError("transcript did not execute exact authored scene")
            seen.append(directive)
            if directive == "start":
                if phase != 0:
                    raise ValueError("repeated start")
                phase = 1
                boot_pending = True
            elif directive == "stop":
                if phase != 1:
                    raise ValueError("stop outside active boot")
                phase = 2
            elif directive.startswith(("await ", "await-cmd ")):
                if phase != 1:
                    raise ValueError("await outside actual ready boot")
                verb, _, pattern = directive.split(" ", 2)
                query = ""
                if verb == "await-cmd":
                    pattern, query = pattern.split(" && ", 1)
                pending = pattern, query
            elif directive.startswith("reject-log "):
                if phase != 2:
                    raise ValueError("terminal log guard before stop")
                pending = None, None
            continue
        if line.startswith("ok:"):
            if boot_pending:
                if phase != 1 or pending is not None or line[3:].strip() != startup_summary:
                    raise ValueError("wrong actual startup summary receipt")
                boot_pending = False
                continue
            if pending is None:
                raise ValueError("unbound assertion reply")
            pattern, query = pending
            pending = None
            reply = line[3:].strip()
            if pattern is None:
                if reply != "none" or terminal:
                    raise ValueError("wrong terminal reject-log receipt")
                terminal = 1
                continue
            if re.search(pattern, reply, re.IGNORECASE) is None:
                raise ValueError("wrong authored assertion reply")
            try:
                cursor = epoch.index(reply, cursor) + 1
            except ValueError as error:
                raise ValueError("assertion absent or out of order in actual ready boot") from error
            if query.startswith("execute ") and " run say " in query:
                name = query.rsplit(" run say ", 1)[1]
                match = MARKER.fullmatch(reply)
                if match is None or match[1] != name:
                    raise ValueError("wrong actual native condition marker")
                markers.append(name)
            elif query == "data get entity tester UUID":
                match = UUID.fullmatch(reply)
                if player is not None or match is None:
                    raise ValueError("wrong or repeated actual player identity")
                values = [int(v) for v in match.groups()]
                if not any(values) or any(not -(1 << 31) <= v < 1 << 31 for v in values):
                    raise ValueError("invalid actual player UUID")
                player = struct.pack(">iiii", *values)
            elif query == "time query gametime":
                clocks.append(number(CLOCK, reply))
            elif query.startswith("tick query completed "):
                match = COMPLETED.fullmatch(reply)
                token = int(query.rsplit(" ", 1)[1])
                if (match is None or int(match[1]) != token or
                        not 0 <= int(match[2]) < (1 << 31) - 1200):
                    raise ValueError("wrong completed-clock token or age")
                completed.append((token, int(match[2])))
            elif query in (f"data get block {A} owner", f"data get block {B} owner"):
                pos = A if query == f"data get block {A} owner" else B
                owners[pos].append(owner_bytes(reply, pos))
            elif query in (f"data get block {A} next_action", f"data get block {A} cooldown_until"):
                prefix = ", ".join(A.split()) + " has the following block data: "
                if not reply.startswith(prefix):
                    raise ValueError("wrong timer location")
                timers[query.rsplit(" ", 1)[1]].append(number(LONG, reply[len(prefix):]))
            elif not query and any(reply.endswith(fence) for fence in FENCES):
                match = re.fullmatch(r"\[bot\] chat: [ -~]{0,96}(NG_(?:START|CANCEL)_FENCE)", reply)
                if match is None:
                    raise ValueError("wrong actual connection fence")
                fences.append(match[1])
        elif match := STAMP.fullmatch(line):
            if phase != 2 or not terminal or pending is not None:
                raise ValueError("packaged receipt before terminal guard")
            packaged.append(match[1].lower())
        elif line.startswith("all checks passed; log:"):
            if phase != 2 or packaged != [hashlib.sha256(log).hexdigest()]:
                raise ValueError("successful result before bound terminal/package receipt")
            passed += 1
    if seen != expected or phase != 2 or boot_pending or pending is not None or terminal != 1 or passed != 1:
        raise ValueError("incomplete actual scene")
    if packaged != [hashlib.sha256(log).hexdigest()] or markers != list(MARKERS) or fences != list(FENCES):
        raise ValueError("missing or mismatched package/condition/connection receipts")
    if player is None or owners[A] != [player] * 3 or owners[B] != [player] * 6:
        raise ValueError("actual owner identity or authored replacement owner changed")
    if len(clocks) != 6 or completed != list(zip(TOKENS, clocks, strict=True)):
        raise ValueError("wrong adjacent completed-clock pairs")
    initial, prestart, started, advanced, precancel, cancelled = clocks
    if (not initial == prestart == started or advanced != initial + 50 or
            not advanced == precancel == cancelled or timers["next_action"] != [initial + 220] or
            timers["cooldown_until"] != [cancelled + 1200]):
        raise ValueError("wrong actual frozen interval, start or cancellation time")
    return player, initial, cancelled


def read(path):
    if not 0 < path.stat().st_size <= LIMIT:
        raise ValueError("missing or oversized receipt")
    with path.open("rb") as source:
        data = source.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        raise ValueError("missing or oversized receipt")
    return data


def package_digest(path):
    if not 0 < path.stat().st_size <= PACKAGE_LIMIT:
        raise ValueError("missing or oversized exact package")
    digest = hashlib.sha256()
    total = 0
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1 << 20), b""):
            total += len(chunk)
            if total > PACKAGE_LIMIT:
                raise ValueError("oversized exact package")
            digest.update(chunk)
    if not total:
        raise ValueError("empty exact package")
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    owner, start, cancelled = verify(
        read(args.transcript).decode("utf-8-sig"), read(args.log), package_digest(args.package)
    )
    print(f"Actual owner {owner.hex()}, frozen start {start}, cancellation {cancelled}")
    print("Both controller conditions and the authored replacement's selected fields were observed.")


if __name__ == "__main__":
    main()
