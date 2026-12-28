"""Synthetic controls for the authored future Ivy interval receipt; no game."""

import hashlib
import re
import unittest

import saints_ivy_restock_receipt as receipt

SHA = "a" * 64
START_TICK = 301
COLD_TICK = 309
GENERATION = -97


def synthetic(product, bound, *, deadline_shift=0, cold_shift=0, clock_shift=0,
              wrong_type=False, wrong_actor=False, repeat_nonce=False, echoed_marker=False):
    """Pure authored rows; explicitly not actual host/bot output."""
    steps = receipt.expected_steps(bound)
    transcripts, raw = [], []
    boot = -1
    elapsed = 24000 if product == "baseline" else receipt.BOUNDS[bound]
    deadline = START_TICK + elapsed + deadline_shift
    for step in steps:
        transcripts.append("> " + step)
        if step in ("start", "start frozen"):
            boot += 1
            raw.extend([
                f"[mods] SHA256 {SHA} saints-dragons.mmc",
                f"[scenario] packaged-assets-only=1 boot={boot + 1}",
            ])
        elif step == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif step.startswith("reject-log "):
            transcripts.append("ok: none")
        elif step.startswith(("await ", "await-cmd ")):
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            if pattern.startswith("IR_"):
                marker = pattern[:-1]
                response = f"[Server] {marker}"
                if echoed_marker and marker == "IR_PRE_UNROLLED":
                    response = f"say {marker}"
            elif step.endswith(" UUID"):
                identity = receipt.offline_uuid() if step.endswith(f" {receipt.PLAYER} UUID") else receipt.ACTOR
                if wrong_actor and identity == receipt.ACTOR and boot == 1:
                    identity = (*identity[:3], identity[3] + 1)
                response = "Ivy has the following entity data: [I; " + ", ".join(map(str, identity)) + "]"
            elif step.endswith(" Inventory"):
                response = "Player has the following entity data: []"
            elif step.endswith(".generation"):
                response = f"Ivy has the following entity data: {GENERATION}L"
            elif step.endswith(".next_restock"):
                value = deadline + (cold_shift if boot == 1 else 0)
                suffix = "" if wrong_type else "L"
                response = f"Ivy has the following entity data: {value}{suffix}"
            elif " && tick query completed " in step:
                token = int(step.rsplit(" ", 1)[1])
                clock = {7711: START_TICK, 7712: START_TICK + clock_shift, 7713: COLD_TICK}[token]
                response = f"Completed overworld game time {token}: {clock} tick(s)"
            elif step.endswith(" && time query gametime"):
                previous = receipt.CLOCK_REPLY.search(raw[-1])
                assert previous is not None
                response = f"The game time is {previous[2]} tick(s)"
            elif pattern.startswith(r"\[bot\] dialog:"):
                choice = int(pattern.rsplit("/", 1)[1])
                nonce = 21 if repeat_nonce else 23 - choice
                response = f"[bot] dialog: saintsdragons:ivy/{nonce}/{choice}"
            elif pattern.startswith(r"^\[bot\] matched dialog action:"):
                choice = int(pattern.rsplit("/", 1)[1][0])
                nonce = 21 if repeat_nonce else 23 - choice
                response = f"[bot] matched dialog action: saintsdragons:ivy/{nonce}/{choice}"
            elif "Successfully filled" in pattern:
                response = "Successfully filled 225 block(s)"
            elif "joined as" in pattern:
                response = f"[bot] joined as {receipt.PLAYER}"
            elif "teleported to" in pattern:
                response = "[bot] teleported to 1026.5, 224, 1027.5"
            elif "did: expect entity-within" in pattern:
                response = "[bot] did: expect entity-within 15 minecraft:villager near 1027.5 224 1026.5 within 0.25 count 1"
            elif "did: expect inventory-within" in pattern:
                response = "[bot] did: expect inventory-within 15 menu 39"
            elif pattern == "The game is frozen":
                response = pattern
            elif pattern.startswith("^Test passed"):
                response = "Test passed, count: 1"
            else:
                raise AssertionError(f"missing synthetic case: {step}")
            transcripts.append("ok: " + response)
            raw.append(response)
    return finish(transcripts, raw)


def finish(transcripts, raw):
    log = ("\n".join(raw) + "\n").encode("utf-8")
    text = "\n".join(transcripts + [
        "[scenario] packaged-assets-only: 2 complete normal boots, "
        "0 local asset JAR admission/failure lines, log SHA256=" + hashlib.sha256(log).hexdigest(),
        "all checks passed; log: synthetic/scenario.log",
    ])
    return text, log


class IvyRestockReceiptTests(unittest.TestCase):
    def verify(self, product, bound, **kwargs):
        text, log = synthetic(product, bound, **kwargs)
        return receipt.verify(product, bound, text, log, SHA, 0, receipt.expected_config(bound))

    def test_authored_scenarios_only_vary_startup_config(self):
        low = receipt.expected_steps("low")
        high = receipt.expected_steps("high")
        self.assertEqual([i for i, (a, b) in enumerate(zip(low, high)) if a != b], [1])
        self.assertEqual(len(low), len(high))
        self.assertEqual([i for i, line in enumerate(low) if line.startswith("reject-log ")], [len(low) - 1])
        self.assertEqual(low[-1], r"reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task during shutdown)|(?i:panic|panicked|failed to register|\[bot\] error)")
        self.assertEqual(low[1], "config-file low.toml saints-dragons/server/servercommon.toml")
        self.assertEqual(high[1], "config-file high.toml saints-dragons/server/servercommon.toml")
        self.assertEqual([v for v in low if v in ("start", "start frozen", "stop")],
                         ["start", "stop", "start frozen", "stop"])
        self.assertEqual([v for v in low if v.startswith("bot click-match ")],
                         [f"bot click-match saintsdragons:ivy/ /{n}" for n in (2, 1, 0)])
        self.assertEqual(sum(v.startswith("cmd summon ") for v in low), 1)
        self.assertEqual(sum(v.startswith("bot use-entity ") for v in low), 1)
        self.assertFalse(any(v.startswith(("bot trade", "bot inventory-click", "config-update",
                                           "cmd data modify", "cmd give", "cmd item replace")) for v in low))
        self.assertTrue(all(not v.startswith(("cmd summon", "bot use-entity", "bot click-match", "cmd clear"))
                            for v in low[low.index("start frozen"):]))
        self.assertEqual(receipt.expected_config("low"), b"[ivy]\nivyRestockInterval = 19\n")
        self.assertEqual(receipt.expected_config("high"), b"[ivy]\nivyRestockInterval = 72001\n")
        terminal = low[-1].removeprefix("reject-log ")
        for marker in receipt.STOP_FAILURES:
            self.assertIsNotNone(re.search(terminal, marker + ": synthetic error", re.I))
        self.assertIsNone(re.search(terminal, "Failed to flush packets for client 1", re.I))
        self.assertIsNone(re.search(terminal, "Failed to flush packet for client 1", re.I))

    def test_all_four_synthetic_intervals_and_same_cold_deadline(self):
        for product in ("baseline", "candidate"):
            for bound in ("low", "high"):
                with self.subTest(product=product, bound=bound):
                    delta = 24000 if product == "baseline" else receipt.BOUNDS[bound]
                    self.assertEqual(self.verify(product, bound), (delta, START_TICK + delta))

    def test_rejects_wrong_delta_cold_state_clock_type_identity_action_or_marker(self):
        for kwargs in ({"deadline_shift": 1}, {"cold_shift": 1}, {"clock_shift": 1},
                       {"wrong_type": True}, {"wrong_actor": True}, {"repeat_nonce": True},
                       {"echoed_marker": True}):
            with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                self.verify("candidate", "low", **kwargs)

    def test_rejects_wrong_config_digest_status_raw_and_stop_even_with_consistent_terminal_hash(self):
        text, log = synthetic("candidate", "high")
        config = receipt.expected_config("high")
        for sha, code, staged in ((SHA, 1, config), ("b" * 64, 0, config),
                                  (SHA, 0, receipt.expected_config("low"))):
            with self.subTest(sha=sha, code=code, staged=staged), self.assertRaises(ValueError):
                receipt.verify("candidate", "high", text, log, sha, code, staged)
        raw = log.decode().splitlines()
        transcript = text.splitlines()[:-2]
        absent = raw.copy()
        absent.remove("[Server] IR_PRE_UNROLLED")
        disk_failures = [raw + [marker + ": synthetic error"] for marker in (
            "Failed to save",
            "Failed flushing chunk data",
            "Failed flushing entity data",
            "Failed flushing due regions",
            "Failed syncing idle regions",
            "Failed writing Chunk to disk",
            "Failed writing region file",
            "Failed to join map save task during shutdown",
        )]
        local_asset = raw + ["moddedmc: using local synthetic-path"]
        wrong_stop = [line.replace("normal-stop exit-code=0", "normal-stop exit-code=1")
                      for line in raw]
        for mutated in (absent, *disk_failures, local_asset, wrong_stop):
            with self.subTest(mutated=len(mutated)), self.assertRaises(ValueError):
                changed_text, changed_log = finish(transcript, mutated)
                receipt.verify("candidate", "high", changed_text, changed_log, SHA, 0, config)
        # Current protocol/network output is not a native disk-write failure.
        # This is classification only, not approval of an actual failed client operation.
        for network in ("Failed to flush packets for client 1: synthetic error",
                        "Failed to flush packet for client 1: synthetic error"):
            changed_text, changed_log = finish(transcript, raw + [network])
            self.assertEqual(
                receipt.verify("candidate", "high", changed_text, changed_log, SHA, 0, config),
                (72000, START_TICK + 72000),
            )
        with self.assertRaises(ValueError):
            receipt.verify("candidate", "high", text, log + b"\nlate line", SHA, 0, config)


if __name__ == "__main__":
    unittest.main()
