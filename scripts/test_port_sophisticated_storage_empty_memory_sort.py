"""Static qualification of the held empty-memory sort/cold receipt; no launch."""

from collections import Counter
import hashlib
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


POS = "1025 100 1025"
BLOCK = "sophisticatedstorage:netherite_barrel[facing=north]"
BEFORE = (
    (6, "iron_ingot", 5, None), (7, "cobblestone", 2, None),
    (8, "cobblestone", 60, None), (9, "diamond", 3, 8),
    (10, "diamond", 4, 7), (11, "cobblestone", 20, None),
    (12, "gold_ingot", 1, None),
)
AFTER = (
    (0, "cobblestone", 64, None), (1, "diamond", 4, 7),
    (2, "diamond", 3, 8), (6, "iron_ingot", 5, None),
    (7, "cobblestone", 2, None), (8, "cobblestone", 16, None),
    (9, "gold_ingot", 1, None),
)
SETTINGS = (
    'sortBy:"count",locked:1b,lockedSlots:{"5":{id:"minecraft:cobblestone",count:1}},'
    '"sophisticatedstorage:noSortSlots":[I;4],'
    '"sophisticatedstorage:memorySlots":{"0":"minecraft:cobblestone",'
    '"1":{id:"minecraft:diamond",count:1,components:{"minecraft:custom_data":{Mark:7}}},'
    '"2":{id:"minecraft:diamond",count:1,components:{"minecraft:custom_data":{Mark:8}}},'
    '"3":99,"4":"minecraft:cobblestone","5":"minecraft:cobblestone",'
    '"6":"minecraft:cobblestone","7":"minecraft:cobblestone",'
    '"13":"minecraft:redstone","99":"minecraft:cobblestone"}'
)


def stack(row):
    slot, item, count, marker = row
    component = "" if marker is None else f',components:{{"minecraft:custom_data":{{Mark:{marker}}}}}'
    return f'{{Slot:{slot}b,id:"minecraft:{item}",count:{count}{component}}}'


def saved(rows):
    return "{Items:[" + ",".join(map(stack, rows)) + "]," + SETTINGS + "}"


def query(rows, marker):
    plain = " ".join(
        f"unless data block {POS} Items[{{Slot:{slot}b}}].components"
        for slot, _, _, mark in rows if mark is None
    )
    return (
        f"execute if loaded {POS} if block {POS} {BLOCK} if data block {POS} {saved(rows)} "
        f"if data block {POS} Items[6] unless data block {POS} Items[7] "
        f"unless data block {POS} UpgradeItems[0] {plain} "
        f"unless data entity tester Inventory[0] run say SS5779{marker}"
    )


def total(rows):
    result = Counter()
    for _, item, count, mark in rows:
        result[item, mark] += count
    return result


class EmptyMemorySortReceipt(unittest.TestCase):
    def setUp(self):
        path = fast_scenario.ROOT / "tests/scenarios/sophisticated-storage-empty-memory-sort.txt"
        self.steps, _ = fast_scenario.read_strict_scenario(path)

    def assertion(self, step):
        verb, arg = step.split(None, 1)
        _, _, command, _, compiled = fast_scenario.parse_assertion(verb, arg)
        self.assertEqual(len(compiled), 1)
        return command, compiled[0]

    def matches(self, regex, positive, *negative):
        self.assertIsNotNone(regex.search(positive), positive)
        for value in negative:
            self.assertIsNone(regex.search(value), value)

    def marker(self, index, rows, label):
        command, regex = self.assertion(self.steps[index])
        self.assertEqual(command, query(rows, label))
        name = "SS5779" + label
        self.assertEqual(regex.pattern,
                         r"^(?:(?-i:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO)\s+)?"
                         + rf"(?-i:\[Server\] {name})$")
        self.matches(regex, f"[Server] {name}", f"[Server] x{name}",
                     f"[Server] {name.lower()}", f"[Server] {name} extra",
                     f"[bot] chat: [Server] {name}", f"run say {name}",
                     f"[Not Secure] [Server] {name}",
                     f"12:00:00 INFO [Not Secure] [Server] {name}")
        self.assertIsNotNone(regex.search(f"12:00:00 INFO [Server] {name}"))
        self.assertIsNone(regex.search(f"12:00:00 INFO run say {name}"))

    def raw(self, index, rows):
        # Keep raw observations as well as the separate typed, cardinality
        # and absence predicates. The raw regexes identify the actual field,
        # not a claim that formatted SNBT ordering is deterministic.
        counts = (60, 20) if rows == BEFORE else (64, 16)
        a, b = counts
        digest = bytearray(hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        uuid = ", ".join(map(str, struct.unpack(">4i", digest)))
        self.assertEqual(uuid, "-578668020, -1186318689, -1395204654, -2015160306")
        fields = (
            ("Items", f"[{{count:{a}}}, {{count:{b}}}]", "[{count:1}]"),
            ('"sophisticatedstorage:memorySlots"', '{"99":"minecraft:cobblestone"}', '{"0":"minecraft:cobblestone"}'),
            ('"sophisticatedstorage:noSortSlots"', "[I; 4]", "[I; 5]"),
            ("lockedSlots", '{"5":{id:"minecraft:cobblestone",count:1}}', '{"5":"minecraft:cobblestone"}'),
            ("locked", "1b", "0b"),
            ("sortBy", '"count"', '"name"'),
        )
        for offset, (field, yes, no) in enumerate(fields):
            command, regex = self.assertion(self.steps[index + offset])
            self.assertEqual(command, f"data get block {POS} {field}")
            prefix = "1025, 100, 1025 has the following block data: "
            self.matches(regex, prefix + yes, prefix + no, f"executed command /data get block {POS} {field}")
        command, regex = self.assertion(self.steps[index + 6])
        self.assertEqual(command, "data get entity tester UUID")
        self.matches(regex, f"tester has the following entity data: [I; {uuid}]",
                     "tester has the following entity data: [I; 0, 0, 0, 0]")
        command, regex = self.assertion(self.steps[index + 7])
        self.assertEqual(command, "data get entity tester Inventory")
        self.matches(regex, "tester has the following entity data: []",
                     'tester has the following entity data: [{id:"minecraft:diamond"}]')

    def wire(self, index, rows):
        slots = {slot: (item, count) for slot, item, count, _ in rows}
        for slot in range(14):
            item, count = slots.get(slot, ("air", 0))
            step = index + 2 * slot
            self.assertEqual(
                self.steps[step], f"bot expect inventory-within 8 slot {slot} minecraft:{item} {count}"
            )
            command, regex = self.assertion(self.steps[step + 1])
            self.assertIsNone(command)
            self.matches(regex, f"[bot] expect inventory ok slot {slot} {item} {count}",
                         f"[bot] expect inventory ok slot {slot} {item} {count + 1}",
                         f"[bot] expect inventory ok slot {slot + 20} {item} {count}")
        self.assertEqual(self.steps[index + 28], "bot expect inventory-within 8 cursor minecraft:air 0")
        command, regex = self.assertion(self.steps[index + 29])
        self.assertIsNone(command)
        self.matches(regex, "[bot] expect inventory ok cursor air 0", "[bot] expect inventory ok cursor diamond 1")

    def menu(self, index):
        self.assertEqual(self.steps[index], f"bot use {POS} north")
        checks = (
            ("menu 90", "menu 45"),
            ("slot 51 minecraft:clock 1", "slot 51 clock 0"),
            ("slot 52 minecraft:hopper 1", "slot 52 hopper 0"),
        )
        for offset, (good, bad) in enumerate(checks):
            self.assertEqual(self.steps[index + 1 + offset * 2], f"bot expect inventory-within 8 {good}")
            command, regex = self.assertion(self.steps[index + 2 + offset * 2])
            self.assertIsNone(command)
            self.matches(regex, "[bot] expect inventory ok " + good.replace("minecraft:", ""),
                         "[bot] expect inventory ok " + bad)

    def test_only_one_real_sort_from_existing_stock_and_exact_protected_slots(self):
        self.assertEqual(total(BEFORE), total(AFTER))
        self.assertEqual(total(BEFORE)["cobblestone", None], 82)
        self.assertEqual(total(BEFORE)["diamond", 7], 4)
        self.assertEqual(total(BEFORE)["diamond", 8], 3)
        self.assertEqual([row for row in BEFORE if row[0] in (6, 7)],
                         [row for row in AFTER if row[0] in (6, 7)])
        self.assertEqual(self.steps[0], r"mods target\mods\sophisticated-storage.mmc")
        self.assertEqual([s for s in self.steps if s.startswith("cmd setblock ")],
                         [f"cmd setblock {POS} {BLOCK}"])
        self.assertEqual([s for s in self.steps if s.startswith("cmd data merge ")],
                         [f"cmd data merge block {POS} {saved(BEFORE)}"])
        indexes = {name: next(i for i, step in enumerate(self.steps)
                              if step.endswith("run say SS5779" + name))
                   for name in ("Before", "After", "Cold")}
        before, after = indexes["Before"], indexes["After"]
        self.marker(before, BEFORE, "Before")
        self.raw(before + 1, BEFORE)
        self.menu(before + 9)
        self.wire(before + 16, BEFORE)
        self.assertEqual(self.steps[before + 46], "bot inventory-click 52 left")
        self.assertEqual(after, before + 47)
        self.assertEqual([s for s in self.steps if s.startswith("bot inventory-click ")],
                         ["bot inventory-click 52 left"])
        self.marker(after, AFTER, "After")
        self.raw(after + 1, AFTER)
        self.wire(after + 9, AFTER)

    def test_cold_no_reconstruction_raw_normal_stop_and_disk_failure_guards(self):
        lifecycle = [(i, s) for i, s in enumerate(self.steps) if s in ("start", "stop")]
        self.assertEqual([s for _, s in lifecycle], ["start", "stop", "start", "stop"])
        _, first_stop, cold, end = [i for i, _ in lifecycle]
        self.assertEqual([s for s in self.steps if s.startswith("botstart ")],
                         ["botstart tester"] * 2)
        self.assertEqual(self.steps.count("cmd save-all flush"), 1)
        self.assertEqual(self.steps[first_stop - 3:first_stop],
                         ["cmd save-all flush", r"await 30 \b(?-i:Saved the game)$", "bot quit"])
        self.assertEqual(cold, first_stop + 2)
        marker = next(i for i, s in enumerate(self.steps) if s.endswith("run say SS5779Cold"))
        self.marker(marker, AFTER, "Cold")
        self.raw(marker + 1, AFTER)
        self.menu(marker + 9)
        self.wire(marker + 16, AFTER)
        self.assertEqual(self.steps[end - 2:end], ["bot inventory-close", "bot quit"])
        self.assertFalse(any(s.startswith((
            "cmd setblock ", "cmd fill ", "cmd data merge ", "cmd data remove ",
            "cmd item replace ", "cmd give ", "cmd clear ", "bot inventory-click ",
        )) for s in self.steps[cold + 1:end]))
        for i in (first_stop, end):
            self.assertEqual(self.steps[i + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
            command, regex = self.assertion(self.steps[i + 1])
            self.assertIsNone(command)
            self.matches(regex, "[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=1")
        self.assertEqual(self.steps[end + 2], r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error")
        self.assertEqual(self.steps[end + 3], r"reject-log (?-i:Failed to save|Failed to join map save task:|Failed to join map save task during shutdown:|Failed flushing chunk data:|Failed flushing entity data:|Failed flushing due regions:|Failed syncing idle regions:|Failed writing Chunk to disk |Failed writing region file:)")
        self.assertEqual(len(self.steps), end + 4)
        self.assertEqual(fast_scenario._trailing_reject_start(self.steps), end + 2)
        _, regex = self.assertion(self.steps[end + 3])
        for error in (
            "Failed to save", "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:", "Failed flushing due regions:",
            "Failed syncing idle regions:", "Failed writing Chunk to disk ", "Failed writing region file:",
        ):
            self.assertIsNotNone(regex.search("ERROR " + error))
            self.assertIsNotNone(regex.search("ERROR " + error + " details"))
        self.assertIsNone(regex.search("[scenario] normal-stop exit-code=0"))
        for warning in ("Failed to flush packet for client 1: closed",
                        "Failed to flush packets for client 1: closed",
                        "Failed writing chunk to disk details"):
            self.assertIsNone(regex.search("WARN " + warning))


if __name__ == "__main__":
    unittest.main()
