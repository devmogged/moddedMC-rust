"""Inert synthetic screen/save receipt tests; do not launch any process."""

import json
import re
import struct
import unittest

import fast_scenario
import saints_ivy_name_receipt as receipt

PACKAGE = "a" * 64
EXPECTED = {
    "baseline": {
        "ascii": "IvyProbeA IvyProbeB", "em": "IvyProbeA IvyProbeB",
        "nbsp": "IvyProbeA IvyProbeB", "cutoff": "n" * 49 + " Y",
    },
    "candidate": {
        "ascii": "IvyProbeA IvyProbeB", "em": "IvyProbeA\u2003IvyProbeB",
        "nbsp": "IvyProbeA\u00a0IvyProbeB", "cutoff": "n" * 49 + "\u00a0",
    },
}


def synthetic(arm, case, *, after_name=None, cold_name=None):
    """Build controlled text only for the receipt parser tests."""
    expected = EXPECTED[arm][case]
    raw = []
    out = []
    boot = -1
    screen_number = 0

    def response():
        nonlocal screen_number
        screen_number += 1
        i = screen_number
        if boot == 1:
            name = expected if cold_name is None else cold_name
        elif i == 8:
            name = expected if after_name is None else after_name
        else:
            name = receipt.PLAYER
        state = {
            "speaker_id": 66 if boot == 0 else 99,
            "name_input": boot == 0 and i == 7,
            "choice_0": f"saintsdragons:ivy/{i}/0",
            "body_localized": [{"name": name}],
            "choices": [{"label_localized": {"name": name}}],
        }
        if boot == 0 and i == 6:
            state["choice_1"] = "saintsdragons:ivy/6/1"
        if boot == 0 and i == 7:
            state["name_action"] = "saintsdragons:ivy/7/0/name"
        reply_to = str(i - 1) if boot == 0 and i > 2 else None
        return "[bot] screen: " + json.dumps({
            "id": "saintsdragons:ivy_dialogue", "state": state,
            "token": str(i), "replyTo": reply_to,
        }, ensure_ascii=False, separators=(",", ":"))

    for step in receipt.expected_steps(case):
        out.append("> " + step)
        if step == "start":
            boot += 1
            screen_number = 0
            raw.append(f"[mods] SHA256 {PACKAGE} saints-dragons.mmc")
            out.append(receipt.BOOT)
        elif step == "stop":
            raw.append(receipt.STOP)
            out.append(receipt.STOP)
        elif step.startswith("expect "):
            out.append("ok: " + receipt.STOP)
        elif step.startswith("bot screen-click name_action "):
            raw.append("[bot] did: " + step[4:])
        elif step.startswith(("await ", "await-cmd ")):
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            if pattern.startswith(r"\[bot\] screen:"):
                line = response()
            elif step.endswith(" UUID"):
                words = (struct.unpack(">4i", receipt.offline_player_uuid().bytes)
                         if step.endswith(f" {receipt.PLAYER} UUID") else receipt.ACTOR)
                line = "following entity data: [I; " + ", ".join(map(str, words)) + "]"
            elif pattern.startswith("IVYN_"):
                line = "[Not Secure] [Server] " + pattern.removesuffix("$")
            elif pattern.startswith("^Test passed"):
                line = "Test passed, count: 1"
            elif pattern.startswith("Successfully filled"):
                line = "Successfully filled 1 blocks"
            elif "joined as" in pattern:
                line = f"[bot] joined as {receipt.PLAYER} at (0, 0, 0)"
            elif pattern.startswith(r"\[bot\]"):
                line = pattern.replace(r"\[", "[").replace(r"\]", "]").replace(r"\.", ".").removesuffix("$")
            elif "Saved the game" in pattern:
                line = "Saved the game"
            else:
                raise AssertionError(f"unknown synthetic pattern: {pattern}")
            raw.append(line)
            out.append("ok: " + line)
    out.extend([f"[PASS] {case}.txt (1.00s)", "  log: synthetic-only.log",
                "Summary: 1/1 passed in 1.00s (jobs=1)"])
    return out, raw


def verify(arm, case, out, raw, package=PACKAGE, status=0):
    return receipt.verify(arm, case, "\n".join(out), ("\n".join(raw) + "\n").encode(),
                          package, status)


def saved_rows(name, player=None, known=True):
    player = list(receipt.offline_player_uuid().bytes) if player is None else player
    return json.dumps([{"player": player, "memory": {"name": name, "known": known}}],
                      ensure_ascii=False).encode()


def archive(*entries):
    data = bytearray(b"\x0a\x00\x00")
    for name, value in entries:
        key = name.encode("ascii")
        data += b"\x07" + struct.pack(">H", len(key)) + key + struct.pack(">i", len(value)) + value
    return bytes(data + b"\x00")


class IvyNameReceipt(unittest.TestCase):
    def test_four_strict_scenes_use_same_route_only_inputs_differ(self):
        self.assertEqual(len(receipt.TYPED["cutoff"]), 51)
        self.assertEqual(receipt.TYPED["cutoff"][-2:], "\u00a0Y")
        self.assertEqual(receipt.TYPED["em"], "IvyProbeA\u2003IvyProbeB")
        self.assertEqual(receipt.TYPED["nbsp"], "IvyProbeA\u00a0IvyProbeB")
        self.assertEqual(receipt.TYPED["ascii"], "IvyProbeA  IvyProbeB")
        original = None
        for case, values in receipt.TYPED.items():
            path = receipt.FIXTURE / f"{case}.txt"
            steps, _ = fast_scenario.read_strict_scenario(path)
            self.assertEqual(steps, receipt.expected_steps(case))
            typed = "bot screen-click name_action " + values
            self.assertEqual(steps.count(typed), 1)
            normal = [step if step != typed else "<typed>" for step in steps]
            if original is None:
                original = normal
            self.assertEqual(normal, original)
            self.assertEqual(steps.count("bot screen-click choice_0"), 4)
            self.assertEqual(steps.count("bot screen-click choice_1"), 1)
            self.assertEqual(steps.count("bot screen-close"), 1)
            starts = [i for i, step in enumerate(steps) if step == "start"]
            self.assertEqual(len(starts), 2)
            self.assertEqual(steps.count("stop"), 2)
            self.assertEqual(steps.count("cmd summon saintsdragons:ivy_oleander 1027.5 224 1026.5 "
                                         '{UUID:[I;5755,20261228,6,1],NoAI:1b,Tags:["ivy_name_actor"]}'), 1)
            self.assertFalse(any(step.startswith(("bot screen-click ", "cmd summon ",
                                                  "cmd item replace ", "cmd give "))
                                 for step in steps[starts[1] + 1:]))
            self.assertEqual(fast_scenario._trailing_reject_start(steps), len(steps) - 3)

    def test_synthetic_all_cases_both_products_and_stopped_memory(self):
        for arm, cases in EXPECTED.items():
            for case, expected in cases.items():
                with self.subTest(arm=arm, case=case):
                    self.assertEqual(verify(arm, case, *synthetic(arm, case)), expected)
                    receipt.own_saved_name(archive(("other:ignored", b"inert"),
                                                   (receipt.KEY, saved_rows(expected))), expected)

    def test_wrong_product_name_metadata_or_cold_name_refuses(self):
        for field in ("after_name", "cold_name"):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "screen metadata"):
                verify("candidate", "em", *synthetic("candidate", "em", **{
                    field: EXPECTED["baseline"]["em"]
                }))
        with self.assertRaisesRegex(ValueError, "screen metadata"):
            verify("candidate", "cutoff", *synthetic("baseline", "cutoff"))

    def test_wrong_screen_link_actor_echo_or_typed_ack_refuses(self):
        out, raw = synthetic("candidate", "nbsp")
        v = next(line for line in raw if line.startswith("[bot] screen: ") and '"token":"3"' in line)
        wrong = v.replace('"replyTo":"2"', '"replyTo":"1"')
        raw[raw.index(v)] = wrong
        out[out.index("ok: " + v)] = "ok: " + wrong
        with self.assertRaisesRegex(ValueError, "token link"):
            verify("candidate", "nbsp", out, raw)
        out, raw = synthetic("candidate", "nbsp")
        line = "[Not Secure] [Server] IVYN_PRE_ACTOR"
        bad = "execute if entity @e run say IVYN_PRE_ACTOR"
        raw[raw.index(line)] = bad
        out[out.index("ok: " + line)] = "ok: " + bad
        with self.assertRaisesRegex(ValueError, "native marker"):
            verify("candidate", "nbsp", out, raw)
        out, raw = synthetic("candidate", "nbsp")
        ack = "[bot] did: screen-click name_action " + receipt.TYPED["nbsp"]
        with self.assertRaisesRegex(ValueError, "packet acknowledgement"):
            verify("candidate", "nbsp", out, [line for line in raw if line != ack])
        with self.assertRaisesRegex(ValueError, "packet acknowledgement"):
            verify("candidate", "nbsp", out, [*raw, ack])

    def test_package_stop_order_raw_failure_and_missing_actual_reply_refuse(self):
        out, raw = synthetic("candidate", "em")
        with self.assertRaisesRegex(ValueError, "wrong or repeated actual package"):
            verify("candidate", "em", out, raw, package="b" * 64)
        with self.assertRaisesRegex(ValueError, "must succeed"):
            verify("candidate", "em", out, raw, status=1)
        with self.assertRaisesRegex(ValueError, "two exact normal boots"):
            verify("candidate", "em", out, raw[:-1])
        for marker in receipt.NATIVE_STOP_FAILURES + (
                "moddedmc: using local synthetic.jar", "moddedmc: cannot read local asset JAR"):
            with self.subTest(marker=marker), self.assertRaisesRegex(ValueError, "local asset failure"):
                verify("candidate", "em", out, [*raw, marker])
        v = next(line for line in raw if line.startswith("[bot] screen: ") and '"token":"8"' in line)
        with self.assertRaisesRegex(ValueError, "raw boot"):
            verify("candidate", "em", out, [line for line in raw if line != v])

    def test_saved_key_scope_exact_name_player_and_known_flag(self):
        name = EXPECTED["candidate"]["nbsp"]
        valid = saved_rows(name)
        cases = (
            (archive(("other:only", valid)), "missing owned"),
            (archive((receipt.KEY, valid), (receipt.KEY, valid)), "duplicate archive"),
            (archive((receipt.KEY, saved_rows("wrong"))), "remembered name"),
            (archive((receipt.KEY, saved_rows(name, player=[0] * 16))), "fixture UUID"),
            (archive((receipt.KEY, saved_rows(name, known=False))), "remembered name"),
            (archive((receipt.KEY, valid))[:-1], "truncated"),
        )
        for data, reason in cases:
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                receipt.own_saved_name(data, name)


if __name__ == "__main__":
    unittest.main()
