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

    def test_distinguish_reference_and_report_the_different_sample(self):
        with TemporaryDirectory() as tmp:
            native, java = Path(tmp).resolve() / "native", Path(tmp).resolve() / "java"
            pack = {"pack.mcmeta": b"example"}
            for run in (native, java):
                oracle.stage(run / "world/datapacks/nullscape", pack)
                (run / "scenario.log").write_text("\n".join(probes()), encoding="utf-8")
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
