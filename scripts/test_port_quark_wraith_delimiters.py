"""Synthetic controls for the separate, opt-in Wraith parser scenario."""
import json
from pathlib import Path
import runpy
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIX = ROOT / "tests/fixtures/quark-wraith-delimiters"
CHECK = runpy.run_path(str(FIX / "verify.py"))
SCENE = ROOT / "tests/scenarios/quark-wraith-delimiters.txt"
SHA = "a" * 64
UUID = "[I; 1, -2, 3, -4]"
FIELDS = [
    ("IdleSound", "minecraft:entity.sheep.ambient"),
    ("HurtSound", "minecraft:entity.pig.hurt"),
    ("DeathSound", "minecraft:entity.cow.death"),
]


def nbt_string(value):
    data = value.encode("ascii")
    return len(data).to_bytes(2, "big") + data


def voice(fields=FIELDS, extra=b""):
    raw = b"\x0a\x00\x00" + b"".join(
        b"\x08" + nbt_string(k) + nbt_string(v) for k, v in fields
    ) + b"\x00" + extra
    return "[B; " + ", ".join(f"{n if n < 128 else n - 256}b" for n in raw) + "]"


def receipt():
    lines = []
    for boot in (1, 2):
        lines.extend([
            f"[mods] SHA256 {SHA} quark.mmc",
            f"[scenario] packaged-assets-only=1 boot={boot}",
            "15:08:40  INFO moddedmc: registered content block quark:trapped_oak_chest (24 states)",
            f"Wraith has the following entity data: {UUID}",
            f"Wraith has the following entity data: {voice()}",
        ])
        if boot == 1:
            lines.extend(["Wraith has the following entity data: 20f", "[Server] WW_MAGIC",
                          "[bot] sound: entity.pig.hurt", "Wraith has the following entity data: 19.5f",
                          "[Server] WW_DIRECT", "[bot] sound: entity.pig.hurt",
                          "Wraith has the following entity data: 19f"])
        else:
            lines.extend(["[Server] WW_LETHAL", "[bot] sound: entity.cow.death", "[Server] WW_GONE"])
        lines.append("[scenario] normal-stop exit-code=0")
    return "\n".join(lines)


class WraithDelimiterReceipt(unittest.TestCase):
    def test_only_one_row_qualifies_per_parser(self):
        rows = json.loads((FIX / "config.json").read_text())["wraithSounds"]
        self.assertEqual(len(rows), 2)
        self.assertEqual([r for r in rows if len(r.split("|")) == 3], [rows[1]])
        self.assertEqual([r for r in rows if len(r.rstrip("|").split("|")) == 3], [rows[0]])
        self.assertEqual(["minecraft:" + s for s in rows[0].rstrip("|").split("|")],
                         [val for _, val in FIELDS])
        self.assertEqual(rows[1].split("|"), ["entity.cow.ambient", "entity.cow.hurt", ""])

    def test_exact_named_nbt_strings_only(self):
        self.assertEqual(CHECK["saved_voice"](voice(list(reversed(FIELDS)))), dict(FIELDS))
        for bad in (voice(FIELDS[1:]), voice(FIELDS + FIELDS[:1]), voice(extra=b"\x00"),
                    voice(FIELDS[:2] + [("DeathSound", "")]), "[B; 256b]", "[B; 10b]"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                CHECK["saved_voice"](bad)

    def test_receipt_refuses_missing_typed_observations_and_any_failed_boot(self):
        raw = receipt()
        self.assertEqual(CHECK["verify"](raw), SHA)
        # The current host logs unsigned chat plus the canonical plain echo for one /say.
        paired = "\n".join("15:08:40  INFO [Not Secure] " + line + "\n15:08:40  INFO " + line
                            if line.startswith("[Server] WW_") else line for line in raw.splitlines())
        self.assertEqual(CHECK["verify"](paired), SHA)
        with self.assertRaises(ValueError):
            CHECK["verify"](paired.replace("15:08:40  INFO [Server] WW_MAGIC",
                                          "15:08:40  INFO [Not Secure] [Server] WW_MAGIC", 1))
        mutations = [
            raw.replace(UUID, "[I; 1, 2, 3, 4]", 1),
            raw.replace("Wraith has the following entity data: [B;", "Other has the following entity data: [B;", 1),
            raw.replace("[bot] sound: entity.pig.hurt", "[bot] sound: entity.cow.hurt", 1),
            raw.replace("[bot] sound: entity.cow.death", "[bot] sound: entity.pig.death"),
            raw.replace("[bot] sound: entity.pig.hurt", "[bot] sound: entity.cow.hurt\n[bot] sound: entity.pig.hurt", 1),
            raw.replace("[bot] sound: entity.cow.death", "[bot] sound: entity.pig.death\n[bot] sound: entity.cow.death"),
            raw.replace("[scenario] packaged-assets-only=1 boot=1", f"[mods] SHA256 {SHA} other.mmc\n[scenario] packaged-assets-only=1 boot=1"),
            raw.replace("19.5f", "20f"),
            raw.replace("19f", "19.5f"),
            raw.replace("Wraith has the following entity data: 19f", "Other has the following entity data: 19f"),
            raw.replace("[Server] WW_MAGIC", "[bot] sound: entity.pig.hurt\n[Server] WW_MAGIC"),
            raw.replace("[Server] WW_GONE", ""),
            raw.replace("[Server] WW_MAGIC", "[Server] WW_MAGIC\n[Server] WW_MAGIC"),
            raw.replace("boot=2", "boot=3"),
            raw.replace("[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=1", 1),
            raw.replace(SHA, "b" * 64, 1),
            raw.replace("15:08:40  INFO", "ERROR copied 15:08:40  INFO", 1),
            raw + "\n[scenario] packaged-assets-only=0 boot=3",
            raw + "\n[mods] SHA256 bogus quark.mmc",
        ]
        self.assertEqual(CHECK["STORAGE_FAILURES"], (
            "Failed to save", "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:", "Failed flushing due regions:",
            "Failed syncing idle regions:", "Failed writing Chunk to disk ", "Failed writing region file:",
        ))
        for msg in ("Failed to flush packet for client 1: closed", "Failed to flush packets for client 1: closed"):
            self.assertEqual(CHECK["verify"](raw + "\n" + msg), SHA)
        for msg in CHECK["STORAGE_FAILURES"]:
            mutations.extend([raw.replace("[scenario] normal-stop", msg + "\n[scenario] normal-stop", 1),
                              raw + "\n" + msg])
        for i, bad in enumerate(mutations):
            with self.subTest(i=i), self.assertRaises(ValueError):
                CHECK["verify"](bad)

    def test_scene_keeps_real_action_gates(self):
        scene = SCENE.read_text()
        for token in ("cmd damage @e[tag=ghost,limit=1] 1 minecraft:magic",
                      "cmd damage @e[tag=ghost,limit=1] 1 minecraft:player_attack by tester",
                      "cmd damage @e[tag=ghost,limit=1] 100 minecraft:player_attack by tester",
                      "minecraft:slowness", "quark:soul_bead"):
            self.assertIn(token, scene)
        self.assertEqual(scene.count("cmd data get entity @e[tag=ghost,limit=1] UUID\n"), 2)
        self.assertEqual(scene.count("cmd data get entity @e[tag=ghost,limit=1] data.moddedmc.state\n"), 2)
        self.assertEqual(scene.count("await 5 ^\\[bot\\] sound: entity\\.pig\\.hurt$"), 2)
        self.assertEqual(scene.count("await 5 ^\\[bot\\] sound: entity\\.cow\\.death$"), 1)
