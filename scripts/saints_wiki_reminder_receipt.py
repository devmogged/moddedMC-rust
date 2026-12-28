"""Offline, exact-profile wiki-reminder receipt checks; never start a game or open the URL."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import struct
import uuid

ROOT = Path(__file__).resolve().parents[1] / "tests/fixtures/saints-wiki-reminder-record"
KEY = "saints-dragons:wiki_reminders"
SENTINEL = "fixture:wiki_sentinel"
SENTINEL_BYTES = b"synthetic-wiki-sentinel-v1"
TRANSLATION = "saintsdragons.message.wiki_prompt"
URL = "https://raevyx.miraheze.org/wiki/Main_Page"  # packet metadata only
CONFIG = "server/config/saints-dragons/server/servercommon.toml"
ARCHIVE = "server/world/moddedmc/saved_data.nbt"
LOG_LIMIT = 64 << 20
REPORT_LIMIT = 4 << 20
CONFIG_LIMIT = 4096
CONFIG_BYTES = (b"# Explicit synthetic wiki reminder control; no external URL is opened.\n"
                b"[gameplay]\nwikiReminderEnabled = true\n")
REJECT = r"(?i)panicked|Unknown or incomplete command|Failed to load resource pack|\[bot\] error|Saint's Dragons: (invalid|cannot read).*servercommon\.toml"
NATIVE_STOP_FAILURES = ("Failed to save", "Failed to flush", "Failed to write chunk",
                        "Failed to write region")
ARMS = ("baseline-malformed", "candidate-malformed", "baseline-valid", "candidate-valid")
VALID = (("WikiValid", 0, "WRM_VALID_FIRST", True),
         ("WikiValid", 1, "WRM_VALID_COLD", False),
         ("WikiOther", 1, "WRM_VALID_OTHER", True))
HEADER = ("seed 5719", "area -4 145 -4 4 155 4", "properties gamemode=survival",
          "properties save-player-data=true", "gamerules deterministic",
          "config-file servercommon.toml saints-dragons/server/servercommon.toml")


def check(condition, message):
    if not condition:
        raise ValueError(message)


def offline_id(name):
    # Pinned Java offline profile: name-based MD5 UUID version 3.
    return uuid.UUID(bytes=hashlib.md5(("OfflinePlayer:" + name).encode("ascii"),
                                       usedforsecurity=False).digest(), version=3)


def uuid_set_json(names):
    return json.dumps(sorted([list(offline_id(name).bytes) for name in names]),
                      separators=(",", ":")).encode("ascii")


def malformed_bytes():
    return json.dumps([[1] * 16, [3] * 15], separators=(",", ":")).encode("ascii")


def fixture_bytes():
    # The only authored binary: an empty-name Java NBT compound of two byte arrays.
    values = {SENTINEL: SENTINEL_BYTES, KEY: malformed_bytes()}
    out = bytearray(b"\x0a\x00\x00")
    for key, value in sorted(values.items()):
        name = key.encode("ascii")
        out.extend(b"\x07" + struct.pack(">H", len(name)) + name)
        out.extend(struct.pack(">i", len(value)) + value)
    return bytes(out + b"\x00")


def decode_archive(data):
    """Strict bounded ASCII-key subset of the current host's flat NBT archive."""
    check(4 <= len(data) <= LOG_LIMIT, "invalid archive size")
    pos = 0

    def take(count):
        nonlocal pos
        check(0 <= count <= len(data) - pos, "truncated or negative archive field")
        result = data[pos:pos + count]
        pos += count
        return result

    check(take(3) == b"\x0a\x00\x00", "expected empty-name root compound")
    values = {}
    while True:
        tag = take(1)
        if tag == b"\x00":
            break
        check(tag == b"\x07", "expected only byte-array tags")
        key = take(struct.unpack(">H", take(2))[0]).decode("ascii")
        check(key and key not in values and len(values) < 4096, "invalid or duplicate archive key")
        size = struct.unpack(">i", take(4))[0]
        values[key] = take(size)
    check(pos == len(data), "trailing archive bytes")
    return values


def observations(arm):
    check(arm in ARMS, "unknown arm")
    if arm.endswith("-valid"):
        return VALID
    return (("WikiProbe", 0, "WRM_MAL", arm == "baseline-malformed"),)


def join_actions(name, marker):
    ints = ",".join(str(x) for x in struct.unpack(">4i", offline_id(name).bytes))
    return (f"bot join {name}",
            f"cmd execute if entity @a[name={name},nbt={{UUID:[I;{ints}]}}] run say {marker}_ID",
            f"expect {marker}_ID$",
            f'cmd tellraw {name} {{"text":"{marker}_FENCE"}}',
            f"bot {name} physics manual")


def authored_lines(arm, text):
    rows = [(number, line.strip()) for number, line in enumerate(text.splitlines(), 1)
            if line.strip() and not line.lstrip().startswith("#")]
    expected = list(HEADER)
    malformed = arm.endswith("-malformed")
    if malformed:
        expected.append("world-file malformed-input.nbt moddedmc/saved_data.nbt")
    expected.append("start")
    boot = 0
    for name, next_boot, marker, _ in observations(arm):
        if next_boot != boot:
            expected.append("restart")
            boot = next_boot
        expected.extend(join_actions(name, marker))
    expected.extend(("reject-log " + REJECT, "stop"))
    check([line for _, line in rows] == expected, "unexpected authored fixture steps")
    return rows[len(HEADER) + int(malformed):]


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        check(key not in result, "duplicate report key")
        result[key] = value
    return result


def reject_constant(value):
    raise ValueError("nonfinite report value: " + value)


def peer_path(name, boot):
    return f"server/bot-{name}-{boot}.log"


def console_names(arm):
    return ("console-1.log", "console.log") if arm.endswith("-valid") else ("console.log",)


def check_report(arm, text, report):
    steps = authored_lines(arm, text)
    check(isinstance(report, dict) and report.get("status") == "PASS"
          and "error" in report and report["error"] is None, "report not a complete pass")
    rows = report.get("steps")
    check(isinstance(rows, list) and len(rows) == len(steps), "incomplete report steps")
    for step, (number, line) in zip(rows, steps):
        check(isinstance(step, dict) and type(step.get("line")) is int and step["line"] == number
              and step.get("step") == line and step.get("status") == "PASS"
              and "detail" in step and step["detail"] is None and "result" in step,
              "wrong or nonpassing authored step")
        result = step["result"]
        if line.startswith("bot join "):
            check(result == {"peer": line.split()[-1]}, "missing exact join receipt")
        elif line.startswith("bot "):
            check(result == {"peer": line.split()[1], "action": "physics manual"},
                  "missing exact post-join bot fence")
        elif line.startswith("expect "):
            marker = line.split()[1].removesuffix("$")
            check(isinstance(result, dict) and isinstance(result.get("line"), str)
                  and result["line"].endswith(marker) and "run say" not in result["line"],
                  "missing exact player identity receipt")
        elif line.startswith("reject-log "):
            check(result == {"checked_server_console_logs": list(console_names(arm))},
                  "missing terminal console scan")
        elif line in ("start", "restart", "stop"):
            check(result is None, "unexpected lifecycle step receipt")
        else:
            check(isinstance(result, dict) and isinstance(result.get("output"), list),
                  "missing server command receipt")
    paths = report.get("artifacts")
    check(isinstance(paths, list) and all(isinstance(path, str) for path in paths),
          "invalid artifact report")
    retained = {path.replace("\\", "/") for path in paths}
    expected = {f"server/{name}" for name in console_names(arm)}
    expected.update(peer_path(name, boot) for name, boot, _, _ in observations(arm))
    check(expected <= retained, "missing owned console or peer artifacts")


def check_peer_log(name, marker, expect_notice, text):
    check(bool(text) and text.endswith("\n"), "incomplete raw peer log")
    lines = text.splitlines()
    check(not any(line.startswith("[bot] error:") for line in lines), "bot error")

    def index(predicate, label):
        matches = [i for i, line in enumerate(lines) if predicate(line)]
        check(len(matches) == 1, "missing or repeated " + label)
        return matches[0]

    joined = index(lambda line: line.startswith(f"[bot] joined as {name} at "), "join")
    ack1 = index(lambda line: line == "[bot] block ack 1", "join ack")
    fence = index(lambda line: line.startswith("[bot] chat: ")
                  and re.search(r"(?<![A-Za-z0-9_])" + marker + r"_FENCE(?![A-Za-z0-9_])",
                                line) is not None, "delivered chat fence")
    ack2 = index(lambda line: line == "[bot] block ack 2", "post-chat ack")
    manual = index(lambda line: line == "[bot] did: physics manual", "manual action")
    check(joined < ack1 < fence < ack2 < manual, "unordered peer receipt")
    notices = [(i, line) for i, line in enumerate(lines) if line.startswith("[bot] chat: ")
               and (TRANSLATION in line or URL in line)]
    if expect_notice:
        check(len(notices) == 1 and TRANSLATION in notices[0][1] and URL in notices[0][1]
              and joined < notices[0][0] < ack1, "wrong or missing joined wiki notification")
    else:
        check(not notices, "unexpected wiki notification")


def check_archive(arm, data):
    values = decode_archive(data)
    if arm.endswith("-valid"):
        expected = uuid_set_json(("WikiValid", "WikiOther"))
    elif arm == "baseline-malformed":
        expected = uuid_set_json(("WikiProbe",))
    else:
        expected = malformed_bytes()
    check(values.get(KEY) == expected, "unexpected exact stopped reminder bytes")
    if arm.endswith("-malformed"):
        check(values.get(SENTINEL) == SENTINEL_BYTES, "missing or changed synthetic sentinel")


def verify_observations(arm, scenario, report, logs, config, archive, fixture, expected_config):
    check(fixture == fixture_bytes(), "changed synthetic fixture preimage")
    check(config == expected_config == CONFIG_BYTES, "changed staged wiki config")
    check_report(arm, scenario, report)
    expected_paths = {f"server/{name}" for name in console_names(arm)}
    expected_paths.update(peer_path(name, boot) for name, boot, _, _ in observations(arm))
    check(set(logs) == expected_paths, "incomplete or unexpected selected logs")
    for name in console_names(arm):
        text = logs[f"server/{name}"]
        check(bool(text) and text.endswith("\n") and not re.search(REJECT, text)
              and not any(marker in text for marker in NATIVE_STOP_FAILURES),
              "incomplete or failed raw server log")
    for name, boot, marker, notice in observations(arm):
        check_peer_log(name, marker, notice, logs[peer_path(name, boot)])
        console = logs["server/console-1.log" if arm.endswith("-valid") and boot == 0
                       else "server/console.log"]
        check(sum(line.endswith(marker + "_ID") and "run say" not in line
                  for line in console.splitlines()) == 1, "missing raw player identity receipt")
    check_archive(arm, archive)


def plain(info):
    # Reject reparse points as well as symlinks; stable owned stopped inputs only.
    return not stat.S_ISLNK(info.st_mode) and not (getattr(info, "st_file_attributes", 0) & 0x400)


def read_regular(root, relative, limit):
    check(root.is_absolute() and root == root.resolve(strict=True), "noncanonical run root")
    current = root
    info = current.lstat()
    check(plain(info) and stat.S_ISDIR(info.st_mode), "invalid run root")
    parts = relative.split("/")
    check(all(part and part not in (".", "..") and "\\" not in part for part in parts),
          "invalid owned relative path")
    for part in parts[:-1]:
        current /= part
        info = current.lstat()
        check(plain(info) and stat.S_ISDIR(info.st_mode), "linked or invalid evidence directory")
    current /= parts[-1]
    info = current.lstat()
    check(plain(info) and stat.S_ISREG(info.st_mode) and info.st_nlink == 1
          and 0 < info.st_size <= limit, "invalid owned evidence file")
    with current.open("rb") as stream:
        data = stream.read(limit + 1)
    check(len(data) == info.st_size, "evidence size changed")
    return data


def verify_run(arm, root):
    root = root.absolute()
    kind = "valid" if arm.endswith("-valid") else "malformed"
    scenario = (ROOT / (kind + ".txt")).read_text(encoding="utf-8")
    report = json.loads(read_regular(root, "report.json", REPORT_LIMIT),
                        object_pairs_hook=unique_object, parse_constant=reject_constant)
    paths = {f"server/{name}" for name in console_names(arm)}
    paths.update(peer_path(name, boot) for name, boot, _, _ in observations(arm))
    logs = {path: read_regular(root, path, LOG_LIMIT).decode("utf-8") for path in paths}
    verify_observations(arm, scenario, report, logs, read_regular(root, CONFIG, CONFIG_LIMIT),
                        read_regular(root, ARCHIVE, LOG_LIMIT),
                        (ROOT / "malformed-input.nbt").read_bytes(),
                        (ROOT / "servercommon.toml").read_bytes())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arm in ARMS:
        parser.add_argument("--" + arm, type=Path, required=True)
    args = vars(parser.parse_args())
    roots = [args[arm.replace("-", "_")].absolute() for arm in ARMS]
    resolved = [root.resolve(strict=True) for root in roots]
    check(len(set(resolved)) == len(ARMS)
          and not any(a in b.parents for a in resolved for b in resolved if a != b),
          "each arm needs its own fresh owned run")
    for arm, root in zip(ARMS, roots):
        verify_run(arm, root)
    print("Four receipt controls match. Independently verify artifacts, preimages and actual run custody.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, UnicodeError) as error:
        raise SystemExit(str(error)) from error
