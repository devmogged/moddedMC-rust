"""Offline guard checks with synthetic logs, not game or Java reference evidence."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import nullscape_terrain as oracle


def probes(**changes):
    values = {}
    for i, site in enumerate(oracle.SITES):
        for biome in oracle.BIOMES:
            values[f"{site}_biome_{biome}"] = int(biome == ("shadowlands" if i else "the_end"))
        for y in oracle.HEIGHTS:
            values[f"{site}_air_{y}"] = int(y > 64)
        values[f"{site}_stone_64"] = 1
        values[f"{site}_stone_96"] = 0
        values[f"{site}_restart_air_64"] = 0
    values.update(changes)
    return [f"[probe] {name}={value}" for name, value in values.items()]


def logged_run(*, java):
    version = ("Starting minecraft server version 26.4.1" if java else
               "Starting Pumpkin 0.3.0+26.4.1-26.70 Java Minecraft (Protocol 779)")
    packs = ("[vanilla (built-in)], [file/nullscape (world)]" if java else
             "[vanilla], [file/nullscape]")
    enabled = f"There are 2 data pack(s) enabled: {packs}"
    lines = [version]
    for restart in (False, True):
        lines.extend((version, enabled))
        lines.extend(line for line in probes() if ("_restart_" in line) == restart)
    return lines


class NullscapeTerrain(unittest.TestCase):
    def test_reject_incomplete_ambiguous_or_unsupported_probes(self):
        good = probes()
        self.assertEqual(len(oracle.parse(["server ready", *good])), 72)
        for bad in (good[1:], good + good[:1], good + ["[probe] junk=0"], probes(east_air_64=2),
                    probes(central_air_320=0), probes(east_biome_shadowlands=0),
                    probes(east_biome_the_end=1), probes(west_restart_air_64=1), probes(north_stone_96=1)):
            with self.subTest(delta=set(bad) ^ set(good)), self.assertRaises(ValueError):
                oracle.parse(bad)

    def test_no_custom_biomes_or_empty_world_is_inconclusive(self):
        ordinary = {f"{s}_biome_{b}": int(b == "the_end") for s in oracle.SITES
                    for b in ("the_end", "shadowlands")}
        empty = {f"{s}_{k}": int(k != "stone_64") for s in oracle.SITES
                 for k in ("air_32", "air_64", "stone_64", "restart_air_64")}
        for changes in (ordinary, empty):
            with self.assertRaisesRegex(ValueError, "inconclusive"):
                oracle.parse(probes(**changes))

    def test_requires_actual_enabled_replies_on_the_right_26_4_1_boots(self):
        for java in (True, False):
            good = logged_run(java=java)
            oracle.check_phases(good, java=java)
            for damage in ("warning", "duplicate", "extra_pack", "wrong_release", "late_list"):
                lines = good.copy()
                if damage == "warning":
                    lines[2] = "WARNING: java.lang.System::load .../nullscape/jna.jar"
                elif damage == "duplicate":
                    lines.insert(2, lines[2])
                elif damage == "extra_pack":
                    lines[2] += ", [file/extra]"
                elif damage == "wrong_release":
                    lines[1] = lines[1].replace("26.4.1", "26.4")
                elif damage == "late_list":
                    lines.append(lines.pop(2))
                with self.subTest(java=java, damage=damage), self.assertRaises(ValueError):
                    oracle.check_phases(lines, java=java)

    def test_reject_previous_release_and_protocol(self):
        for java in (True, False):
            previous = [line.replace("26.4.1", "26.3").replace("Protocol 779", "Protocol 777")
                        for line in logged_run(java=java)]
            with self.subTest(java=java), self.assertRaises(ValueError):
                oracle.check_phases(previous, java=java)
        stale = [line.replace("Protocol 779", "Protocol 777") for line in logged_run(java=False)]
        with self.assertRaises(ValueError):
            oracle.check_phases(stale, java=False)

    def test_distinguish_reference_and_report_the_different_sample(self):
        with TemporaryDirectory() as tmp:
            native, java = Path(tmp).resolve() / "native", Path(tmp).resolve() / "java"
            pack = {"pack.mcmeta": b"example"}
            for run in (native, java):
                oracle.stage(run / "world/datapacks/nullscape", pack)
                (run / "scenario.log").write_text("\n".join(logged_run(java=run == java)), encoding="utf-8")
            (native / "pumpkin.toml").write_text('seed = "12345"', encoding="utf-8")
            props = java / "server.properties"
            props.write_text("level-seed=54321", encoding="utf-8")
            values = oracle.read_run(native, pack, java=False)
            with self.assertRaises((ValueError, OSError)):
                oracle.read_run(native, pack, java=True)
            with self.assertRaisesRegex(ValueError, "seed"):
                oracle.read_run(java, pack, java=True)
            props.write_text("level-seed=12345", encoding="utf-8")
            oracle.compare(values, oracle.read_run(java, pack, java=True))
            with self.assertRaisesRegex(ValueError, "east_air_96: native=1, java=0"):
                oracle.compare(values, oracle.parse(probes(east_air_96=0)))

    def test_restage_is_idempotent_and_never_repairs_a_changed_pack(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp).resolve() / "local"
            pack = {"pack.mcmeta": b"example", "data/test/sample.json": b"{}"}
            oracle.stage(path, pack)
            oracle.stage(path, pack)
            changed = path / "data/test/sample.json"
            changed.write_bytes(b"[]")
            with self.assertRaisesRegex(ValueError, "modified"):
                oracle.stage(path, pack)
            self.assertEqual(changed.read_bytes(), b"[]")

    def test_regenerated_chunk_cannot_prove_a_restart_even_when_all_probes_match(self):
        good = logged_run(java=False)
        error = ("ERROR Failed to load chunk (-256, 144) from disk (Failed to parse chunk from bytes: "
                 "Error deserializing chunk: Invalid named biome palette); regenerating chunk")
        for where in (1, good.index("[probe] west_restart_air_64=0"), len(good)):
            damaged = good[:where] + [error] + good[where:]
            self.assertEqual(oracle.parse(damaged), oracle.parse(good))
            with self.subTest(where=where), self.assertRaisesRegex(ValueError, "Failed to load chunk"):
                oracle.check_phases(damaged, java=False)

    def test_east_fixture_preserves_every_original_step_on_both_boots(self):
        base = Path(oracle.__file__).with_name("nullscape-terrain.txt").read_text(encoding="utf-8")
        extended = oracle.east_fixture().splitlines()
        ticket = "cmd execute in minecraft:the_end run forceload add 1920 -304 1984 -240"
        for _ in range(2):
            i = extended.index(ticket)
            self.assertTrue(extended[i - 1].startswith("await-cmd 180 Test passed && execute in minecraft:the_end"))
            for x in (1920, 1984):
                for z in (-304, -240):
                    self.assertIn(f"if loaded {x} 64 {z}", extended[i + 1])
            del extended[i:i + 2]
        self.assertEqual(extended, base.splitlines())
