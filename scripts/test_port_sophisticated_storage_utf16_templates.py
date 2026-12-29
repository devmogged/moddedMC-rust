"""Static authored scene checks for held Storage named-template page ordering."""

import hashlib
import json
from pathlib import Path
import re
import struct
import unittest


ROOT = Path(__file__).resolve().parents[1] / "tests/fixtures/sophisticated-storage-utf16-templates"
POS = "0 149 0"
BLOCK = "sophisticatedstorage:chest[facing=north,type=single,waterlogged=false]"
CLASS = "dev.moddedmc.companion.NativeInventoryScreen"
ASCII = tuple(f"A{i:02d}" for i in range(17))
SUPP = "a\U00010000"
BMP = "a\ue000"
CARGO = (
    '{Items:[{Slot:4b,id:"minecraft:diamond",count:5,components:{"minecraft:custom_data":{TemplateCargo:578501}}},'
    '{Slot:8b,id:"minecraft:gold_ingot",count:7,components:{"minecraft:custom_data":{TemplateCargo:578502}}}]}'
)
RAW = (
    '[{Slot: 4b, components: {minecraft:custom_data: {TemplateCargo: 578501}}, count: 5, id: "minecraft:diamond"}, '
    '{Slot: 8b, components: {minecraft:custom_data: {TemplateCargo: 578502}}, count: 7, id: "minecraft:gold_ingot"}]'
)


def offline_ints(name):
    digest = bytearray(hashlib.md5(("OfflinePlayer:" + name).encode("ascii"), usedforsecurity=False).digest())
    digest[6] = (digest[6] & 0x0f) | 0x30
    digest[8] = (digest[8] & 0x3f) | 0x80
    return struct.unpack(">4i", digest)


def name_slot(slot, name, item="book"):
    return {
        f"/slots/{slot}/item": "minecraft:" + item,
        f"/slots/{slot}/count": 1,
        f"/slots/{slot}/properties/name": name,
    }


def read_group(lines, i):
    line = lines[i]
    assert line == "client read_screen" or line.startswith("client read_screen ")
    params = json.loads(line.removeprefix("client read_screen ")) if line != "client read_screen" else {}
    result = {}
    for after in lines[i + 1:]:
        if not after.startswith("client assert_result "):
            break
        item = json.loads(after.removeprefix("client assert_result "))
        assert set(item) == {"pointer", "equals"} and item["pointer"] not in result
        result[item["pointer"]] = item["equals"]
    return params, result


def marker(label):
    return "SS5785_" + label


class NamedTemplateUtf16Receipt(unittest.TestCase):
    def setUp(self):
        self.lines = [line for line in (ROOT / "scene.txt").read_text(encoding="utf-8").splitlines()
                      if line and not line.startswith("#")]

    def check_regex(self, line, value, *wrong):
        self.assertTrue(line.startswith("expect "))
        regex = re.compile(line.removeprefix("expect "), re.IGNORECASE)
        self.assertIsNotNone(regex.search(value), value)
        for item in wrong:
            self.assertIsNone(regex.search(item), item)

    def test_reference_order_and_actual_focus_save_receipts(self):
        names = (*ASCII, BMP, SUPP)
        self.assertEqual(sorted(names, key=lambda n: n.encode("utf-16-be")), [*ASCII, SUPP, BMP])
        self.assertEqual(sorted(names, key=lambda n: n.encode("utf-8")), [*ASCII, BMP, SUPP])
        inputs = [(i, json.loads(line.removeprefix("client type_text ")))
                  for i, line in enumerate(self.lines) if line.startswith("client type_text ")]
        self.assertEqual([item for _, item in inputs],
                         [{"text": n} for n in (*reversed(ASCII), BMP, SUPP)])
        self.assertEqual(len(inputs), 19)
        for i, item in inputs:
            name = item["text"]
            self.assertEqual(self.lines[i - 1], 'client screen_click {"dx":-45,"dy":-90}')
            self.assertEqual(read_group(self.lines, i + 1), (
                {"expected_class": CLASS, "include_focused_edit": True},
                {"/focused_edit": name},
            ))
            self.assertEqual(self.lines[i + 3], 'client-step 12 screen_click {"dx":58,"dy":-90}')
            self.assertEqual(read_group(self.lines, i + 4), (
                {"expected_class": CLASS, "include_item_properties": True},
                {"/title": "Personal storage templates", "/cursor/count": 0,
                 **name_slot(27 if name in ASCII else 44, name)},
            ))
        self.assertEqual(self.lines.count('client screen_click {"dx":-45,"dy":-90}'), 19)
        self.assertEqual(self.lines.count('client-step 12 screen_click {"dx":58,"dy":-90}'), 19)
        first = inputs[0][0]
        self.assertLess(self.lines.index('client-step 12 slot_click {"slot":18,"button":0}'), first)

    def test_page_boundary_choice_preview_and_actual_control_order(self):
        clicks = [json.loads(line.split("slot_click ", 1)[1]) for line in self.lines
                  if line.startswith("client-step 12 slot_click ")]
        self.assertEqual([c["slot"] for c in clicks], [
            33, 47, 18, 45, 48, 2, 47, 45, 48, 2, 1, 47,
            44, 45, 47, 27, 45, 46, 33, 47, 44, 45, 47, 27, 45, 46,
        ])
        for c in clicks:
            self.assertEqual(c, {"slot": c["slot"], "button": 0,
                                 **({"mode": "quick_move"} if c["slot"] == 33 else {})})
        numbered = name_slot(9, "Preview template 1", "enchanted_book")
        base = {"/title": "Personal storage templates", "/cursor/count": 0, **numbered}
        page1 = {**base, **name_slot(44, SUPP), **name_slot(47, "Next templates", "arrow")}
        full = {**page1, **{key: value for i, name in enumerate(ASCII)
                           for key, value in name_slot(27 + i, name).items()}}
        page2 = {**base, **name_slot(27, BMP), **name_slot(46, "Previous templates", "arrow")}
        # The last page may also show globally available pack rows; only the first
        # personal named row and unchanged numbered entry are required here.
        observed = []
        preview = []
        for i, line in enumerate(self.lines):
            if not line.startswith("client read_screen"):
                continue
            params, values = read_group(self.lines, i)
            if values.get("/slots/9/properties/name") == "Preview template 1":
                self.assertEqual(params, {"expected_class": CLASS, "include_item_properties": True})
                if values == base:
                    observed.append("numbered")
                elif values == full:
                    observed.append("first")
                elif values == page2:
                    observed.append("second")
                elif values == page1:
                    observed.append("return")
                else:
                    self.fail(values)
            if values.get("/title", "").startswith("Preview: "):
                self.assertEqual(params, {"include_item_properties": True})
                preview.append(values)
        self.assertEqual(observed, ["numbered", "first", "second", "return", "first", "second", "return"])
        self.assertEqual(preview, [
            {"/title": "Preview: " + name,
             "/slots/1/item": "minecraft:" + ("lime" if slot == 1 else "gray") + "_stained_glass_pane",
             "/slots/2/item": "minecraft:" + ("lime" if slot == 2 else "gray") + "_stained_glass_pane",
             "/cursor/count": 0}
            for name, slot in [(SUPP, 1), (BMP, 2)] * 2
        ])

    def test_actual_stock_settings_actor_and_cold_raw_fences(self):
        uuid = offline_ints("TestClient")
        peer = offline_ints("Peer")
        self.assertEqual(uuid, (-1461471029, -141479830, -1916076228, -1353281887))
        self.assertEqual(peer, (406851736, 600651051, -2091509056, 97984217))
        int_array = ",".join(map(str, uuid))
        for stage, slot in (("PRE", None), ("BMP", 2), ("SUPP", 1), ("WARM", 1),
                            ("COLD_PRE", 1), ("COLD_POST", 1)):
            name = marker(stage)
            indexes = [i for i, line in enumerate(self.lines) if line.endswith("run say " + name)]
            self.assertEqual(len(indexes), 1)
            i = indexes[0]
            self.assertEqual(self.lines[i - 1], "completed-clock")
            query = (
                f"cmd execute if entity @a[name=TestClient,gamemode=survival] if data entity TestClient "
                f"{{UUID:[I;{int_array}]}} unless data entity TestClient Inventory[0] "
                f"if loaded {POS} if block {POS} {BLOCK} if data block {POS} {CARGO} "
                f"if data block {POS} Items[1] unless data block {POS} Items[2]"
            )
            if slot is not None:
                query += f' if data block {POS} {{"sophisticatedstorage:noSortSlots":[I;{slot}]}}'
            self.assertEqual(self.lines[i], query + " run say " + name)
            self.check_regex(self.lines[i + 1], "[Server] " + name,
                             "[Server] x" + name, "[Server] " + name.lower())
            self.assertEqual(self.lines[i + 2], "cmd data get block " + POS + " Items")
            self.check_regex(self.lines[i + 3], "0, 149, 0 has the following block data: " + RAW,
                             "following block data: " + RAW.replace("578501", "578503"),
                             "following block data: " + RAW.replace("count: 7", "count: 6"))
            if slot is not None:
                self.assertEqual(self.lines[i + 4], f'cmd data get block {POS} "sophisticatedstorage:noSortSlots"')
                self.check_regex(self.lines[i + 5], f"following block data: [I; {slot}]",
                                 "following block data: [I; 0]")
                i += 2
            self.assertEqual(self.lines[i + 4], "cmd data get entity TestClient UUID")
            self.check_regex(self.lines[i + 5], "following entity data: [I; " + ", ".join(map(str, uuid)) + "]",
                             "following entity data: [I; " + ", ".join(map(str, peer)) + "]")
            self.assertEqual(self.lines[i + 6], "cmd data get entity TestClient Inventory")
            self.check_regex(self.lines[i + 7], "following entity data: []",
                             'following entity data: [{id:"minecraft:diamond"}]')
        peer_marker = next(i for i, line in enumerate(self.lines) if line.endswith("run say SS5785_PEER"))
        self.assertEqual(self.lines[peer_marker - 1], "completed-clock")
        self.assertEqual(self.lines[peer_marker], (
            "cmd execute if entity @a[name=Peer,gamemode=survival] if data entity Peer "
            "{UUID:[I;" + ",".join(map(str, peer)) + "]} unless data entity Peer Inventory[0] run say SS5785_PEER"
        ))
        self.check_regex(self.lines[peer_marker + 1], "[Server] SS5785_PEER", "[Server] xSS5785_PEER")
        self.assertEqual(self.lines[peer_marker + 2], "cmd data get entity Peer UUID")
        self.check_regex(self.lines[peer_marker + 3], "following entity data: [I; " + ", ".join(map(str, peer)) + "]",
                         "following entity data: [I; " + ", ".join(map(str, uuid)) + "]")
        self.assertEqual([s for s in self.lines if s.startswith("cmd data merge ")],
                         [f"cmd data merge block {POS} {CARGO}"])
        self.assertEqual([s for s in self.lines if s.startswith("cmd setblock ")],
                         [f"cmd setblock {POS} {BLOCK}"])
        restart = self.lines.index("restart")
        self.assertEqual(self.lines[restart - 1:restart + 2],
                         ["client disconnect", "restart", "client reconnect"])
        self.assertEqual([s for s in self.lines if s in ("start", "restart", "stop")],
                         ["start", "restart", "stop"])
        self.assertFalse(any(s.startswith(("cmd setblock ", "cmd fill ", "cmd data merge ",
                                           "cmd data remove ", "cmd clear ", "cmd item replace ",
                                           "cmd give ", "client type_text ", "client screen_click ",
                                           "client-step 12 screen_click ")) for s in self.lines[restart:]))
        self.assertEqual([s for s in self.lines if s.startswith("bot Peer expect slot ")], [
            "bot Peer expect slot 33 minecraft:redstone 1", "bot Peer expect slot 47 minecraft:bookshelf 1",
            "bot Peer expect slot 18 minecraft:writable_book 1", "bot Peer expect slot 9 minecraft:air 0",
            "bot Peer expect slot 27 minecraft:air 0",
        ])
        self.assertEqual([s for s in self.lines if s.startswith("bot Peer inventory-click ")],
                         ["bot Peer inventory-click 33 shift-left", "bot Peer inventory-click 47 left"])
        self.assertEqual(self.lines[-5:], [
            "client assert_no_render_errors", "client disconnect",
            r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error",
            "reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task(?::| during shutdown:))",
            "stop",
        ])
        storage = re.compile(self.lines[-2].removeprefix("reject-log "))
        for message in (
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
            self.assertIsNotNone(storage.search("WARN " + message))
        for message in (
            "Failed to flush client packet queue",
            "Failed flushing network data",
            "failed writing Chunk to disk",
            "Failed to join map save tasking",
        ):
            self.assertIsNone(storage.search("WARN " + message))


if __name__ == "__main__":
    unittest.main()
