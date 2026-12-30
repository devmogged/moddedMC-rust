"""Offline controls for the native crystal capture. No server or asset access."""
import unittest

import nullscape_crystals as crystals
import nullscape_terrain as terrain


def capture():
    boot = "Starting Pumpkin 0.3.0+26.4.1-26.70 Java Minecraft (Protocol 779)"
    enabled = "There are 2 data pack(s) enabled: [vanilla], [file/nullscape]"
    lines = [boot, "No level.dat in world, creating a new world with seed 12345", crystals.STOP]
    for phase, total in (("fresh", 10), ("restart", 9)):
        lines.extend([boot, enabled])
        lines.extend(f"[probe] spike_{phase}_cap_{i}=1" for i in range(10))
        lines.append(f"[probe] spike_{phase}_total={total}")
        for i in range(10):
            count = 0 if phase == "restart" and i == 1 else 1
            lines.append(f"[probe] spike_{phase}_crystal_{i}={count}")
        if phase == "fresh":
            lines.extend(["[probe] spike_legacy_cap=0", "[probe] spike_legacy_crystal=0"])
            lines.extend(["[probe] spike_before_edit=1", "[probe] spike_removed=0", "[probe] spike_edited_total=9"])
        lines.extend([f"[probe] spike_{phase}_marker=1", f"[probe] spike_{phase}_survivors=9", crystals.STOP])
    return lines


class CrystalTests(unittest.TestCase):
    def test_seeded_caps_and_targeted_removal(self):
        body, _ = crystals.scenario()
        self.assertEqual(body.count(" if loaded "), 20)
        self.assertEqual(body.count(" if block 33 103 24 minecraft:bedrock"), 2)
        self.assertEqual(body.count(" positioned 33.5 104 24.5 if entity "), 3)
        self.assertEqual(body.count(" positioned -33.5 80 -24.5 if entity "), 2)
        self.assertEqual(body.count(" run kill "), 1)
        self.assertIn("positioned 33.5 104 24.5 run kill @e[type=minecraft:end_crystal,distance=..0.01]", body)
        self.assertIn("run setblock 33 102 24 minecraft:diamond_block", body)
        self.assertNotIn("summon", body)
        self.assertNotIn("limit=", body)
        terrain.check_phases(capture(), java=False)
        crystals.check_probes(capture())

    def test_same_totals_do_not_mask_wrong_cap_duplicate_replacement_or_revival(self):
        for changes in (
            {"fresh_cap_1": 0},
            {"legacy_cap": 1, "legacy_crystal": 1},
            {"fresh_crystal_1": 2, "fresh_crystal_2": 0},
            {"removed": 1},
            {"restart_crystal_1": 1, "restart_crystal_2": 0},
            {"restart_survivors": 8},
            {"restart_marker": 0},
            {"restart_total": 10},
        ):
            lines = capture()
            for key, value in changes.items():
                prefix = f"[probe] spike_{key}="
                i, = (i for i, line in enumerate(lines) if line.startswith(prefix))
                lines[i] = prefix + str(value)
            with self.subTest(changes=changes), self.assertRaisesRegex(ValueError, "crystal capture"):
                crystals.check_probes(lines)

    def test_require_new_world_complete_ordered_probes_and_clean_stops(self):
        lines = capture()
        for bad in (lines[:1] + lines[2:], lines[:-1], lines + lines[1:2], lines + lines[-2:-1],
                    lines[:6] + lines[7:], lines + ["WARN Failed to load entity chunk 2,1: invalid"],
                    lines + ["WARN Failed to load chunk (2, 1) from disk"],
                    lines + ["ERROR Could not persist a region"],
                    lines + ["Failed flushing entity data"],
                    lines + ["Failed flushing chunk data"],
                    lines + ["Failed writing Chunk to disk"]):
            with self.assertRaises(ValueError):
                crystals.check_probes(bad)


if __name__ == "__main__":
    unittest.main()
