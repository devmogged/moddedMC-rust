"""Static authored-scope checks for the opt-in Postbox exterior receipt."""
import json
from pathlib import Path
import unittest

SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/create-postbox-exterior/scene.txt"
CAMERA = 'client camera {"pos":[0.5,150,3.5],"yaw":180,"pitch":25}'
PACKAGE = "{Slot:0,id:\"create:cardboard_package_12x12\",count:1,components:{\"minecraft:custom_data\":{\"create:package\":{package_address:\"Depot\",package_contents:[{slot:0,item:{id:\"minecraft:diamond\",count:17}}]}}}}"
COLD_BEGIN = "restart"
FLAG = "create:moddedmc/parts/logistics/postbox_flag"
BODY = "create:moddedmc/display/red_postbox/"
NESTED = "Inventory.Items[0].components.\"minecraft:custom_data\".\"create:package\".package_contents"
PHASES = ("warm_closed_before", "warm_open", "warm_closed_after",
          "cold_closed_before", "cold_open", "cold_closed_after")
PREDICATE = (
    'if data block 0 150 0 {Inventory:{Size:18},AddressFilter:"Depot"} '
    + 'if data block 0 150 0 Inventory.Items[' + PACKAGE + '] '
    + 'unless data block 0 150 0 Inventory.Items[1] '
    + 'unless data block 0 150 0 ' + NESTED + '[1] '
    + 'unless data entity TestClient Inventory[0] unless data entity Peer Inventory[0]'
)


class PostboxExteriorFixtureTests(unittest.TestCase):
    def setUp(self):
        self.lines = [
            line for line in SCENE.read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")
        ]

    def test_same_camera_exterior_and_exact_warm_cold_controls(self):
        self.assertEqual([line for line in self.lines if line.startswith("client camera ")],
                         [CAMERA, CAMERA])
        self.assertFalse(any(line.startswith(("client look_at ", "client move ", "client use ",
                                               "client slot_click ", "client slot_drag "))
                             for line in self.lines))
        shots = [(i, json.loads(line.removeprefix("client screenshot ")))
                 for i, line in enumerate(self.lines) if line.startswith("client screenshot ")]
        self.assertEqual([shot for _, shot in shots],
                         [{"name": "postbox_" + phase, "hide_hud": True} for phase in PHASES])
        restart = self.lines.index(COLD_BEGIN)
        self.assertTrue(all(i < restart for i, _ in shots[:3]))
        self.assertTrue(all(i > restart for i, _ in shots[3:]))
        self.assertEqual(self.lines.count("bot join Peer"), 2)
        self.assertEqual(self.lines.count("cmd tp Peer 2.5 150 0.5 90 30"), 2)
        self.assertEqual(self.lines.count("bot Peer await-teleport"), 2)
        self.assertEqual(self.lines.count("bot Peer hotbar 0"), 2)
        for half in (self.lines[:restart], self.lines[restart:]):
            self.assertEqual([line for line in half if line.startswith("bot Peer use ")],
                             ["bot Peer use 0 150 0 east main"])
            self.assertEqual(half.count("bot Peer expect inventory-within 5 menu 54"), 1)
            self.assertEqual(half.count("bot Peer inventory-close"), 1)
            use = half.index("bot Peer use 0 150 0 east main")
            menu = half.index("bot Peer expect inventory-within 5 menu 54")
            close = half.index("bot Peer inventory-close")
            capture = [i for i, line in enumerate(half) if line.startswith("client screenshot ")]
            self.assertLess(capture[0], use)
            self.assertLess(use, menu)
            self.assertLess(menu, capture[1])
            self.assertLess(capture[1], close)
            self.assertLess(close, capture[2])

        for (shot_index, _), phase in zip(shots, PHASES):
            with self.subTest(phase=phase):
                open_state = phase.endswith("_open")
                tag = "PB_VIS_" + phase.upper()
                match = (
                    "cmd execute if block 0 150 0 create:red_postbox[facing=north,open="
                    + str(open_state).lower() + ",waterlogged=false] " + PREDICATE + " run say " + tag
                )
                self.assertEqual(self.lines.count(match), 1)
                witness = self.lines.index(match)
                self.assertEqual(self.lines[witness - 1:witness + 2],
                                 ["completed-clock", match, r"expect \b" + tag + "$"])
                self.assertEqual(self.lines[witness + 2:witness + 8], [
                    "cmd data get block 0 150 0 Inventory.Items",
                    "expect following block data:",
                    "cmd data get block 0 150 0 Inventory.Items[0].count",
                    "expect following block data: 1$",
                    "cmd data get block 0 150 0 " + NESTED + "[0].item.count",
                    "expect following block data: 17$",
                ])
                displays = [json.loads(line.removeprefix("client assert_item_displays "))
                            for line in self.lines[witness:shot_index]
                            if line.startswith("client assert_item_displays ")]
                self.assertEqual(displays, [
                    {"pos": [0, 150, 0], "model": BODY + ("2" if open_state else "0"),
                     "count": 1, "min_sky_light": 14},
                    {"pos": [0, 150, 0], "model": BODY + ("0" if open_state else "2"), "count": 0},
                    {"pos": [0, 150, 0], "model": FLAG, "count": 1,
                     "min_sky_light": 14, "display_radius": 1},
                ])
                raw_body = [line for line in self.lines[witness:shot_index]
                            if line.startswith("cmd execute ") and "red_postbox/" in line]
                active = BODY + ("2" if open_state else "0")
                other = BODY + ("0" if open_state else "2")
                self.assertEqual(len(raw_body), 2)
                self.assertIn('if entity @e[type=minecraft:item_display,x=0.5,y=150.5,z=0.5,distance=..1,', raw_body[0])
                self.assertIn('"minecraft:item_model":"' + active + '"', raw_body[0])
                self.assertIn('"moddedmc:display_light_exterior":1b', raw_body[0])
                self.assertIn('unless entity @e[type=minecraft:item_display,x=0.5,y=150.5,z=0.5,distance=..1,', raw_body[1])
                self.assertIn('"minecraft:item_model":"' + other + '"', raw_body[1])
                self.assertEqual([self.lines[self.lines.index(line, witness) + 1] for line in raw_body],
                                 [r"expect ^Test passed\. Count: 1$", "expect ^Test passed$"])
                self.assertIn("x=0.5,y=151,z=0.25,distance=..0.05",
                              self.lines[shot_index - 4])
                self.assertIn('"moddedmc:display_light_exterior":1b', self.lines[shot_index - 4])
                self.assertEqual(self.lines[shot_index - 2:shot_index],
                                 ["client read_screen", 'client assert_result {"pointer":"/class","equals":null}'])
                self.assertEqual(self.lines[shot_index + 1:shot_index + 4], [
                    'client assert_result {"pointer":"/hide_hud","equals":true}',
                    'client assert_result {"pointer":"/camera/camera_is_player","equals":true}',
                    'client assert_result {"pointer":"/camera/target/block_pos","equals":[0,150,0]}',
                ])

    def test_single_authored_preimage_and_terminal_receipts(self):
        expected = "cmd data merge block 0 150 0 {Inventory:{Size:18,Items:[" + PACKAGE + ']},AddressFilter:"Depot"}'
        self.assertEqual([line for line in self.lines if line.startswith("cmd data merge ")], [expected])
        self.assertEqual([line for line in self.lines if line.startswith("cmd setblock ")], [
            "cmd setblock 0 150 0 create:red_postbox[facing=north,open=false,waterlogged=false]"
        ])
        self.assertEqual(self.lines.count("cmd clear TestClient"), 1)
        self.assertEqual(self.lines.count("cmd clear Peer"), 1)
        self.assertFalse(any("inventory-click" in line or "cmd item replace " in line
                             for line in self.lines))
        restart = self.lines.index(COLD_BEGIN)
        self.assertFalse(any(line.startswith(("cmd fill ", "cmd setblock ", "cmd data merge ", "cmd clear "))
                             for line in self.lines[restart:]))
        self.assertEqual(self.lines[restart - 3:restart + 1],
                         ["cmd save-all flush", "expect Saved the game", "client disconnect", "restart"])
        self.assertEqual(self.lines[-7:], [
            "cmd save-all flush", "expect Saved the game", "client assert_no_render_errors",
            "client disconnect",
            r"reject-log (?i)panicked|trapped|failed to register|carrier slots exhausted|\[bot\] error",
            "reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)",
            "stop",
        ])
        self.assertEqual(self.lines.count("start"), 1)
        self.assertEqual(self.lines.count("restart"), 1)
        self.assertEqual(self.lines.count("stop"), 1)
        self.assertEqual(self.lines.count("client disconnect"), 2)
        self.assertEqual(self.lines.count("cmd save-all flush"), 2)


if __name__ == "__main__":
    unittest.main()
