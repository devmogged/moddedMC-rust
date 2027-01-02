"""Synthetic receipt checker controls only; never launch a server."""
import hashlib
import re
import struct
import unittest

import check_recruits_displaced_wait as check

PACKAGE = "a" * 64
OWNER = bytes.fromhex("0102030405060708090a0b0c0d0e0f10")
ACTOR = bytes.fromhex("112233445566778899aabbccddeeff00")
PREFIX = "Villager has the following entity data: "


def signed(value):
    return value if value < 128 else value - 256


def uuid(value):
    return PREFIX + "[I; " + ", ".join(map(str, struct.unpack(">4i", value))) + "]"


def phase(clock, pos, index, remaining):
    raw = bytearray(128)
    raw[:5] = b"RC\x1b\x08\x01"
    raw[5:21] = OWNER
    raw[21] = 1
    raw[22:38] = OWNER
    raw[36] ^= 0xA7
    raw[37] ^= 11
    raw[39] = 3
    raw[82] = 11
    raw[83:85] = (90).to_bytes(2, "little")
    folded = PREFIX + "[B; " + "".join(f"{signed(value)}b, " for value in raw) + "<...>]"
    indexed = [11, index, 0x6A, remaining, 0, *struct.pack("<Q", 17)]
    return [f"The game time is {clock} tick(s)", "Test passed. Count: 1",
            uuid(ACTOR), PREFIX + "[" + ", ".join(f"{value}d" for value in pos) + "]",
            folded, *(PREFIX + f"{signed(value)}b" for value in indexed)]


def phases():
    return [
        phase(140, (1034.5, 101, 1025.5), 0, 18),
        phase(140, (1037.5, 101, 1025.5), 0, 18),
        phase(220, (1037.5, 101, 1025.5), 0, 14),
        phase(700, (1046.5, 101, 1025.5), 1, 16),
    ]


def synthetic_transcript():
    """Produce explicitly synthetic stdout/raw pairs for parser regression tests."""
    package_line = f"[mods] SHA256 {PACKAGE} recruits.mmc"
    loaded = "moddedmc: loaded recruits 0.1.0 from /own/mods/recruits.mmc"
    summary = "moddedmc: loaded 1 mods in 1ms"
    raw = [package_line, "[scenario] packaged-assets-only=1 boot=1",
           loaded, summary, "Started server; took 1ms"]
    transcript = []
    previous = None
    current = None
    samples = {name: dict(zip(check.QUERIES, values)) for name, values in zip(check.PHASES, phases())}
    plain = {
        r"^Test passed$": "Test passed",
        r"Test passed": "Test passed",
        r"\[bot\] joined as alice": "[bot] joined as alice at (0, 0, 0)",
        r"\[bot\] did: physics manual": "[bot] did: physics manual",
        "Added tag 'merchant'": "Added tag 'merchant'",
        r"^Seed: \[1799152104185914547\]$": "Seed: [1799152104185914547]",
        "Noble trades updated": "Noble trades updated",
        r"recruits:patrol_leader: 64 minecraft:emerald \(1/1 available\)":
            "recruits:patrol_leader: 64 minecraft:emerald (1/1 available)",
        "Replaced a slot on alice": "Replaced a slot on alice",
        r"^Found 64 matching item(?:\(s\)|s)?(?: on player alice)?\.?$": "Found 64 matching item(s) on player alice.",
        "Offer selected": "Offer selected",
        "Noble hired recruits:patrol_leader for 64 minecraft:emerald":
            "Noble hired recruits:patrol_leader for 64 minecraft:emerald",
        "Added tag 'patrol_wait_leader'": "Added tag 'patrol_wait_leader'",
        r"^No items were found on player alice\.?$": "No items were found on player alice",
        "Order passive: updated 1/1": "Order passive: updated 1/1",
        "Route saved": "Route saved",
        "Patrol route assigned and started": "Patrol route assigned and started",
        "^The game is frozen$": "The game is frozen",
        r"^\[bot\] chat: .*commands\.tick\.sprint\.report":
            "[bot] chat: [Server: commands.tick.sprint.report]",
    }
    for step in check.scenario_steps():
        transcript.append("> " + step)
        if step == "start":
            transcript += [package_line, "ok: " + summary]
        elif step == "expect moddedmc: loaded recruits":
            transcript.append("ok: " + loaded)
        elif step == "stop":
            raw.append(check.STOP)
        elif step.startswith("reject-log "):
            transcript.append("ok: none")
        elif assertion := check.expectation(step):
            pattern, query = assertion
            query = query or (previous[4:] if previous and previous.startswith("cmd ") else "")
            if marker := check.MARKER.fullmatch(query):
                current = marker[1]
                response = "[Not Secure] [Server] " + current
            elif current and query in samples[current]:
                response = samples[current][query]
                if query == check.QUERIES[-1]:
                    current = None
            elif query == check.TIME_QUERY:
                response = "The game time is 100 tick(s)"
            elif query == "data get entity alice UUID":
                response = uuid(OWNER)
            elif query == check.ID:
                response = uuid(ACTOR)
            elif match := re.fullmatch(r"\^Test passed\\\. Count: ([123])\$", pattern):
                response = f"Test passed. Count: {match[1]}"
            elif match := re.fullmatch(r"following entity data: (\d+)s\$", pattern):
                response = PREFIX + match[1] + "s"
            else:
                response = plain[pattern]
            if not re.search(pattern, response, re.IGNORECASE):
                raise AssertionError((pattern, response))
            raw.append(response)
            transcript.append("ok: " + response)
        previous = step
    content = ("\n".join(raw) + "\n").encode()
    transcript += ["[scenario] packaged-assets-only: 1 complete normal boots, "
                   "0 local asset JAR admission/failure lines, log SHA256="
                   + hashlib.sha256(content).hexdigest(),
                   "all checks passed; log: /own/scenario.log"]
    return "\n".join(transcript), content


class DisplacedWaitTests(unittest.TestCase):
    def test_exact_paid_frozen_wait_and_next_leg(self):
        result = check.verify_wait(phases(), 100, OWNER, ACTOR)
        self.assertEqual(result["waits"], [18, 18, 14, 16])
        self.assertEqual(result["ticks"], (40, 0, 80, 480))
        self.assertEqual(result["route_id"], 17)

    def test_refuses_old_reacquisition_and_wrong_clock_identity_or_codec(self):
        for number, field, value in (
                (2, 3, PREFIX + "[1034.5d, 101d, 1025.5d]"),
                (2, 8, PREFIX + "18b"),
                (2, 0, "The game time is 219 tick(s)"),
                (2, 2, uuid(OWNER)),
                (2, 5, PREFIX + "16b"),  # another wrapper, wrong suffix basis
                (3, 10, PREFIX + "18b"), # different persistent route ID
                (1, 4, PREFIX + "[B; 1b, 2b]")):
            samples = phases()
            samples[number][field] = value
            with self.subTest(number=number, field=field), self.assertRaises(ValueError):
                check.verify_wait(samples, 100, OWNER, ACTOR)

    def test_literal_commands_raw_receipts_and_package_report(self):
        transcript, raw = synthetic_transcript()
        result = check.verify(transcript, raw, PACKAGE)
        self.assertEqual(result["actor_uuid"], ACTOR.hex())
        with self.assertRaises(ValueError):
            check.verify(transcript.replace("cmd tick sprint 80t", "cmd tick sprint 79t"), raw, PACKAGE)
        with self.assertRaises(ValueError):
            check.verify(transcript, raw, "b" * 64)
        with self.assertRaises(ValueError):
            check.verify(transcript, raw.replace(b"PWAIT_WAITED", b"PWAIT_FORGED"), PACKAGE)
        with self.assertRaises(ValueError):
            check.verify(transcript.replace("log SHA256=", "log SHA256=0"), raw, PACKAGE)
        missing = raw.replace(b"commands.tick.sprint.report", b"unrelated sprint message", 1)
        forged = transcript.replace(hashlib.sha256(raw).hexdigest(), hashlib.sha256(missing).hexdigest())
        with self.assertRaises(ValueError):
            check.verify(forged, missing, PACKAGE)
        late = raw + b"failed to restore original actor\n"
        forged = transcript.replace(hashlib.sha256(raw).hexdigest(), hashlib.sha256(late).hexdigest())
        with self.assertRaises(ValueError):
            check.verify(forged, late, PACKAGE)


if __name__ == "__main__":
    unittest.main()
