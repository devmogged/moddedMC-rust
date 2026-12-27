import json
import struct
import unittest

from saints_owner_formation_receipt import CHANNEL, CUSTOM_PAYLOAD
from saints_swim_parent_receipt import ADULT, SUBJECT, INELIGIBLE, verify

TARGET_Y = ADULT[1] + 1.4


def packet(value):
    body = bytes([len(CHANNEL)]) + CHANNEL + json.dumps(value).encode()
    return struct.pack(">iI", CUSTOM_PAYLOAD, len(body)) + body


def brain(actor, active):
    return {"type": "brain", "entity": actor, "name": "saintsdragons:volitans",
            "tamed": False, "order": "wander", "flying": False, "target": None,
            "behaviours": [{"key": 641, "name": "swim_idle", "running": active}]}


def adult(eye=ADULT[1] + 2.8):
    return (packet(brain(5, False))
            + packet({"type": "path", "entity": 5, "position": ADULT, "route": None})
            + packet({"type": "vision", "entity": 5, "eye": [ADULT[0], eye, ADULT[2]]}))


def baby(target=None, actor=6, active=True):
    route = None if target is None else {"mode": "swim", "target": target}
    return (packet(brain(actor, active))
            + packet({"type": "path", "entity": actor, "position": SUBJECT,
                      "landing": False, "route": route}))


class WildParentReceiptTests(unittest.TestCase):
    def test_actual_old_negative_and_corrected_target(self):
        before = adult() * 2 + baby() * 2
        after = adult() * 3 + baby([ADULT[0], TARGET_Y, ADULT[2]]) * 2
        self.assertEqual(verify(before, False)[:5], (5, 6, 2, 2, 0))
        self.assertEqual(verify(after, True)[:5], (5, 6, 3, 2, 2))
        self.assertAlmostEqual(verify(after, True)[5], TARGET_Y)
        with self.assertRaises(ValueError):
            verify(before, True)
        with self.assertRaises(ValueError):
            verify(after, False)

    def test_no_wrong_adult_or_height(self):
        proper = baby([ADULT[0], TARGET_Y, ADULT[2]]) * 2
        for x, z in INELIGIBLE:
            with self.assertRaises(ValueError):
                verify(adult() * 2 + baby([x, TARGET_Y, z]) + proper, True)
        with self.assertRaises(ValueError):
            verify(adult() * 2 + baby([ADULT[0], TARGET_Y + 0.1, ADULT[2]]) + proper, True)

    def test_rejects_missing_changed_or_wrong_actor(self):
        proper = baby([ADULT[0], TARGET_Y, ADULT[2]]) * 2
        for invalid in (adult() + proper, adult() + adult(ADULT[1] + 3.0) + proper,
                        adult() * 2 + baby(actor=5) * 2, adult() * 2 + baby() + baby(actor=8),
                        adult() * 2 + baby(active=False) * 2, adult() * 2 + baby()):
            with self.assertRaises(ValueError):
                verify(invalid, False)

    def test_truncated_capture(self):
        with self.assertRaises(ValueError):
            verify(adult() * 2 + baby() * 2 + b"\x00", False)


if __name__ == "__main__":
    unittest.main()
