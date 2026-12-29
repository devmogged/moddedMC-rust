"""Synthetic bytes/receipts only; never start a server or client."""

from collections import Counter
import json
import struct
import unittest

import check_tracker_moving_view as check

# Model the published protocol independently of the reader.
LOGIN, ADD, REMOVE, CENTER, FORGET, CHAT, RESPAWN, RADIUS = 50, 1, 78, 96, 38, 124, 84, 97
POSITIONS = {"park": (71, 64), "west": (64, 64), "east": (78, 64)}
W = struct.pack(">4i", 618, 1, 0, 1), struct.pack(">4i", 618, 1, 0, 2)
E = struct.pack(">4i", 618, 2, 0, 1), struct.pack(">4i", 618, 2, 0, 2)
MARKERS = {
    W[0]: (72, 1032.5), W[1]: (50, 1035.5),
    E[0]: (72, 1256.5), E[1]: (50, 1259.5),
}
SCHEDULE = {
    "watch_a": (("park", "park"), ("west", "west"), ("a_east", "east"),
                ("a_west", "west"), ("b_east", "west"), ("swap", "east")),
    "watch_b": (("park", "park"), ("west", "west"), ("a_east", "west"),
                ("a_west", "west"), ("b_east", "east"), ("swap", "west")),
    "cold_a": (("start", "west"), ("swap", "east"), ("a_west", "west")),
    "cold_b": (("start", "east"), ("swap", "west"), ("a_west", "west")),
}


def vi(number):
    number &= 0xffffffff
    data = bytearray()
    while number >= 128:
        data.append((number & 127) | 128)
        number >>= 7
    data.append(number)
    return bytes(data)


def string(value):
    data = value.encode("ascii")
    return vi(len(data)) + data


def frame(packet, payload):
    return struct.pack(">iI", packet, len(payload)) + payload


def login(distance=3, *, version=777):
    dimension = string("minecraft:overworld")
    # The independently checked 778 writer removes the seed and debug flag.
    seed = struct.pack(">q", 123) if version == 777 else b""
    debug = bytes((0,)) if version == 777 else b""
    payload = (struct.pack(">i?", 1, False) + vi(1) + dimension + vi(20)
               + vi(distance) + vi(3) + bytes((0, 1, 0)) + vi(0) + dimension
               + seed + vi(0) + vi(0) + debug + bytes((0, 0))
               + vi(0) + vi(63) + bytes((0, 0)))
    return frame(LOGIN if version == 777 else 51, payload)


def spawn(entity_id, identity, *, sequence=b"\0", kind=None, x=None, version=777):
    wanted_kind, wanted_x = MARKERS[identity]
    if version == 778 and wanted_kind == 72:
        wanted_kind = 74
    return frame(
        ADD, vi(entity_id) + identity + vi(wanted_kind if kind is None else kind)
        + struct.pack(">3d", wanted_x if x is None else x, 300, 1032.5)
        + sequence + b"\0\0\0" + vi(0),
    )


def remove(*ids, version=777):
    return frame(REMOVE if version == 777 else 79, vi(len(ids)) + b"".join(vi(value) for value in ids))


def forget(region, *, version=777):
    x, z = POSITIONS[region]
    return frame(FORGET if version == 777 else 39, struct.pack(">2i", z, x))


def center(region, *, version=777):
    return frame(CENTER if version == 777 else 97, b"".join(vi(value) for value in POSITIONS[region]))


def probe(name, phase, *, overlay=0, extra=b"", version=777):
    text = ("tracker618_probe_" + name + "_" + phase).encode("ascii")
    return frame(CHAT if version == 777 else 125,
                 b"\x08" + struct.pack(">H", len(text)) + text + bytes((overlay,)) + extra)


def capture(name, *, offset=0, fault=None, version=777):
    ids = {identity: index + 10 + offset for index, identity in enumerate(W + E)}
    events = [login(version=version), center("park", version=version)]
    previous = None
    active = ()
    for phase, region in SCHEDULE[name]:
        wanted = {"park": (), "west": W, "east": E}[region]
        if previous is not None and previous != region:
            events.append(forget(previous, version=version))
        events.append(center(region, version=version))
        leaves = [identity for identity in active if identity not in wanted]
        enters = [identity for identity in wanted if identity not in active]
        if leaves:
            events.append(remove(*(ids[identity] for identity in leaves), version=version))
        for identity in enters:
            events.append(spawn(ids[identity], identity, version=version))
        if fault == "churn" and phase == "b_east" and name == "watch_a":
            events += [remove(ids[W[0]], version=version), spawn(ids[W[0]], W[0], version=version)]
        events.append(probe(name, phase, version=version))
        active, previous = wanted, region
    return b"".join(events)


def scenario_receipts():
    # Smaller literal source models actual runner syntax and clean two boots.
    clock = r"await-cmd 5 ^The game time is [0-9]+ tick\(s\)$ && execute in minecraft:overworld run time query gametime"
    scene = ["start", "await 5 joined warm", clock, "cmd tick sprint 20t",
             "await 5 sprint done", clock, "stop", "start", "await 5 joined cold",
             clock, "cmd tick sprint 120t", "await 5 sprint done", clock, "stop",
             "reject-log error"]
    responses = iter(("joined warm", "The game time is 12 tick(s)", "sprint done",
                      "The game time is 32 tick(s)", "joined cold",
                      "The game time is 40 tick(s)", "sprint done", "The game time is 160 tick(s)"))
    console = []
    raw = []
    for step in scene:
        console.append("> " + step)
        if step == "start":
            raw.append("Started server; took synthetic")
        elif step == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif step.startswith("await"):
            response = next(responses)
            console.append("ok: " + response)
            raw.append(response)
        elif step.startswith("reject-log"):
            console.append("ok: none")
    console.append("all checks passed; log: run/scenario.log")
    return "\n".join(scene), "\n".join(console), "\n".join(raw).encode("utf-8")


class TrackerReceiptTests(unittest.TestCase):
    def setUp(self):
        self.captures = {name: capture(name, offset=100 if name.startswith("cold") else 0)
                         for name in SCHEDULE}

    def rejected(self, name, mutated):
        captures = dict(self.captures)
        captures[name] = mutated
        with self.assertRaises((ValueError, struct.error)):
            check.check_captures(captures)

    def test_complete_warm_and_cold(self):
        observed = check.check_captures(self.captures)
        self.assertEqual(set(observed["watch_a"]), set(W + E))
        self.assertEqual(observed["cold_a"][W[0]], 110)
        self.assertEqual(observed["watch_b"][W[0]], 10)

    def test_old_only_leave_and_stationary_view(self):
        original = self.captures["watch_a"]
        self.rejected("watch_a", original.replace(remove(10, 11), b"", 1))
        self.rejected("watch_a", original.replace(forget("west"), b"", 1))
        self.rejected("watch_a", capture("watch_a", fault="churn"))

    def test_exact_marker_uid_and_kind(self):
        original = self.captures["watch_a"]
        replaced = struct.pack(">4i", 618, 1, 0, 99)
        self.rejected("watch_a", original.replace(W[0], replaced))
        self.rejected("watch_a", original.replace(spawn(10, W[0]), spawn(10, W[0], kind=50), 1))
        self.rejected("watch_a", original.replace(spawn(10, W[0]), spawn(10, W[0], x=1000.0), 1))
        self.rejected("watch_a", original.replace(spawn(10, W[0]), spawn(10, W[0]) * 2, 1))

    def test_same_boot_runtime_and_cold_uuid(self):
        self.rejected("watch_b", capture("watch_b", offset=20))
        self.rejected("cold_a", self.captures["cold_a"].replace(W[1], struct.pack(">4i", 618, 9, 0, 2)))
        self.rejected("watch_a", self.captures["watch_a"].replace(
            probe("watch_a", "swap"), spawn(10, E[0]) + probe("watch_a", "swap")))
        old = self.captures["watch_a"]
        first = spawn(10, W[0])
        suffix = old.split(first, 1)[1].replace(first, spawn(99, W[0]), 1)
        self.rejected("watch_a", old.split(first, 1)[0] + first + suffix)

    def test_actual_login_view_and_markers(self):
        original = self.captures["watch_a"]
        self.rejected("watch_a", original.replace(login(), login(4), 1))
        self.rejected("watch_a", original.replace(center("east"), center("west"), 1))
        self.rejected("watch_a", original.replace(probe("watch_a", "a_east"), probe("watch_b", "a_east"), 1))
        self.rejected("watch_a", original.replace(probe("watch_a", "a_east"),
                                                  probe("watch_a", "a_east", overlay=1), 1))
        self.rejected("watch_a", original.replace(probe("watch_a", "a_east"),
                                                  probe("watch_a", "a_east", extra=b"\0"), 1))
        self.rejected("watch_a", original + probe("watch_a", "swap", overlay=1))
        self.rejected("watch_a", original + probe("watch_a", "swap", extra=b"\0"))
        self.rejected("watch_a", original + frame(RESPAWN, b""))
        self.rejected("watch_a", original + frame(RADIUS, vi(4)))
        self.rejected("watch_a", original + remove(12))
        self.rejected("watch_a", original + center("park"))
        self.rejected("watch_a", original + forget("east"))

    def test_complete_frame_and_nonzero_compact_velocity(self):
        original = self.captures["watch_a"]
        nonzero = spawn(10, W[0], sequence=b"\x01\0\0\0\0\0")
        extended = spawn(10, W[0], sequence=b"\x04\0\0\0\0\0" + vi(8))
        for packet in (nonzero, extended):
            check.check_capture("watch_a", original.replace(spawn(10, W[0]), packet, 1))
        self.rejected("watch_a", original[:-1])
        self.rejected("watch_a", original + frame(ADD, b"\x80\0"))
        self.rejected("watch_a", original + frame(REMOVE, b"\x02\x0a"))
        self.rejected("watch_a", original + remove(10, 10))

    def test_exact_source_registry_admission(self):
        packet_data = {"version": 777, "clientbound": {"play": check.PACKETS}}
        entity_data = {"item": {"id": 72}, "experience_orb": {"id": 50}}
        packets = json.dumps(packet_data).encode()
        entities = json.dumps(entity_data).encode()
        check.validate_registries(packets, entities)
        for wrong in (packets.replace(b"777", b"778"), packets.replace(b'"login": 50', b'"login": 49')):
            with self.assertRaises(ValueError):
                check.validate_registries(wrong, entities)
        with self.assertRaises(ValueError):
            check.validate_registries(packets, entities.replace(b"72", b"71"))

    def test_current_registry_778_full_four_captures_and_layout(self):
        # Independent exact current registry rows; not copied from checker constants.
        packet_data = {"version": 778, "clientbound": {"play": {
            "add_entity": 1, "forget_level_chunk": 39, "login": 51,
            "remove_entities": 79, "respawn": 85, "set_chunk_cache_center": 97,
            "set_chunk_cache_radius": 98, "system_chat": 125,
        }}}
        entity_data = {"item": {"id": 74}, "experience_orb": {"id": 50}}
        packets = json.dumps(packet_data).encode()
        entities = json.dumps(entity_data).encode()
        version = check.validate_registries(packets, entities)
        self.assertEqual(version, 778)
        captures = {name: capture(name, offset=100 if name.startswith("cold") else 0, version=778)
                    for name in SCHEDULE}
        self.assertEqual(check.check_captures(captures, version),
                         check.check_captures(self.captures))
        # Historical metadata, incorrect IDs and unknown versions must not
        # silently admit current captures or decode a different wire layout.
        for wrong in (packets.replace(b"778", b"779"),
                      packets.replace(b'"login": 51', b'"login": 50'),
                      packets.replace(b"778", b"777")):
            with self.assertRaises(ValueError):
                check.validate_registries(wrong, entities)
        with self.assertRaises(ValueError):
            check.validate_registries(packets, entities.replace(b"74", b"72"))
        with self.assertRaises((ValueError, struct.error)):
            check.check_captures(self.captures, version)
        with self.assertRaises((ValueError, struct.error)):
            check.check_captures(captures, 777)
        current = captures["watch_a"]
        for bad in (
            current.replace(login(version=778), frame(51, login()[8:]), 1),
            current.replace(spawn(10, W[0], version=778),
                            spawn(10, W[0], kind=72, version=778), 1),
            current.replace(forget("west", version=778), b"", 1),
            capture("watch_a", fault="churn", version=778),
            current + frame(85, b""),
            current + frame(98, vi(4)),
            current[:-1],
        ):
            with self.subTest(bad=bad[:24]), self.assertRaises((ValueError, struct.error)):
                check.check_captures(dict(captures, watch_a=bad), version)
        historical = self.captures["watch_a"]
        self.rejected("watch_a", historical.replace(login(), frame(50, login(version=778)[8:]), 1))

    def test_console_exact_clock_and_receipts(self):
        scene, console, raw = scenario_receipts()
        self.assertEqual(check.check_console(scene, console, raw), [20, 120])
        for changed in (
            console.replace("32 tick(s)", "33 tick(s)"),
            console.replace("> cmd tick sprint 20t\n", ""),
            console.replace("ok: joined warm\n", ""),
        ):
            with self.assertRaises(ValueError):
                check.check_console(scene, changed, raw)
        for changed in (raw.replace(b"joined warm\n", b""),
                        raw.replace(b"exit-code=0", b"exit-code=1", 1),
                        raw + b"\nmoddedmc: loaded 1 mods in 1s"):
            with self.assertRaises(ValueError):
                check.check_console(scene, console, changed)

    def test_literal_fixture_has_loaded_view_and_no_cold_recreation(self):
        scene = check.steps(check.FIXTURE.read_text(encoding="utf-8"))
        self.assertEqual(scene.count("start"), 2)
        self.assertEqual(scene.count("stop"), 2)
        warm = scene[:scene.index("stop")]
        cold = scene[scene.index("stop") + 1:]
        self.assertEqual(sum(step.startswith("cmd summon ") for step in warm), 4)
        self.assertFalse(any(step.startswith(("cmd summon ", "cmd setblock ", "cmd fill ",
                                             "cmd data ", "mods ", "datapack "))
                             for step in cold))
        for step in warm:
            if step.startswith("cmd summon "):
                self.assertNotIn("NoGravity", step)
                self.assertNotIn("OnGround", step)
        expected_probes = {
            f'cmd tellraw {name} {{"text":"tracker618_probe_{name}_{phase}"}}'
            for name, phases in SCHEDULE.items() for phase, _ in phases
        }
        self.assertEqual(Counter(step for step in scene if "cmd tellraw " in step and "tracker618_probe_" in step),
                         Counter(expected_probes))
        for cmd in expected_probes:
            pos = scene.index(cmd)
            self.assertEqual(sum(s.startswith("bot expect entity-within ") for s in scene[pos-10:pos]), 4)
            self.assertTrue(scene[pos-10].startswith("bot expect block-within "))
        self.assertEqual(Counter(step.split()[2] for step in scene
                                 if step.startswith("cmd tellraw ") and "packet_fence_" in step), Counter(SCHEDULE.keys()))
        self.assertEqual(sum("nbt=" in step for step in scene), 4)
        for arm in (warm, cold):
            rest = next(index for index, step in enumerate(arm) if "_REST$ && " in step)
            final = next(index for index, step in enumerate(arm) if "_FINAL$ && " in step)
            self.assertEqual(arm[rest + 2], "cmd tick sprint 120t")
            self.assertTrue(all("nbt=" not in s for s in arm[rest+1:final]))
            for line in (arm[rest], arm[final]):
                self.assertEqual(line.count("OnGround:1b,Motion:[0.0d,0.0d,0.0d]"), 4)


if __name__ == "__main__":
    unittest.main()
