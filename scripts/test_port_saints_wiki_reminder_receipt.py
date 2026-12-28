"""Source-only and explicitly synthetic controls for the held wiki receipt."""
import copy
import json
import struct
import tomllib
import unittest

import saints_wiki_reminder_receipt as receipt


def archive(values):
    # Independent tiny synthetic builder, not a user save.
    out = b"\x0a\x00\x00"
    for key, value in sorted(values.items()):
        name = key.encode("ascii")
        out += b"\x07" + struct.pack(">H", len(name)) + name
        out += struct.pack(">i", len(value)) + value
    return out + b"\x00"


def synthetic_report(arm, scenario):
    steps = []
    artifacts = ["server/" + name for name in receipt.console_names(arm)]
    artifacts += [receipt.peer_path(name, boot) for name, boot, _, _ in receipt.observations(arm)]
    for number, line in receipt.authored_lines(arm, scenario):
        result = None
        if line.startswith("bot join "):
            result = {"peer": line.split()[-1]}
        elif line.startswith("bot "):
            result = {"peer": line.split()[1], "action": "physics manual"}
        elif line.startswith("expect "):
            result = {"line": "[synthetic console] " + line.split()[1].removesuffix("$")}
        elif line.startswith("reject-log "):
            result = {"checked_server_console_logs": list(receipt.console_names(arm))}
        elif line.startswith("cmd "):
            result = {"output": []}
        steps.append({"line": number, "step": line, "status": "PASS", "detail": None,
                      "result": result})
    return {"status": "PASS", "error": None, "steps": steps, "artifacts": artifacts}


def synthetic_peer(name, marker, notice):
    lines = [f"[bot] joined as {name} at synthetic position"]
    if notice:
        lines.append(f"[bot] chat: translate {receipt.TRANSLATION} {receipt.URL}")
    lines.extend(("[bot] block ack 1", f"[bot] chat: text {marker}_FENCE",
                  "[bot] block ack 2", "[bot] did: physics manual"))
    return "\n".join(lines) + "\n"


def synthetic_case(arm):
    kind = "valid" if arm.endswith("-valid") else "malformed"
    scenario = (receipt.ROOT / (kind + ".txt")).read_text(encoding="utf-8")
    config = (receipt.ROOT / "servercommon.toml").read_bytes()
    fixture = (receipt.ROOT / "malformed-input.nbt").read_bytes()
    logs = {"server/" + name: "[synthetic boot]\n" for name in receipt.console_names(arm)}
    for name, boot, marker, notice in receipt.observations(arm):
        logs[receipt.peer_path(name, boot)] = synthetic_peer(name, marker, notice)
        console = "server/console-1.log" if kind == "valid" and boot == 0 else "server/console.log"
        logs[console] += "[synthetic console] " + marker + "_ID\n"
    if kind == "valid":
        values = {receipt.KEY: receipt.uuid_set_json(("WikiValid", "WikiOther"))}
    else:
        values = {receipt.KEY: receipt.uuid_set_json(("WikiProbe",))
                  if arm == "baseline-malformed" else receipt.malformed_bytes(),
                  receipt.SENTINEL: receipt.SENTINEL_BYTES}
    return [arm, scenario, synthetic_report(arm, scenario), logs, config, archive(values),
            fixture, config]


class WikiReminderFixture(unittest.TestCase):
    def test_exact_authored_inputs(self):
        config = (receipt.ROOT / "servercommon.toml").read_bytes()
        self.assertEqual(config, receipt.CONFIG_BYTES)
        self.assertEqual(tomllib.loads(config.decode("utf-8")), {"gameplay": {"wikiReminderEnabled": True}})
        actual = (receipt.ROOT / "malformed-input.nbt").read_bytes()
        expected = {receipt.KEY: b"[[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],[3,3,3,3,3,3,3,3,3,3,3,3,3,3,3]]",
                    receipt.SENTINEL: b"synthetic-wiki-sentinel-v1"}
        self.assertEqual(actual, archive(expected))
        self.assertEqual(actual, receipt.fixture_bytes())
        self.assertEqual(receipt.decode_archive(actual), expected)
        self.assertEqual(receipt.offline_id("WikiProbe").hex, "aecd2b136d0f33a8a213035ac5305f2e")
        self.assertEqual(receipt.offline_id("WikiValid").hex, "48699831ecf2380893fbf545cb372b3f")
        self.assertEqual(receipt.offline_id("WikiOther").hex, "f07431ab9cd63506a6382254d3a6c7bd")
        for arm in receipt.ARMS:
            args = synthetic_case(arm)
            self.assertTrue(receipt.authored_lines(arm, args[1]))
            receipt.verify_observations(*args)

    def test_bad_flat_archives_are_not_accepted(self):
        good = receipt.fixture_bytes()
        duplicate = archive({"A": b"x"})[:-1] + archive({"A": b"y"})[3:]
        negative_length = b"\x0a\x00\x00\x07\x00\x01A\xff\xff\xff\xff\x00"
        for data in (good[:-1], good + b"x", duplicate, negative_length,
                     b"\x0a\x00\x00\x03\x00\x01A\x00\x00\x00\x01\x00"):
            with self.subTest(data=data):
                with self.assertRaises(ValueError):
                    receipt.decode_archive(data)

    def test_malformed_arms_require_exact_different_bytes_and_same_sentinel(self):
        for arm, opposite in (("baseline-malformed", "candidate-malformed"),
                              ("candidate-malformed", "baseline-malformed")):
            args = synthetic_case(arm)
            args[5] = synthetic_case(opposite)[5]
            with self.assertRaisesRegex(ValueError, "stopped reminder bytes"):
                receipt.verify_observations(*args)
        args = synthetic_case("candidate-malformed")
        args[5] = archive({receipt.KEY: receipt.malformed_bytes(), receipt.SENTINEL: b"changed"})
        with self.assertRaisesRegex(ValueError, "sentinel"):
            receipt.verify_observations(*args)
        args = synthetic_case("candidate-valid")
        args[5] = archive({receipt.KEY: receipt.uuid_set_json(("WikiOther",))})
        with self.assertRaisesRegex(ValueError, "stopped reminder bytes"):
            receipt.verify_observations(*args)

    def test_post_join_fence_and_exact_chat_receipts_fail_closed(self):
        path = receipt.peer_path("WikiProbe", 0)
        base = synthetic_case("baseline-malformed")
        original = base[3][path]
        notice_line = f"[bot] chat: translate {receipt.TRANSLATION} {receipt.URL}\n"
        fence_line = "[bot] chat: text WRM_MAL_FENCE\n"
        ack1 = "[bot] block ack 1\n"
        ack2 = "[bot] block ack 2\n"
        for raw in (original.replace(notice_line, ""), original.replace(receipt.URL, "missing"),
                    original.replace(fence_line, ""), original + fence_line,
                    original.replace(ack2, ""), original.replace(ack1, ack2, 1),
                    original.replace(notice_line, "") + notice_line,
                    original.replace(fence_line + ack2, ack2 + fence_line),
                    original + "[bot] error: synthetic\n"):
            args = copy.deepcopy(base)
            args[3][path] = raw
            with self.assertRaises(ValueError):
                receipt.verify_observations(*args)
        args = synthetic_case("candidate-malformed")
        args[3][path] = synthetic_peer("WikiProbe", "WRM_MAL", True)
        with self.assertRaisesRegex(ValueError, "unexpected wiki notification"):
            receipt.verify_observations(*args)
        args = synthetic_case("candidate-valid")
        args[3][receipt.peer_path("WikiValid", 1)] = synthetic_peer("WikiValid", "WRM_VALID_COLD", True)
        with self.assertRaisesRegex(ValueError, "unexpected wiki notification"):
            receipt.verify_observations(*args)

    def test_actual_report_shape_terminal_raw_and_preimage_controls(self):
        base = synthetic_case("candidate-valid")
        variants = []
        args = copy.deepcopy(base)
        args[2]["steps"][-1]["status"] = "FAIL"
        variants.append(args)
        args = copy.deepcopy(base)
        args[2]["steps"] = args[2]["steps"][:-1]
        variants.append(args)
        args = copy.deepcopy(base)
        args[2]["artifacts"].remove(receipt.peer_path("WikiValid", 1))
        variants.append(args)
        args = copy.deepcopy(base)
        args[2]["steps"][1]["result"] = {"peer": "WrongPeer"}
        variants.append(args)
        args = copy.deepcopy(base)
        args[3]["server/console-1.log"] = "[synthetic missing first identity]\n"
        variants.append(args)
        for marker in receipt.NATIVE_STOP_FAILURES:
            args = copy.deepcopy(base)
            args[3]["server/console.log"] += marker + "\n"
            variants.append(args)
        args = copy.deepcopy(base)
        args[3].pop(receipt.peer_path("WikiOther", 1))
        variants.append(args)
        args = copy.deepcopy(base)
        args[4] = b"[gameplay]\nwikiReminderEnabled = false\n"
        variants.append(args)
        args = copy.deepcopy(base)
        args[6] += b"x"
        variants.append(args)
        args = copy.deepcopy(base)
        args[1] = args[1].replace("restart\n", "")
        variants.append(args)
        for args in variants:
            with self.assertRaises(ValueError):
                receipt.verify_observations(*args)
        with self.assertRaises(ValueError):
            json.loads('{"status":"PASS","status":"FAIL"}', object_pairs_hook=receipt.unique_object)


if __name__ == "__main__":
    unittest.main()
