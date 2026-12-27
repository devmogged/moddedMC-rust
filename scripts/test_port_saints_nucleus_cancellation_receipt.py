"""Authored synthetic transcript controls only; no server, package, or saved world."""
import hashlib
import importlib.util
from pathlib import Path
import struct
import unittest

FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/saints-nucleus-cancellation/verify.py"
SPEC = importlib.util.spec_from_file_location("nucleus_cancellation_receipt", FIXTURE)
receipt = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(receipt)

PACKAGE_SHA = "a" * 64
OWNER = bytes(range(128, 144))
MEMBER = bytes(range(10, 26))
LOG = ("".join(
    f"[mods] SHA256 {PACKAGE_SHA} saints-dragons.mmc\n"
    f"[scenario] packaged-assets-only=1 boot={number}\n"
    for number in (1, 2)
)).encode()


def byte_list(value):
    return "[" + ", ".join(f"{x if x < 128 else x - 256}b" for x in value) + "]"


def entity_uuid(value):
    return "[I; " + ", ".join(map(str, struct.unpack(">iiii", value))) + "]"


def authored_transcript(overrides=None):
    samples = {
        "player": [OWNER],
        "member": [MEMBER],
        "clock": [100, 325, 325, 325],
        "owner": [OWNER] * 3,
        "next": [320],
        "first": [MEMBER] * 2,
        "foreign": [bytes([2] * 16)],
        "other": [bytes([3] * 16)],
        "other_nucleus": [bytes([3] * 16)] * 3,
        "cooldown": [1525] * 2,
        "empty": [None, None],
    }
    samples.update(overrides or {})
    counts = dict.fromkeys(samples, 0)
    lines = []
    for directive in receipt.directives():
        lines.append("> " + directive)
        if directive.startswith("await-cmd "):
            query = directive.split(" && ", 1)[1]
            if query in receipt.QUERIES:
                field, pos, kind = receipt.QUERIES[query]
                value = samples[field][counts[field]]
                counts[field] += 1
                if kind == "uuid":
                    reply = "Actor has the following entity data: " + entity_uuid(value)
                elif kind == "clock":
                    reply = f"The game time is {value} tick(s)"
                else:
                    data = (byte_list(value) if kind == "bytes" else
                            f"{value}L" if kind == "long" else "[]")
                    reply = ", ".join(pos.split()) + " has the following block data: " + data
                lines.append("  ok: " + reply)
            elif query.startswith("execute ") and query.rsplit(" run say ", 1)[-1] in receipt.MARKERS:
                lines.append("  ok: [Server] " + query.rsplit(" run say ", 1)[-1])
    lines.append("[scenario] packaged-assets-only: 2 complete normal boots, 0 local asset JAR "
                 "admission/failure lines, log SHA256=" + hashlib.sha256(LOG).hexdigest())
    lines.append("all checks passed; log: synthetic")
    return "\n".join(lines)


class NucleusCancellationReceipt(unittest.TestCase):
    def test_valid_exact_synthetic_transcript(self):
        self.assertEqual(
            receipt.verify(authored_transcript(), LOG, PACKAGE_SHA),
            (OWNER, MEMBER, 325),
        )

    def test_actual_uuid_and_member_must_correlate_across_all_reads(self):
        cases = (
            {"first": [bytes([4] * 16), MEMBER]},
            {"first": [MEMBER, bytes([4] * 16)]},
            {"owner": [OWNER, OWNER, bytes([5] * 16)]},
            {"foreign": [bytes([3] * 16)]},
            {"other_nucleus": [bytes([3] * 16), bytes([3] * 16), bytes([4] * 16)]},
        )
        for overrides in cases:
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                receipt.verify(authored_transcript(overrides), LOG, PACKAGE_SHA)

    def test_clock_and_cooldown_discriminate_spawn_and_cancel_windows(self):
        for overrides in (
            {"clock": [100, 324, 324, 324]},
            {"clock": [100, 325, 326, 326]},
            {"clock": [100, 325, 325, 326]},
            {"next": [321]},
            {"cooldown": [1525, 1526]},
        ):
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                receipt.verify(authored_transcript(overrides), LOG, PACKAGE_SHA)

    def test_refuses_wrong_command_missing_reply_and_bot_quote(self):
        valid = authored_transcript()
        for modified in (
            valid.replace("bot use-item main", "bot use-item off", 1),
            valid.replace("ok: [Server] NC_PRE_CANCEL", "ok: [Server] NC_SPAWNED"),
            valid.replace("ok: [Server] NC_PRE_CANCEL", ""),
            valid.replace("ok: [Server] NC_PRE_CANCEL", "ok: [bot] chat: NC_PRE_CANCEL"),
            valid.replace("1026, 200, 1027 has the following block data:",
                          "1033, 200, 1033 has the following block data:", 1),
            valid.replace("-128b", "128b", 1),
        ):
            with self.subTest(modified=modified[-100:]), self.assertRaises(ValueError):
                receipt.verify(modified, LOG, PACKAGE_SHA)

    def test_refuses_other_package_or_incomplete_log(self):
        valid = authored_transcript()
        for log, sha in (
            (LOG, "b" * 64),
            (LOG.replace(b"boot=2", b"boot=1"), PACKAGE_SHA),
            (LOG + b"changed\n", PACKAGE_SHA),
        ):
            with self.subTest(log=log, sha=sha), self.assertRaises(ValueError):
                receipt.verify(valid, log, sha)


if __name__ == "__main__":
    unittest.main()
