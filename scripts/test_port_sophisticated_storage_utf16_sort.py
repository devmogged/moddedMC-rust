"""Static checks for the held native Storage Name/Mod comparator receipt."""

from collections import Counter
import hashlib
import struct
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


POS = "1025 100 1025"
BLOCK = "sophisticatedstorage:netherite_barrel[facing=north]"
STOCK = (
    ("minecraft:stick", 3, "ZZZ"),
    ("minecraft:diamond", 2, "a\ue000"),
    ("minecraft:gold_ingot", 2, "0"),
    ("minecraft:iron_ingot", 3, "a\U00010000"),
    ("minecraft:coal", 1, "a"),
    ("minecraft:stone", 4, "Z"),
    ("minecraft:granite", 1, "z"),
    ("sophisticatedstorage:storage_tool", 1, "0"),
    ("minecraft:copper_ingot", 2, "same"),
    ("minecraft:lapis_lazuli", 3, "same"),
    ("minecraft:emerald", 4, "0"),
)
PROTECTED = (0, 2, 10)
INITIAL = tuple(range(len(STOCK)))
NAME = (0, 7, 2, 4, 3, 1, 8, 9, 5, 6, 10)
MOD = (0, 5, 2, 4, 3, 1, 8, 9, 6, 7, 10)
LEGACY_NAME = (0, 7, 2, 4, 1, 3, 8, 9, 5, 6, 10)
LEGACY_MOD = (0, 5, 2, 4, 1, 3, 8, 9, 6, 7, 10)


def rows(order):
    return tuple((slot, *STOCK[source]) for slot, source in enumerate(order))


def saved(order, mode):
    items = ",".join(
        f'{{Slot:{slot}b,id:"{item}",count:{count},components:{{"minecraft:custom_name":"{name}"}}}}'
        for slot, item, count, name in rows(order)
    )
    return (
        f'{{Items:[{items}],sortBy:"{mode}",locked:1b,lockedSlots:{{"10":"minecraft:emerald"}},'
        '"sophisticatedstorage:noSortSlots":[I;0],'
        '"sophisticatedstorage:memorySlots":{"2":"minecraft:gold_ingot"}}'
    )


def raw_items(order):
    # Native d067 data.rs recursively prints sorted compound keys and list order.
    return "[" + ", ".join(
        f'{{Slot: {slot}b, components: {{minecraft:custom_name: "{name}"}}, count: {count}, id: "{item}"}}'
        for slot, item, count, name in rows(order)
    ) + "]"


def query(order, mode, label):
    return (
        f"execute if loaded {POS} if block {POS} {BLOCK} if data block {POS} {saved(order, mode)} "
        f"if data block {POS} Items[10] unless data block {POS} Items[11] "
        f"unless data block {POS} UpgradeItems[0] unless data entity tester Inventory[0] "
        f"run say SS5777{label}"
    )


def sort_reference(order, mode, encoding):
    def key(source):
        item, _, name = STOCK[source]
        if mode == "name":
            return name.lower().encode(encoding)
        return item.split(":", 1)[0], name.encode(encoding)

    available = [slot for slot in INITIAL if slot not in PROTECTED]
    sorted_stock = sorted((order[slot] for slot in available), key=key)
    result = list(order)
    for slot, source in zip(available, sorted_stock):
        result[slot] = source
    return tuple(result)


class StorageUtf16SortReceipt(unittest.TestCase):
    def setUp(self):
        path = fast_scenario.ROOT / "tests/scenarios/sophisticated-storage-utf16-sort.txt"
        self.steps, _ = fast_scenario.read_strict_scenario(path)

    def assertion(self, index):
        verb, arg = self.steps[index].split(None, 1)
        _, _, command, _, compiled = fast_scenario.parse_assertion(verb, arg)
        self.assertEqual(len(compiled), 1)
        return command, compiled[0]

    def matches(self, regex, positive, *negative):
        self.assertIsNotNone(regex.search(positive), positive)
        for value in negative:
            self.assertIsNone(regex.search(value), value)

    def index(self, label):
        matches = [i for i, step in enumerate(self.steps) if step.endswith("run say SS5777" + label)]
        self.assertEqual(len(matches), 1)
        return matches[0]

    def marker(self, index, order, mode, label):
        command, regex = self.assertion(index)
        self.assertEqual(command, query(order, mode, label))
        name = "SS5777" + label
        self.matches(regex, f"[Server] {name}", f"[Server] x{name}",
                     f"[Server] {name.lower()}", f"[Server] {name} extra")

    def raw(self, index, order, mode):
        data = raw_items(order)
        wrong_order = LEGACY_NAME if order == NAME else LEGACY_MOD if order == MOD else NAME
        fields = (
            ("Items", data, raw_items(wrong_order), data.replace("a\U00010000", "a\ue000"),
             data.replace("ZZZ", "zzz"), data.replace("Slot: 0b", "Slot: 0"),
             data.replace("count: 3", "count: 4", 1)),
            ('"sophisticatedstorage:memorySlots"', '{2: "minecraft:gold_ingot"}',
             '{2: "minecraft:diamond"}'),
            ('"sophisticatedstorage:noSortSlots"', "[I; 0]", "[I; 1]"),
            ("lockedSlots", '{10: "minecraft:emerald"}', '{10: "minecraft:diamond"}'),
            ("locked", "1b", "0b"),
            ("sortBy", f'"{mode}"', '"count"', f'"{mode.upper()}"'),
        )
        prefix = "1025, 100, 1025 has the following block data: "
        for offset, (field, positive, *negative) in enumerate(fields):
            command, regex = self.assertion(index + offset)
            self.assertEqual(command, f"data get block {POS} {field}")
            self.matches(regex, prefix + positive, *(prefix + n for n in negative),
                         f"executed command /data get block {POS} {field}")
        digest = bytearray(hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        uuid = ", ".join(map(str, struct.unpack(">4i", digest)))
        self.assertEqual(uuid, "-578668020, -1186318689, -1395204654, -2015160306")
        command, regex = self.assertion(index + 6)
        self.assertEqual(command, "data get entity tester UUID")
        self.matches(regex, f"tester has the following entity data: [I; {uuid}]",
                     "tester has the following entity data: [I; 0, 0, 0, 0]")
        command, regex = self.assertion(index + 7)
        self.assertEqual(command, "data get entity tester Inventory")
        self.matches(regex, "tester has the following entity data: []",
                     'tester has the following entity data: [{id:"minecraft:diamond"}]')

    def expect(self, index, request, response, *negative):
        self.assertEqual(self.steps[index], f"bot expect inventory-within 8 {request}")
        command, regex = self.assertion(index + 1)
        self.assertIsNone(command)
        self.matches(regex, "[bot] expect inventory ok " + response,
                     *("[bot] expect inventory ok " + bad for bad in negative))

    def wire(self, index, order):
        for slot, item, count, _ in rows(order):
            logical = item.removeprefix("minecraft:")
            self.expect(index + 2 * slot, f"slot {slot} {item} {count}",
                        f"slot {slot} {logical} {count}", f"slot {slot} {logical} {count + 1}",
                        f"slot {slot + 20} {logical} {count}")
        self.expect(index + 22, "slot 11 minecraft:air 0", "slot 11 air 0", "slot 11 diamond 1")
        self.expect(index + 24, "cursor minecraft:air 0", "cursor air 0", "cursor diamond 1")

    def mode_icon(self, index, mode):
        icon = {"name": "name_tag", "mod": "book"}[mode]
        self.expect(index, f"slot 51 minecraft:{icon} 1", f"slot 51 {icon} 1", "slot 51 clock 1")

    def menu(self, index, mode):
        self.assertEqual(self.steps[index], f"bot use {POS} north")
        self.expect(index + 1, "menu 90", "menu 90", "menu 45")
        self.mode_icon(index + 3, mode)
        self.expect(index + 5, "slot 52 minecraft:hopper 1", "slot 52 hopper 1", "slot 52 hopper 0")

    def test_reference_and_exact_saved_stock(self):
        self.assertEqual(sort_reference(INITIAL, "name", "utf-16-be"), NAME)
        self.assertEqual(sort_reference(NAME, "mod", "utf-16-be"), MOD)
        self.assertEqual(sort_reference(INITIAL, "name", "utf-8"), LEGACY_NAME)
        self.assertEqual(sort_reference(LEGACY_NAME, "mod", "utf-8"), LEGACY_MOD)
        for order in (NAME, MOD):
            self.assertEqual(Counter(STOCK[source] for source in order), Counter(STOCK))
            self.assertEqual(tuple(order[slot] for slot in PROTECTED), PROTECTED)
            self.assertLess(order.index(8), order.index(9))
        self.assertEqual(self.steps[0], r"mods target\mods\sophisticated-storage.mmc")
        self.assertEqual([s for s in self.steps if s.startswith("cmd setblock ")],
                         [f"cmd setblock {POS} {BLOCK}"])
        self.assertEqual([s for s in self.steps if s.startswith("cmd data merge ")],
                         [f"cmd data merge block {POS} {saved(INITIAL, 'name')}"])

    def test_both_sort_actions_and_mode_switch_keep_exact_typed_raw_and_wire_stock(self):
        before, name, switched, mod = map(self.index, ("Before", "Name", "Switched", "Mod"))
        for index, order, mode, label in (
            (before, INITIAL, "name", "Before"), (name, NAME, "name", "Name"),
            (switched, NAME, "mod", "Switched"), (mod, MOD, "mod", "Mod"),
        ):
            self.marker(index, order, mode, label)
            self.raw(index + 1, order, mode)
        self.menu(before + 9, "name")
        self.wire(before + 16, INITIAL)
        self.wire(name + 9, NAME)
        self.mode_icon(switched + 9, "mod")
        self.wire(switched + 11, NAME)
        self.wire(mod + 9, MOD)
        self.assertEqual(name, before + 43)
        self.assertEqual(switched, name + 36)
        self.assertEqual(mod, switched + 38)
        self.assertEqual([self.steps[i - 1] for i in (name, switched, mod)],
                         ["bot inventory-click 52 left", "bot inventory-click 51 left",
                          "bot inventory-click 52 left"])
        self.assertEqual([s for s in self.steps if s.startswith("bot inventory-click ")],
                         ["bot inventory-click 52 left", "bot inventory-click 51 left",
                          "bot inventory-click 52 left"])

    def test_cold_without_reconstruction_and_terminal_guards(self):
        lifecycle = [(i, s) for i, s in enumerate(self.steps) if s in ("start", "stop")]
        self.assertEqual([s for _, s in lifecycle], ["start", "stop", "start", "stop"])
        _, first_stop, cold, end = [i for i, _ in lifecycle]
        self.assertEqual([s for s in self.steps if s.startswith("botstart ")],
                         ["botstart tester"] * 2)
        self.assertEqual(self.steps.count("cmd save-all flush"), 1)
        self.assertEqual(self.steps[first_stop - 3:first_stop],
                         ["cmd save-all flush", r"await 30 \b(?-i:Saved the game)$", "bot quit"])
        self.assertEqual(cold, first_stop + 2)
        index = self.index("Cold")
        self.marker(index, MOD, "mod", "Cold")
        self.raw(index + 1, MOD, "mod")
        self.menu(index + 9, "mod")
        self.wire(index + 16, MOD)
        self.assertGreater(index, cold)
        self.assertEqual(self.steps[end - 2:end], ["bot inventory-close", "bot quit"])
        self.assertEqual(end, index + 44)
        self.assertFalse(any(s.startswith((
            "cmd setblock ", "cmd fill ", "cmd data merge ", "cmd data remove ",
            "cmd item replace ", "cmd give ", "cmd clear ", "bot inventory-click ",
        )) for s in self.steps[cold + 1:end]))
        for i in (first_stop, end):
            self.assertEqual(self.steps[i + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
            command, regex = self.assertion(i + 1)
            self.assertIsNone(command)
            self.matches(regex, "[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=1")
        self.assertEqual(self.steps[end + 2], r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error")
        self.assertEqual(self.steps[end + 3], r"reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task(?::| during shutdown:))")
        self.assertEqual(len(self.steps), end + 4)
        self.assertEqual(fast_scenario._trailing_reject_start(self.steps), end + 2)
        _, regex = self.assertion(end + 3)
        for error in (
            "Failed to save maps: denied",
            "Failed flushing chunk data: denied",
            "Failed flushing entity data: denied",
            "Failed flushing due regions: denied",
            "Failed syncing idle regions: denied",
            "Failed writing Chunk to disk denied",
            "Failed writing region file: denied",
            "Failed to join map save task: denied",
            "Failed to join map save task during shutdown: denied",
        ):
            self.assertIsNotNone(regex.search("WARN " + error + " details"))
        for unrelated in (
            "[scenario] normal-stop exit-code=0",
            "Failed to flush client packet queue",
            "Failed flushing network data",
            "failed writing Chunk to disk",
            "Failed to join map save tasking",
        ):
            self.assertIsNone(regex.search(unrelated))


if __name__ == "__main__":
    unittest.main()
