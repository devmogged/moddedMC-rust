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


def byte_list(value):
    return "[" + ", ".join(f"{x if x < 128 else x - 256}b" for x in value) + "]"


def entity_uuid(value):
    return "[I; " + ", ".join(map(str, struct.unpack(">iiii", value))) + "]"


def stamp(log):
    return ("[scenario] packaged-assets-only: 2 complete normal boots, 0 local asset JAR "
            "admission/failure lines, log SHA256=" + hashlib.sha256(log).hexdigest())


def authored_receipt(overrides=None):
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
    samples.setdefault("completed", list(zip(receipt.COMPLETED_TOKENS, samples["clock"], strict=True)))
    counts = dict.fromkeys(samples, 0)
    lines, raw = [], []
    boot = 0
    for directive in receipt.directives():
        lines.append("> " + directive)
        if directive == "start":
            boot += 1
            raw.extend((
                f"[mods] SHA256 {PACKAGE_SHA} saints-dragons.mmc",
                f"[scenario] packaged-assets-only=1 boot={boot}",
                "moddedmc: loaded saints-dragons 0.9.88 from mods/saints-dragons.mmc",
                "moddedmc: loaded 1 mods in 1ms",
                "Started server; took 1s",
            ))
        elif directive == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif directive.startswith(("await ", "await-cmd ")):
            verb, _, pattern = directive.split(" ", 2)
            if verb == "await-cmd":
                _, query = pattern.split(" && ", 1)
                if query in receipt.QUERIES:
                    field, pos, kind = receipt.QUERIES[query]
                    value = samples[field][counts[field]]
                    counts[field] += 1
                    if kind == "uuid":
                        reply = "Actor has the following entity data: " + entity_uuid(value)
                    elif kind == "clock":
                        reply = f"The game time is {value} tick(s)"
                    elif kind == "completed_clock":
                        token, age = value
                        reply = f"Completed overworld game time {token}: {age} tick(s)"
                    else:
                        data = (byte_list(value) if kind == "bytes" else
                                f"{value}L" if kind == "long" else "[]")
                        reply = ", ".join(pos.split()) + " has the following block data: " + data
                elif query.startswith("execute ") and query.rsplit(" run say ", 1)[-1] in receipt.MARKERS:
                    reply = "[Not Secure] [Server] " + query.rsplit(" run say ", 1)[-1]
                else:
                    reply = "Test passed. Count: 1"
            elif "joined as tester" in pattern:
                reply = "[bot] joined as tester"
            elif "teleported to Vector3" in pattern:
                reply = "[bot] teleported to Vector3 { x: 1026.5, y: 200.0, z: 1025.5 }"
            elif "Successfully filled" in pattern:
                reply = "Successfully filled 256 blocks"
            elif "NC_START_FENCE" in pattern:
                reply = "[bot] chat: %NC_START_FENCE"
            elif "NC_CANCEL_FENCE" in pattern:
                reply = "[bot] chat: %NC_CANCEL_FENCE"
            elif "sprint" in pattern:
                reply = "commands.tick.sprint.report"
            elif "Saved the game" in pattern:
                reply = "Saved the game"
            else:
                raise AssertionError("missing synthetic reply for " + directive)
            lines.append("  ok: " + reply)
            raw.append(reply)
    log = ("\n".join(raw) + "\n").encode()
    lines.extend((stamp(log), "all checks passed; log: synthetic"))
    return "\n".join(lines), log


def rebased_log(transcript, old_log, new_log):
    return transcript.replace(stamp(old_log), stamp(new_log))


class NucleusCancellationReceipt(unittest.TestCase):
    def test_valid_exact_synthetic_transcript(self):
        transcript, log = authored_receipt()
        self.assertEqual(receipt.verify(transcript, log, PACKAGE_SHA), (OWNER, MEMBER, 325))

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
                transcript, log = authored_receipt(overrides)
                receipt.verify(transcript, log, PACKAGE_SHA)

    def test_clock_and_cooldown_discriminate_spawn_and_cancel_windows(self):
        for overrides in (
            {"clock": [100, 324, 324, 324]},
            {"clock": [100, 325, 326, 326]},
            {"clock": [100, 325, 325, 326]},
            {"next": [321]},
            {"cooldown": [1525, 1526]},
        ):
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                transcript, log = authored_receipt(overrides)
                receipt.verify(transcript, log, PACKAGE_SHA)

    def test_completed_clock_is_exactly_bound_to_all_four_measured_ages(self):
        for index in range(4):
            for change in ("age", "token"):
                completed = list(zip(receipt.COMPLETED_TOKENS, [100, 325, 325, 325], strict=True))
                token, age = completed[index]
                completed[index] = (token + 1, age) if change == "token" else (token, age + 1)
                with self.subTest(index=index, change=change), self.assertRaises(ValueError):
                    transcript, log = authored_receipt({"completed": completed})
                    receipt.verify(transcript, log, PACKAGE_SHA)

    def test_completed_clock_requires_the_exact_native_ordered_ready_reply(self):
        valid, log = authored_receipt()
        ready = "Completed overworld game time 102: 325 tick(s)"
        for bad in (
            "Completed overworld game time 102: pending",
            "Completed overworld game time 0: 325 tick(s)",
            "Completed overworld game time 0102: 325 tick(s)",
            "Completed overworld game time 102: 0325 tick(s)",
            "Completed overworld game time 102: +325 tick(s)",
            "[bot] chat: " + ready,
        ):
            changed = log.replace(ready.encode(), bad.encode(), 1)
            forged = valid.replace("ok: " + ready, "ok: " + bad, 1)
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                receipt.verify(rebased_log(forged, log, changed), changed, PACKAGE_SHA)
        pending = b"Completed overworld game time 102: pending\n"
        actual = ready.encode() + b"\n"
        log_with_pending = log.replace(actual, pending + actual, 1)
        self.assertEqual(receipt.verify(rebased_log(valid, log, log_with_pending),
                                        log_with_pending, PACKAGE_SHA), (OWNER, MEMBER, 325))
        for changed in (
            log.replace(actual, b"", 1),
            log.replace(actual, b"", 1).replace(b"[Not Secure] [Server] NC_PRE_CANCEL\n",
                                                b"[Not Secure] [Server] NC_PRE_CANCEL\n" + actual, 1),
            log.replace(actual, pending, 1),
        ):
            with self.subTest(changed=changed[-100:]), self.assertRaises(ValueError):
                receipt.verify(rebased_log(valid, log, changed), changed, PACKAGE_SHA)

    def test_refuses_wrong_command_missing_reply_and_bot_quote(self):
        valid, log = authored_receipt()
        for modified in (
            valid.replace("bot use-item main", "bot use-item off", 1),
            valid.replace("ok: [Not Secure] [Server] NC_PRE_CANCEL", "ok: [Not Secure] [Server] NC_SPAWNED"),
            valid.replace("ok: [Not Secure] [Server] NC_PRE_CANCEL", ""),
            valid.replace("ok: [Not Secure] [Server] NC_PRE_CANCEL", "ok: [bot] chat: NC_PRE_CANCEL"),
            valid.replace("ok: [bot] chat: %NC_CANCEL_FENCE", ""),
            valid.replace("1026, 200, 1027 has the following block data:",
                          "1033, 200, 1033 has the following block data:", 1),
        ):
            with self.subTest(modified=modified[-100:]), self.assertRaises(ValueError):
                receipt.verify(modified, log, PACKAGE_SHA)

    def test_correct_log_hash_alone_cannot_replace_actual_raw_replies(self):
        valid, log = authored_receipt()
        reply = b"[Not Secure] [Server] NC_PRE_CANCEL\n"
        self.assertEqual(log.count(reply), 1)
        removed = log.replace(reply, b"", 1)
        moved = removed.replace(b"[Not Secure] [Server] NC_COLD\n", reply + b"[Not Secure] [Server] NC_COLD\n")
        for changed in (removed, moved, log.replace(b"[bot] chat: %NC_CANCEL_FENCE\n", b"", 1)):
            with self.subTest(changed=changed[-100:]), self.assertRaises(ValueError):
                receipt.verify(rebased_log(valid, log, changed), changed, PACKAGE_SHA)
        alternative = bytes(range(30, 46))
        coherent_but_unobserved = valid.replace(entity_uuid(MEMBER), entity_uuid(alternative))
        coherent_but_unobserved = coherent_but_unobserved.replace(byte_list(MEMBER), byte_list(alternative))
        with self.assertRaises(ValueError):
            receipt.verify(coherent_but_unobserved, log, PACKAGE_SHA)
        with self.assertRaises(ValueError):
            receipt.parse_value("1026, 200, 1027 has the following block data: "
                                + byte_list(OWNER).replace("-128b", "128b", 1), receipt.A, "bytes")

    def test_current_native_storage_failure_cannot_hide_behind_a_normal_stop(self):
        valid, log = authored_receipt()
        for marker in (
            b"Failed to save", b"Failed flushing chunk data", b"Failed flushing entity data",
            b"Failed flushing due regions", b"Failed syncing idle regions",
            b"Failed writing Chunk to disk", b"Failed writing region file",
            b"Failed to join map save task:", b"Failed to join map save task during shutdown:",
        ):
            changed = log + marker + b" fixture diagnostic\n"
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                receipt.verify(rebased_log(valid, log, changed), changed, PACKAGE_SHA)
        for marker in (b"Failed to flush packet", b"Failed to flush client connection"):
            changed = log + marker + b" fixture diagnostic\n"
            with self.subTest(marker=marker):
                receipt.verify(rebased_log(valid, log, changed), changed, PACKAGE_SHA)

    def test_refuses_wrong_package_or_incomplete_actual_boot(self):
        valid, log = authored_receipt()
        with self.assertRaises(ValueError):
            receipt.verify(valid, log, "b" * 64)
        for changed in (
            log.replace(b"boot=2", b"boot=1"),
            log.replace(b"Started server; took 1s\n", b"", 1),
            log.replace(b"[scenario] normal-stop exit-code=0\n", b"", 1),
            log.replace(b"loaded 1 mods", b"loaded 2 mods", 1),
            log + b"moddedmc: using local unwanted.jar\n",
            log + b"moddedmc: saints-dragons: registration failed\n",
            log + b"moddedmc: saints-dragons failed to register\n",
        ):
            with self.subTest(changed=changed[-100:]), self.assertRaises(ValueError):
                receipt.verify(rebased_log(valid, log, changed), changed, PACKAGE_SHA)
        with self.assertRaises(ValueError):
            receipt.verify(valid, log + b"unbound\n", PACKAGE_SHA)


if __name__ == "__main__":
    unittest.main()
