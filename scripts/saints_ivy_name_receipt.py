#!/usr/bin/env python3
"""Validate owned matched Ivy name metadata and stopped memory receipts."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import struct
import uuid

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/saints-ivy-name"
STEPS = ROOT / "tests/fixtures/scenario-steps"
PLAYER = "ivy_name_probe"
ACTOR = (5755, 20261228, 6, 1)
KEY = "saints-dragons:ivy_memory"
PACKAGE = re.compile(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) saints-dragons\.mmc$")
BOOT = "[scenario] strict-boot loaded-mmc-count=1"
STOP = "[scenario] normal-stop exit-code=0"
UUID_REPLY = re.compile(
    r"following entity data: \[I;\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*\]$"
)
SCREEN = re.compile(r"\[bot\] screen: (.+)$")
NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
)
FAILURE = re.compile(
    r"panic|panicked|trapped|failed to register|invalid definition|\[bot\] error"
    r"|moddedmc: cannot read local asset JAR|moddedmc: using local(?:\s|$)", re.I
)
LIMIT = 64 << 20
TYPED = {
    "ascii": "IvyProbeA  IvyProbeB",
    "em": "IvyProbeA\u2003IvyProbeB",
    "nbsp": "IvyProbeA\u00a0IvyProbeB",
    "cutoff": "n" * 49 + "\u00a0Y",
}
BASELINE = {
    "ascii": "IvyProbeA IvyProbeB", "em": "IvyProbeA IvyProbeB",
    "nbsp": "IvyProbeA IvyProbeB", "cutoff": "n" * 49 + " Y",
}
CANDIDATE = {
    "ascii": "IvyProbeA IvyProbeB", "em": TYPED["em"], "nbsp": TYPED["nbsp"],
    "cutoff": "n" * 49 + "\u00a0",
}


def check(condition, message):
    if not condition:
        raise ValueError(message)


def offline_player_uuid():
    return uuid.UUID(
        bytes=hashlib.md5(("OfflinePlayer:" + PLAYER).encode(), usedforsecurity=False).digest(),
        version=3,
    )


def expected_steps(case):
    check(case in TYPED, "unknown Ivy input case")

    def lines(path):
        return [line.strip() for line in path.read_text(encoding="utf-8-sig").splitlines()
                if line.strip() and not line.lstrip().startswith("#")]

    result = []
    for line in lines(FIXTURE / f"{case}.txt"):
        if line.startswith("steps "):
            helper = line[6:]
            check(helper in ("saints-ivy-name-setup", "saints-ivy-name-cold"), "unknown helper")
            result.extend(lines(STEPS / f"{helper}.txt"))
        else:
            result.append(line)
    check([step for step in result if step.startswith("bot screen-click name_action ")]
          == ["bot screen-click name_action " + TYPED[case]], "wrong authored input")
    return result


def exact_json(text):
    def object_pairs(pairs):
        result = {}
        for key, value in pairs:
            check(key not in result, "duplicate JSON field")
            result[key] = value
        return result
    return json.loads(text, object_pairs_hook=object_pairs)


def own_saved_name(data, expected):
    """Decode only the owned Ivy key from the host's bounded flat byte-array NBT."""
    check(4 <= len(data) <= LIMIT, "invalid owned archive size")
    pos = 0

    def take(count):
        nonlocal pos
        check(0 <= count <= len(data) - pos, "truncated or negative archive field")
        chunk = data[pos:pos + count]
        pos += count
        return chunk

    check(take(3) == b"\x0a\x00\x00", "expected empty-name root compound")
    keys = set()
    owned = None
    while True:
        tag = take(1)
        if tag == b"\x00":
            break
        check(tag == b"\x07", "expected only byte-array tags")
        key = take(struct.unpack(">H", take(2))[0]).decode("ascii")
        check(key and key not in keys and len(keys) < 4096, "invalid or duplicate archive key")
        keys.add(key)
        size = struct.unpack(">i", take(4))[0]
        if key == KEY:
            owned = take(size)
        else:
            check(0 <= size <= len(data) - pos, "invalid other archive field length")
            pos += size
    check(pos == len(data) and owned is not None, "trailing or missing owned archive data")

    rows = exact_json(owned.decode("utf-8"))
    check(type(rows) is list and len(rows) == 1 and type(rows[0]) is dict,
          "expected exactly one owned fixture memory")
    row = rows[0]
    player = row.get("player")
    check(type(player) is list and len(player) == 16
          and all(type(v) is int and 0 <= v <= 255 for v in player)
          and bytes(player) == offline_player_uuid().bytes, "wrong saved fixture UUID")
    memory = row.get("memory")
    check(type(memory) is dict and memory.get("known") is True
          and type(memory.get("name")) is str and memory["name"] == expected,
          "wrong exact stopped remembered name")


def boot_ranges(raw, expected_package):
    check(re.fullmatch(r"[a-f0-9]{64}", expected_package) is not None,
          "invalid expected package digest")
    check(not any(marker in line for marker in NATIVE_STOP_FAILURES for line in raw)
          and not any(FAILURE.search(line) for line in raw), "native/runtime/local asset failure")
    ranges = []
    active = None
    for i, line in enumerate(raw):
        if line.startswith("[mods] SHA256 "):
            package = PACKAGE.fullmatch(line)
            check(active is None and package is not None and package[1].lower() == expected_package,
                  "wrong or repeated actual package")
            active = i + 1
        elif line.startswith("[scenario] normal-stop exit-code="):
            check(active is not None and line == STOP, "missing or failed normal stop")
            ranges.append((active, i))
            active = None
    check(active is None and len(ranges) == 2, "expected two exact normal boots")
    return ranges


def screen_state(reply):
    match = SCREEN.fullmatch(reply)
    check(match is not None, "not a real bot screen response")
    screen = exact_json(match[1])
    check(type(screen) is dict and screen.get("id") == "saintsdragons:ivy_dialogue",
          "wrong actual screen")
    state = screen.get("state")
    token = screen.get("token")
    check(type(state) is dict and type(token) is str and re.fullmatch(r"[1-9]\d*", token),
          "missing actual screen token/state")
    check(type(state.get("speaker_id")) is int and state["speaker_id"] >= 0
          and type(state.get("name_input")) is bool, "missing screen identity/input flag")
    return screen, state, token


def check_metadata_name(state, expected):
    # Inspect only the exact synthetic name fields of the localization metadata,
    # not copied or rendered dialogue text.
    rows = state.get("body_localized")
    choices = state.get("choices")
    check(type(rows) is list and type(choices) is list, "missing localization metadata")
    fields = [row.get("name") for row in rows if type(row) is dict]
    fields.extend(choice["label_localized"].get("name") for choice in choices
                  if type(choice) is dict and type(choice.get("label_localized")) is dict)
    check(bool(fields) and all(type(name) is str and name == expected for name in fields),
          "wrong exact remembered-name screen metadata")


def verify(arm, case, transcript, raw_bytes, expected_package, status):
    check(arm in ("baseline", "candidate") and case in TYPED, "unknown arm/case")
    check(status == 0, "strict scenario process must succeed")
    expected = (BASELINE if arm == "baseline" else CANDIDATE)[case]
    raw = [line.strip() for line in raw_bytes.decode("utf-8-sig").split("\n")]
    ranges = boot_ranges(raw, expected_package)
    groups = []
    pass_rows = []
    summaries = []
    for original in transcript.split("\n"):
        line = original.strip()
        check(not (line.startswith("FAIL:") or line.startswith("[FAIL]")), "failed transcript")
        if line.startswith("> "):
            groups.append((line[2:], []))
        elif groups:
            groups[-1][1].append(line)
        if line.startswith("[PASS]"):
            pass_rows.append(line)
        if line.startswith("Summary:"):
            summaries.append(line)
    check([step for step, _ in groups] == expected_steps(case), "wrong expanded scene")
    check(len(pass_rows) == 1 and re.fullmatch(
        rf"\[PASS\] {re.escape(case)}\.txt \(\d+(?:\.\d+)?s\)", pass_rows[0]),
        "missing exact scenario pass")
    check(len(summaries) == 1 and re.fullmatch(
        r"Summary: 1/1 passed in \d+(?:\.\d+)?s \(jobs=1\)", summaries[0]),
        "missing one fresh strict run summary")

    boot = -1
    cursor = 0
    active = False
    screens = []
    player_reads = []
    actor_reads = []
    stops = 0
    for step, output in groups:
        if step == "start":
            check(not active and boot < 1 and output.count(BOOT) == 1, "missing strict boot receipt")
            boot += 1
            cursor = ranges[boot][0]
            active = True
        elif step == "stop":
            check(active, "stop without boot")
            active = False
        elif step == r"expect ^\[scenario\] normal-stop exit-code=0$":
            check(not active and output.count("ok: " + STOP) == 1,
                  "missing exact transcript stop receipt")
            stops += 1
        elif step.startswith(("await ", "await-cmd ")):
            check(active, "assertion outside live boot")
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            matches = [line[4:] for line in output if line.startswith("ok: ")]
            check(len(matches) == 1 and re.search(pattern, matches[0], re.I),
                  "missing or mismatched actual assertion")
            reply = matches[0]
            if pattern.startswith("IVYN_"):
                marker = re.fullmatch(r"(IVYN_[A-Z0-9_]+)\$", pattern)
                check(marker is not None and not reply.startswith("[bot]")
                      and re.search(r"(?:^|\s)\[Server\] " + re.escape(marker[1]) + "$", reply),
                      "not an exact native marker")
            try:
                cursor = raw.index(reply, cursor, ranges[boot][1]) + 1
            except ValueError as exc:
                raise ValueError("assertion missing or reordered in raw boot") from exc
            if step.endswith(" UUID"):
                match = UUID_REPLY.search(reply)
                check(match is not None, "missing typed UUID")
                value = tuple(int(field) for field in match.groups())
                if step.endswith(f" {PLAYER} UUID"):
                    player_reads.append((boot, value))
                else:
                    actor_reads.append((boot, value))
            if pattern.startswith(r"\[bot\] screen:"):
                screens.append((boot, *screen_state(reply)))

    check(not active and boot == 1 and stops == 2, "incomplete normal lifecycle")
    player_words = struct.unpack(">4i", offline_player_uuid().bytes)
    check(player_reads == [(0, player_words), (1, player_words)]
          and actor_reads == [(0, ACTOR), (1, ACTOR)], "wrong actor/player identity")
    # The first screen is explicitly closed as in the existing authored route;
    # the reopened introduction is token-linked through the five choices and name response.
    check([entry[0] for entry in screens] == [0] * 8 + [1], "wrong actual screen sequence")
    prior = None
    speaker = None
    tokens = set()
    for i, (_, screen, state, token) in enumerate(screens[:8], 1):
        check(token not in tokens, "reused first-boot screen token")
        tokens.add(token)
        check(screen.get("replyTo") == (None if i in (1, 2) else prior),
              "wrong first-boot screen token link")
        if speaker is None:
            speaker = state["speaker_id"]
        check(speaker == state["speaker_id"], "speaker changed within first boot")
        check(state.get("choice_0") == f"saintsdragons:ivy/{i}/0",
              "wrong actual choice sequence")
        check(state["name_input"] == (i == 7), "wrong actual name-input screen")
        if i == 6:
            check(state.get("choice_1") == "saintsdragons:ivy/6/1", "missing actual name route")
        if i == 7:
            check(state.get("name_action") == "saintsdragons:ivy/7/0/name",
                  "missing actual free-text action")
        prior = token
    check_metadata_name(screens[7][2], expected)
    _, cold_screen, cold_state, _ = screens[8]
    check(cold_screen.get("replyTo") is None and cold_state["name_input"] is False,
          "cold screen was not a new remembered interaction")
    check_metadata_name(cold_state, expected)

    typed = "[bot] did: screen-click name_action "
    actual_sends = [line for line in raw if line.startswith(typed)]
    check(actual_sends == [typed + TYPED[case]]
          and actual_sends[0] in raw[ranges[0][0]:ranges[0][1]],
          "missing, wrong, repeated or cold typed packet acknowledgement")
    return expected


def bounded(path, limit=LIMIT):
    info = path.lstat()
    check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and 0 < info.st_size <= limit,
          "expected bounded regular owned file")
    with path.open("rb") as source:
        data = source.read(limit + 1)
    check(len(data) == info.st_size, "owned file changed or truncated")
    return data


def checked_file(path, digest):
    data = bounded(path)
    check(re.fullmatch(r"[a-f0-9]{64}", digest) is not None
          and hashlib.sha256(data).hexdigest() == digest, "owned SHA256 mismatch")
    return data


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("arm", choices=("baseline", "candidate"))
    p.add_argument("case", choices=tuple(TYPED))
    p.add_argument("transcript", type=Path)
    p.add_argument("log", type=Path)
    p.add_argument("archive", type=Path)
    p.add_argument("package_sha256")
    p.add_argument("log_sha256")
    p.add_argument("archive_sha256")
    p.add_argument("exit_code_file", type=Path)
    args = p.parse_args()
    status = bounded(args.exit_code_file, 16).decode("ascii").strip()
    check(status == "0", "strict process did not succeed")
    expected = verify(
        args.arm, args.case, bounded(args.transcript).decode("utf-8-sig"),
        checked_file(args.log, args.log_sha256.lower()), args.package_sha256.lower(), int(status),
    )
    # Only after the exact owned synthetic transcript/identity proof, read its
    # stopped archive. Never point this tool at an existing player/world.
    check(args.archive.parts[-3:] == ("world", "moddedmc", "saved_data.nbt"),
          "expected the owned world's native saved_data.nbt")
    own_saved_name(checked_file(args.archive, args.archive_sha256.lower()), expected)
    print(f"Validated {args.arm}/{args.case} owned metadata and exact cold saved-name receipt.")
    print("Matched build/package provenance remains a separate mandatory review.")


if __name__ == "__main__":
    main()
