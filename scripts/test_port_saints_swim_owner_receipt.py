import json
import struct
import unittest

from saints_owner_formation_receipt import CHANNEL, CUSTOM_PAYLOAD
from saints_swim_owner_receipt import OWNER, OFFSET, verify


def packet(value):
    body = bytes([len(CHANNEL)]) + CHANNEL + json.dumps(value).encode()
    return struct.pack(">iI", CUSTOM_PAYLOAD, len(body)) + body


def observation(y, actor=7, x=OWNER[0], *, goal=True, mode="swim", order="follow"):
    brain = {
        "type": "brain", "entity": actor, "name": "saintsdragons:volitans",
        "tamed": True, "order": order, "flying": False, "target": None,
        "behaviours": [{"key": 641, "name": "swim_idle", "running": goal}],
    }
    path = {"type": "path", "entity": actor, "landing": False,
            "route": {"mode": mode, "target": [x, y, OWNER[2]]}}
    return packet(brain) + packet(path)


class SubmergedOwnerReceiptTests(unittest.TestCase):
    def test_old_and_new_target_polarity(self):
        old = observation(OWNER[1]) * 2
        new = observation(OWNER[1] + OFFSET) * 3
        self.assertEqual(verify(old, False), (7, 2))
        self.assertEqual(verify(new, True), (7, 3))
        with self.assertRaises(ValueError):
            verify(old, True)
        with self.assertRaises(ValueError):
            verify(new, False)

    def test_rejects_non_follow_or_wrong_location(self):
        for data in (observation(OWNER[1], goal=False),
                     observation(OWNER[1], x=OWNER[0] + 1),
                     observation(OWNER[1], mode="flight"),
                     observation(OWNER[1], order="wander")):
            with self.subTest(data=data), self.assertRaises(ValueError):
                verify(data * 2, False)

    def test_rejects_changed_actor_or_wrong_height(self):
        for bad in (observation(OWNER[1], actor=8), observation(OWNER[1] + 0.1)):
            with self.assertRaises(ValueError):
                verify(observation(OWNER[1]) + bad, False)

    def test_rejects_insufficient_or_truncated_capture(self):
        one = observation(OWNER[1])
        for bad in (one, one * 2 + b"\x00"):
            with self.assertRaises(ValueError):
                verify(bad, False)


if __name__ == "__main__":
    unittest.main()
