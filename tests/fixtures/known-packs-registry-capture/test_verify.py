"""Synthetic raw frame controls; no server, pack acquisition, audio or game run."""
import hashlib
import struct
import tempfile
import unittest
from pathlib import Path

import verify as v

CONFIG = {"select_known_packs": 15, "registry_data": 7, "update_tags": 14, "finish_configuration": 3}
PLAY = {"update_tags": 137, "system_chat": 124}
METADATA = {"version": 777, "clientbound": {"config": CONFIG, "play": PLAY}}
HOLDERS = {category: dict(zip(names, (1, 2, 3), strict=True)) for category, names in v.NAMES.items()}
ORDINARY = ("minecraft:worldgen/biome", "minecraft:dimension_type", "minecraft:trim_material",
            "minecraft:trim_pattern", "minecraft:banner_pattern", "minecraft:wolf_variant",
            "minecraft:enchantment", "minecraft:instrument")


def varint(value):
    data = bytearray()
    while value >= 128:
        data.append((value & 127) | 128)
        value >>= 7
    data.append(value)
    return bytes(data)


def string(value):
    data = value.encode("utf-8")
    return varint(len(data)) + data


def utf(value):
    data = value.encode("utf-8")
    return struct.pack(">H", len(data)) + data


def nbt_body(node, reverse=False):
    kind, value = node
    if kind == 3:
        return struct.pack(">i", value)
    if kind == 8:
        return utf(value)
    if kind == 10:
        fields = reversed(value) if reverse else value
        return b"".join(bytes((child[0],)) + utf(name) + nbt_body(child, reverse)
                        for name, child in fields) + b"\x00"
    raise AssertionError("unsupported synthetic authoring tag")


def nbt(node, reverse=False):
    return bytes((node[0],)) + nbt_body(node, reverse)


def frame(packet_id, payload):
    return struct.pack(">iI", packet_id, len(payload)) + payload


def registry(name, entries, reverse=False):
    payload = string(name) + varint(len(entries))
    for key, data in entries:
        payload += string(key) + bytes((data is not None,))
        if data is not None:
            payload += nbt(data, reverse)
    return frame(CONFIG["registry_data"], payload)


def tag_table(revision):
    marker = 1 if revision == "A" else 2
    return {category: {v.MARK: (marker,), v.CONTROL: (3,)} for category in v.KINDS}


def tag_payload(table):
    payload = varint(len(table))
    for category, entries in table.items():
        payload += string(category) + varint(len(entries))
        for key, ids in entries.items():
            payload += string(key) + varint(len(ids)) + b"".join(varint(id) for id in ids)
    return payload


def offer():
    return frame(CONFIG["select_known_packs"], varint(1) + string("minecraft") + string("core") + string("26.3"))


def config_bytes(revision, core, reverse=False):
    old = revision == "A"
    ordinary = (10, (("sample", (3, 1)),))
    frames = [offer()]
    for name in ORDINARY:
        frames.append(registry(name, [("minecraft:ordinary", None if core else ordinary)], reverse))
    frames.append(registry(v.CHAT, [("minecraft:chat", None if core else ordinary), ("minecraft:raw", ordinary)]))
    frames.append(registry(v.PAINT, [
        (v.VANILLA, (None if core else v.expected_paint("Vanilla Original")) if old else v.expected_paint("Registry Override")),
        (v.CONTROL, v.expected_paint("Registry Control")),
        (v.MARK, v.expected_paint("Registry A" if old else "Registry B")),
    ], reverse))
    frames.append(frame(CONFIG["update_tags"], tag_payload(tag_table(revision))))
    frames.append(frame(CONFIG["finish_configuration"], b""))
    return b"".join(frames)


def marker(name, phase):
    return frame(PLAY["system_chat"], b"\x08" + utf(f"K622_{name}_{phase}") + b"\x00")


def play_bytes(name):
    return (marker(name, "A") + frame(PLAY["update_tags"],
            tag_payload({"minecraft:mob_effect": tag_table("B")["minecraft:mob_effect"]}))
            + marker(name, "B"))


def log_bytes():
    lines = ["Started server; took 1ms"]
    for revision in ("A", "B"):
        lines.extend(f"[bot] joined as {name} at Vector3 {{ x: 0, y: 80, z: 0 }}" for name in v.GROUPS[revision])
        if revision == "A":
            lines.extend(["[bot] moddedmc_harness_packet_fence_1"] * 2)
    lines.extend(["[scenario] normal-stop exit-code=0", "Started server; took 2ms"])
    lines.extend(f"[bot] joined as {name} at Vector3 {{ x: 0, y: 80, z: 0 }}" for name in v.GROUPS["C"])
    lines.append("[scenario] normal-stop exit-code=0")
    return ("\n".join(lines) + "\n").encode()


class RegistryReceiptTest(unittest.TestCase):
    def test_complete_side_by_side_and_typed_nested_nbt(self):
        for revision in ("A", "B"):
            full = v.configuration(config_bytes(revision, False), CONFIG)
            core = v.configuration(config_bytes(revision, True), CONFIG)
            v.compare_modes(full, core)
            v.controls(full, revision, False, HOLDERS)
            v.controls(core, revision, True, HOLDERS)
            self.assertEqual(full, v.configuration(config_bytes(revision, False, reverse=True), CONFIG))
        for core in (False, True):
            a = v.configuration(config_bytes("A", core), CONFIG)
            b = v.configuration(config_bytes("B", core), CONFIG)
            v.compare_revision(a, b)
            with self.assertRaises(ValueError):
                v.compare_revision(a, a)

    def test_nbt_bounds_malformed_and_cesu8(self):
        raw = b"\xc0\x80\xed\xa0\xbd\xed\xb8\x80"
        r = v.Reader(struct.pack(">H", len(raw)) + raw)
        self.assertEqual(r.nbt_string(), "\x00\U0001f600")
        r.end()
        for raw in (b"\x00", b"\xf0\x9f\x98\x80", b"\xed\xa0\xbd"):
            with self.assertRaises(ValueError):
                v.Reader(struct.pack(">H", len(raw)) + raw).nbt_string()
        with self.assertRaises(ValueError):
            v.Reader(b"").nbt(10, v.MAX_DEPTH + 1)
        with self.assertRaises(ValueError):
            v.Reader(b"\x00" * 4).nbt(0)
        with self.assertRaises(ValueError):
            v.Reader(b"\x00" + struct.pack(">i", 1)).nbt(9)
        with self.assertRaises(ValueError):
            v.Reader(struct.pack(">i", -1)).nbt(7)
        with self.assertRaises(ValueError):
            v.Reader(b"\x03" + utf("x") + b"\x00" * 4 + b"\x03" + utf("x") + b"\x00" * 4 + b"\x00").nbt(10)
        budget = v.Budget()
        budget.nodes = v.MAX_NODES
        with self.assertRaises(ValueError):
            v.Reader(b"\x00", budget).nbt(1)

    def test_bad_phase_duplicate_truncated_and_leaked_keys(self):
        valid = config_bytes("A", False)
        for raw in (valid[:-1], valid + frame(CONFIG["finish_configuration"], b""),
                    frame(CONFIG["finish_configuration"], b"") + valid,
                    offer() + valid,
                    valid + b"\x00"):
            with self.assertRaises(ValueError):
                v.configuration(raw, CONFIG)
        duplicate = registry("minecraft:a", [("fixture:x", None), ("fixture:x", None)])
        with self.assertRaises(ValueError):
            v.configuration(offer() + duplicate, CONFIG)
        with self.assertRaises(ValueError):
            v.compare_modes(v.configuration(valid, CONFIG), v.configuration(valid, CONFIG))
        with self.assertRaises(ValueError):
            v.controls(v.configuration(valid, CONFIG), "B", False, HOLDERS)
        with self.assertRaises(ValueError):
            v.tags(tag_payload({"minecraft:item": {"fixture:bad": (1, 1)}}))
        with self.assertRaises(ValueError):
            v.tags(tag_payload({"minecraft:item": {"fixture:bad": (65536,)}}))
        with self.assertRaises(ValueError):
            v.Reader(b"\x80\x00").varint()

    def test_live_play_update_between_exact_markers(self):
        name = "ka_e1"
        expected = tag_table("B")["minecraft:mob_effect"]
        valid = play_bytes(name)
        v.play_update(valid, PLAY, name, expected)
        packet = frame(PLAY["update_tags"], tag_payload({"minecraft:mob_effect": expected}))
        for raw in (packet + valid, valid + packet, marker(name, "A") + marker(name, "B"),
                    valid + marker(name, "B"),
                    marker(name, "A") + frame(PLAY["update_tags"], tag_payload({"minecraft:mob_effect": tag_table("A")["minecraft:mob_effect"]})) + marker(name, "B"),
                    frame(PLAY["system_chat"], b"\x08" + utf("K622_ka_e1_A") + b"\x01") + packet + marker(name, "B")):
            with self.assertRaises(ValueError):
                v.play_update(raw, PLAY, name, expected)

    def test_full_receipt_and_wrong_file_or_log_refused(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            for revision, names in v.GROUPS.items():
                for name in names:
                    mode = v.mode(name)
                    (directory / f"bot-{name}.{mode}.config.packets").write_bytes(
                        config_bytes("B" if revision == "C" else revision, mode != "empty"))
            for name in v.PRIMARY:
                (directory / f"bot-{name}.packets").write_bytes(play_bytes(name))
            receipts = v.verify(directory, METADATA, HOLDERS, log_bytes())
            self.assertEqual(len(receipts), 12)
            self.assertEqual(receipts["bot-ka_e1.packets"], hashlib.sha256(play_bytes("ka_e1")).hexdigest())
            for raw in (log_bytes().replace(b"normal-stop exit-code=0", b"normal-stop exit-code=1", 1),
                        log_bytes() + b"moddedmc: using local release assets\n",
                        log_bytes().replace(b"joined as ka_e2", b"joined as ka_e1"),
                        log_bytes() + b"[mods] SHA256 fake.jar\n"):
                with self.assertRaises(ValueError):
                    v.verify_log(raw)
            rogue = directory / "bot-extra.packets"
            rogue.write_bytes(b"x")
            with self.assertRaises(ValueError):
                v.verify(directory, METADATA, HOLDERS, log_bytes())
            rogue.unlink()
            # Same-name warm configuration on revised generation cannot reuse A's bytes.
            (directory / "bot-kb_e2.empty.config.packets").write_bytes(config_bytes("A", False))
            with self.assertRaises(ValueError):
                v.verify(directory, METADATA, HOLDERS, log_bytes())


if __name__ == "__main__":
    unittest.main()
