import json
import struct
import unittest

import saints_owner_formation_receipt as receipt


def record(packet_id, payload):
    return struct.pack(">iI", packet_id, len(payload)) + payload


def overlay(message):
    data = json.dumps(message, separators=(",", ":")).encode()
    return record(receipt.CUSTOM_PAYLOAD, bytes((len(receipt.CHANNEL),)) + receipt.CHANNEL + data)


def frames(phase, z, entity=8, active=True):
    return overlay({
        "type": "brain", "entity": entity, "name": "saintsdragons:cindervane",
        "tamed": True, "order": "follow", "flying": True, "target": None,
        "behaviours": [{"key": 6, "name": "follow_owner", "running": active}],
    }) + overlay({
        "type": "path", "entity": entity, "landing": False,
        "route": {"mode": "flight", "target": [receipt.OWNER_X[phase], 246, z]},
    })


def valid(corrected):
    return frames(0, 1029.5) * 3 + frames(1, 1031.0 if corrected else 1029.5) * 2


class OwnerFormationReceiptTests(unittest.TestCase):
    def test_protocol_778_only_reads_play_custom_payload(self):
        # Literal wire IDs keep this independent of the reader's packet constant.
        payload = b'\x16moddedmc:debug_overlay{"entity":42}'
        data = record(24, payload) + record(25, payload)
        self.assertEqual(list(receipt.debug_packets(data)), [{"entity": 42}])

    def test_actual_packet_shapes_for_both_polarities(self):
        unrelated = record(1, b"\x01x") + record(
            receipt.CUSTOM_PAYLOAD, b"\x0funrelated:other\xff"
        )
        self.assertEqual(receipt.verify(unrelated + valid(False), False), (8, [3, 2]))
        self.assertEqual(receipt.verify(valid(True), True), (8, [3, 2]))

    def test_wrong_offset_or_missing_phase_refuses(self):
        for data, corrected in (
            (valid(False), True),
            (valid(True), False),
            (frames(0, 1029.5) * 2, False),
            (frames(0, 1029.5) + frames(1, 1031.0) * 2, True),
            (valid(True) + frames(0, 1029.5), True),
        ):
            with self.subTest(corrected=corrected):
                with self.assertRaises(ValueError):
                    receipt.verify(data, corrected)

    def test_wrong_actor_or_inactive_goal_does_not_qualify(self):
        for data in (
            frames(0, 1029.5) * 2 + frames(1, 1031.0, entity=9) * 2,
            frames(0, 1029.5) * 2 + frames(1, 1031.0, active=False) * 2,
        ):
            with self.assertRaises(ValueError):
                receipt.verify(data, True)

    def test_malformed_capture_or_duplicate_json_refuses(self):
        for data in (
            b"",
            b"\x00",
            valid(True)[:-1],
            record(receipt.CUSTOM_PAYLOAD, b"\xff\xff\xff\xff\xff"),
            record(receipt.CUSTOM_PAYLOAD, b"\x7fshort"),
            record(receipt.CUSTOM_PAYLOAD, bytes((len(receipt.CHANNEL),))
                   + receipt.CHANNEL + b'{"type":"path","type":"brain"}'),
            record(receipt.CUSTOM_PAYLOAD, bytes((len(receipt.CHANNEL),))
                   + receipt.CHANNEL + b'{"type":"path","target":NaN}'),
        ):
            with self.assertRaises(ValueError):
                receipt.verify(data, True)


if __name__ == "__main__":
    unittest.main()
