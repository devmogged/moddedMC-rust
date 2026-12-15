"""Scope gameplay evidence to source bindings, trusted fixtures and the packages actually run."""

import tempfile
import unittest
import zipfile
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_actions
import port_checks


class GameplayChecks(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(port_actions, "TESTS", self.root))
        self.fixture = self.root / "scenarios/place.txt"
        self.fixture.parent.mkdir()
        self.fixture.write_text("mods target\\mods\\demo.mmc target/mods/food.mmc\n")
        self.jar = self.root / "original.jar"
        with zipfile.ZipFile(self.jar, "w") as release:
            release.writestr("fabric.mod.json", '{"id":"demo"}')
        self.entries = [dict(port=str(self.root / "demo"), jar=str(self.jar))]

    def test_change_impact_uses_exact_handlers_and_keeps_unmapped_work_visible(self):
        use, other = "demo/Events.use()V", "demo/Events.use(I)V"
        row = dict(port="demo", hooks=[dict(owner="demo/Events", method=k.partition(".")[2]) for k in (use, other)],
                   actions={use: dict(scenarios=["place"])},
                   changes=dict(impact=dict(handlers=[dict(handler=other)])))
        self.assertEqual(port_checks.actions(row, False), {other: None})
        self.assertEqual(port_checks.actions(row, True), {other: None, use: row["actions"][use]})
        row["stale"] = [use + " missing fixture"]
        with self.assertRaisesRegex(ValueError, "missing fixture"):
            port_checks.actions(row, True)

    def test_only_named_native_packages_and_explicit_scenarios_are_admitted(self):
        args = SimpleNamespace(scenario=["place", "place"], with_package=["extra"])
        case, = port_checks.select(self.entries, args)["cases"]
        self.assertEqual(case["packages"], ["demo", "extra", "food"])
        for line in ("mods target/mods/*.mmc", "mods ../demo.mmc", "mods target/mods/demo.jar",
                     "mods target/mods/unrelated.mmc", "start"):
            self.fixture.write_text(line)
            with self.assertRaises(ValueError):
                port_checks.select(self.entries, args)
        with self.assertRaisesRegex(ValueError, "invalid scenario"):
            port_checks.fixture("../outside")

    def test_cached_or_live_success_needs_the_exact_packages(self):
        log = self.root / "scenario.log"
        played = f"[mods] SHA256 {'A' * 64} demo.mmc\n"
        key = "3" * 64
        for marker, status in [("", "passed"), (f"[scenario] fresh {key}\n", "passed"),
                               (f"[scenario] cached {key} 2026-12-15T00:00:01Z\n", "cached")]:
            log.write_text(marker + played)
            self.assertEqual(port_checks.result(log, {"demo": "a" * 64})["status"], status)
            with self.assertRaisesRegex(ValueError, "staged inputs"):
                port_checks.result(log, {"demo": "b" * 64})
        log.write_text("> cmd fill area\n> await 5 Successfully filled\n  observed: That position is not loaded\n"
                       "  FAIL: no line matches /filled/\n"
                       "> cmd other\n  FAIL: another error\n")
        self.assertEqual(port_checks.first_failure(log, "error"),
                         dict(previous="cmd fill area", step="await 5 Successfully filled",
                              reason="FAIL: no line matches /filled/", replies=["That position is not loaded"]))
        log.write_text('> cmd summon minecraft:pig ~ ~ ~ {data:{moddedmc:{mob:"demo:slug"}}}\n'
                       '> cmd item replace entity keeper hotbar.0 with minecraft:carrot 2\n  FAIL: wrong count\n')
        self.assertEqual(port_checks.first_failure(log, "error", {"demo:slug": {}})["species"], "demo:slug")
        log.write_text('> cmd summon minecraft:pig ~ ~ ~ {data:{moddedmc:{mob:"demo:slug"}}}\n'
                       '> await-cmd 5 goals demo:fish .* && moddedmc goals demo:fish\n  FAIL: no target\n')
        failure = port_checks.first_failure(log, "error", {"demo:slug": {}, "demo:fish": {}})
        self.assertEqual(failure["species"], "demo:fish")
        log.write_text('> cmd summon demo:fish ~ ~ ~\n> cmd summon minecraft:cod ~ ~ ~\n  FAIL: no decoy\n')
        self.assertEqual(port_checks.first_failure(log, "error", {"demo:fish": {}})["species"], "demo:fish")
        log.write_text('> cmd summon demo:fish ~ ~ ~\n'
                       '> await-cmd 5 ok && execute if entity @e[type=demo:small/slug]\n  FAIL: no child\n')
        self.assertEqual(port_checks.first_failure(log, "error", {"demo:fish": {}, "demo:small/slug": {}})["species"],
                         "demo:small/slug")
