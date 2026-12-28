import struct
import unittest
from unittest.mock import patch

import drifter_cooldown_receipts as reader


def varint(value):
    result = bytearray()
    while value >= 128:
        result.append((value & 127) | 128)
        value >>= 7
    result.append(value)
    return bytes(result)


def frame(packet_id, payload):
    return struct.pack(">iI", packet_id, len(payload)) + payload


def cooldown(key, ticks, packet_id=reader.COOLDOWN_ID):
    key = key.encode()
    return frame(packet_id, varint(len(key)) + key + varint(ticks))


def sound(selector=1461, category=7, packet_id=reader.SOUND_ID):
    tail = struct.pack(">iiiffq", 8, 16, 24, 1.0, 1.0, 0)
    return frame(packet_id, varint(selector) + varint(category) + tail)


def inline_sound(key="minecraft:item.shield.break", category=7, with_range=False, packet_id=reader.SOUND_ID):
    key = key.encode()
    tail = struct.pack(">iiiffq", 8, 16, 24, 1.0, 1.0, 0)
    optional = b"\x01" + struct.pack(">f", 16.0) if with_range else b"\x00"
    return frame(packet_id,
                 b"\x00" + varint(len(key)) + key + optional + varint(category) + tail)


class DrifterCooldownReceiptTest(unittest.TestCase):
    def test_actual_group_duration_and_other_packets(self):
        raw = frame(25, b"unrelated packet") + cooldown("other:key", 1) + sound(1460)
        self.assertEqual(reader.verify_shield(raw + cooldown("shield", 100) + sound(), 100), ("shield", 100))
        self.assertEqual(reader.verify_shield(raw + cooldown("minecraft:shield", 60) + inline_sound(with_range=True), 60),
                         ("minecraft:shield", 60))

    def test_missing_wrong_extra_and_expired_shield(self):
        valid = cooldown("shield", 100) + sound()
        for raw in [b"", cooldown("demo:shield", 100) + sound(), cooldown("shield", 60) + sound(),
                    valid + cooldown("shield", 100), valid + cooldown("minecraft:shield", 0),
                    cooldown("shield", 100), valid + sound(),
                    cooldown("shield", 100) + sound(category=3)]:
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                reader.verify_shield(raw, 100)

    def test_truncated_invalid_and_trailing_packets_fail_closed(self):
        valid = cooldown("shield", 100) + sound()
        payload = varint(6) + b"shield"
        for raw in [
            valid[:-1], valid + b"x", frame(-1, b""), frame(22, b"\x80"),
            frame(22, b"\x86\x00shield\x64"),
            frame(22, payload + b"\xff\xff\xff\xff\x0f"),
            frame(22, b"\x01\xff\x64"), frame(22, b"\x09bad space\x64"),
            frame(22, payload + b"\x64\x00"), valid + frame(22, b""),
            cooldown("shield", 100) + frame(119, varint(1461)+b"\x07"),
            cooldown("shield", 100) + sound(1992),
            cooldown("shield", 100) + frame(119, b"\x00\x01x\x02"),
            cooldown("shield", 100) + sound()[:-1]
        ]:
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                reader.verify_shield(raw, 100)

    def test_exact_current_registry_keeps_cooldown_and_event_identity(self):
        self.assertEqual(reader.registry_profile(777), (22, 119, 1461, 1991))
        self.assertEqual(reader.registry_profile(778), (23, 120, 1008, 2049))
        # The expected new IDs below deliberately do not use the parser's constants.
        spin = cooldown("shield", 100, packet_id=23)
        dash = cooldown("minecraft:shield", 60, packet_id=23)
        current_break = sound(1008, packet_id=120)
        # 119 is the current entity-sound packet, not positional sound.
        unrelated = frame(119, b"unrelated entity sound") + sound(1007, packet_id=120)
        unrelated += sound(2049, packet_id=120) + cooldown("other:key", 1, packet_id=23)
        self.assertEqual(reader.verify_shield(unrelated + spin + current_break, 100, 778), ("shield", 100))
        self.assertEqual(reader.verify_shield(dash + inline_sound(with_range=True, packet_id=120), 60, 778),
                         ("minecraft:shield", 60))

    def test_current_profile_rejects_old_mixed_and_invalid_receipts(self):
        spin = cooldown("shield", 100, packet_id=23)
        current_break = sound(1008, packet_id=120)
        current = spin + current_break
        legacy = cooldown("shield", 100) + sound()
        for raw, version in [
            (current, 777), (legacy, 778),
            (spin + sound(), 778), (cooldown("shield", 100) + current_break, 778),
            (spin + sound(1461, packet_id=120), 778),
            (spin + sound(1008, category=3, packet_id=120), 778),
            (current + sound(2050, packet_id=120), 778),
            (current + current_break, 778), (current + spin, 778),
            (current[:-1], 778), (current + frame(23, b""), 778),
            (cooldown("shield", 60, packet_id=23) + current_break, 778),
            (current, 779),  # advertised game protocol, not the registry profile
            (current, "778"), (current, 778.0), (current, True),
        ]:
            with self.subTest(raw=raw, version=version), self.assertRaises(ValueError):
                reader.verify_shield(raw, 100, version)

    def test_bounded_read_and_expected_values(self):
        raw = cooldown("shield", 100) + sound()
        with patch.object(reader, "MAX_BYTES", 1), self.assertRaisesRegex(ValueError, "oversized"):
            reader.verify_shield(raw, 100)
        with self.assertRaises(ValueError):
            reader.verify_shield(raw, 99)


if __name__ == "__main__":
    unittest.main()
