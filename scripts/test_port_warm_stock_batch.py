import hashlib
import json
import tempfile
import unittest
from pathlib import Path

import importer_cohort as cohort


class WarmStockBatchOriginTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.trial = self.root / "trial"
        self.mods = self.root / "kit"
        self.mods.mkdir()
        (self.mods / "sample.mmc").write_bytes(b"demo")
        self.kit = {"mods_directory": str(self.mods),
                    "packages": {"sample.mmc": hashlib.sha256(b"demo").hexdigest()}}
        self.rig = {"linux_natives": {"sha256": cohort.LINUX_NATIVE_MIRROR_SHA256},
                    "headless_audio": "pulse", "companion": {"sha256": "a" * 64}}

    def case(self, name, pid, origin=None):
        scene = self.root / f"{name}.txt"
        scene.write_text("start\nclient join\nstop\n", encoding="utf-8")
        run = self.trial / name
        (run / "client").mkdir(parents=True)
        (run / "server/mods").mkdir(parents=True)
        (run / "server/mods/sample.mmc").write_bytes(b"demo")
        (run / "server/console.log").write_text(
            "INFO moddedmc: loaded sample 1.0 from mods/sample.mmc\n"
            "INFO moddedmc: loaded 1 mods in 1ms\nStarted server; took 0s\nCompleted save!\n",
            encoding="utf-8",
        )
        (run / "client/companion-build.json").write_text(
            json.dumps({"jar_sha256": "a" * 64}), encoding="utf-8",
        )
        artifacts = ["client/warm-origin.json", "client/companion-build.json", "server/console.log"]
        if origin is None:
            (run / "launcher.log").write_text(
                f"[stock-runtime] native-mirror-sha256={cohort.LINUX_NATIVE_MIRROR_SHA256} files=34\n"
                f"[stock-audio] backend=pulse sink=mmc_stock stream=7 game-pid={pid} mixer=unmuted-uncorked capture=none\n",
                encoding="utf-8",
            )
            artifacts.append("launcher.log")
        report = dict(directory=str(run), scenario=str(scene), artifacts=artifacts, error=None, status="PASS",
                      steps=[dict(line=n, step=step, status="PASS")
                             for n, step in enumerate(("start", "client join", "stop"), 1)])
        self.origin(report, pid, origin)
        self.persist(report)
        return scene, report

    def origin(self, report, pid, origin):
        run = Path(report["directory"])
        (run / "client/warm-origin.json").write_text(json.dumps({
            "schema": 2, "origin_launcher_log": str((origin or run) / "launcher.log"),
            "game_pid": pid, "reused": origin is not None,
        }), encoding="utf-8")

    @staticmethod
    def persist(report):
        (Path(report["directory"]) / "report.json").write_text(json.dumps(report), encoding="utf-8")

    def check(self, pairs, code=0):
        return cohort.stock_batch([r for _, r in pairs], code, [s for s, _ in pairs],
                                  self.trial, self.kit, self.rig)

    def test_final_reused_case_has_own_retained_stop_and_live_origin(self):
        first = self.case("first", 4242)
        origin = Path(first[1]["directory"])
        last = self.case("last", 4242, origin)
        reports = self.check([first, last])
        self.assertEqual([r["status"] for r in reports], ["passed", "passed"])
        self.assertEqual([r["verified_package_boots"] for r in reports], [1, 1])
        self.assertEqual(reports[0]["launcher"], str(origin / "launcher.log"))
        self.assertEqual(reports[1]["warm_origin"], str(Path(last[1]["directory"]) / "client/warm-origin.json"))
        self.assertTrue(all(r["verified_headless_audio"] == "pulse" for r in reports))
        self.assertTrue(all(r["verified_linux_native_mirror"] == cohort.LINUX_NATIVE_MIRROR_SHA256 for r in reports))
        self.assertEqual([r["status"] for r in self.check([first, last], 7)], ["failed", "failed"])

        self.origin(last[1], 9999, origin)
        with self.assertRaisesRegex(ValueError, "current preceding authenticated launch"):
            self.check([first, last])
        self.origin(last[1], 4242, origin)
        with self.assertRaisesRegex(ValueError, "current preceding authenticated launch"):
            self.check([last, first])
        (origin / "launcher.log").write_text(
            f"[stock-runtime] native-mirror-sha256={cohort.LINUX_NATIVE_MIRROR_SHA256} files=34\n"
            "[stock-audio] backend=pulse sink=mmc_stock stream=7 game-pid=9999 mixer=unmuted-uncorked capture=none\n",
            encoding="utf-8",
        )
        with self.assertRaisesRegex(ValueError, "software audio stream"):
            self.check([first, last])

    def test_warm_origin_cannot_borrow_unrelated_or_previous_launch(self):
        first = self.case("first", 4242)
        old = Path(first[1]["directory"])
        middle = self.case("middle", 5555)
        last = self.case("last", 4242, old)
        with self.assertRaisesRegex(ValueError, "current preceding authenticated launch"):
            self.check([first, middle, last])
        self.origin(last[1], 5555, Path(middle[1]["directory"]))
        self.assertEqual([r["status"] for r in self.check([first, middle, last])], ["passed"] * 3)
        last[1]["artifacts"].remove("client/warm-origin.json")
        self.persist(last[1])
        with self.assertRaisesRegex(ValueError, "actual launcher log mismatch"):
            self.check([first, middle, last])
        last[1]["artifacts"].append("client/warm-origin.json")
        self.persist(last[1])
        last[0].write_text("client-config-file options.txt options.txt\nstart\nclient join\nstop\n",
                           encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "requires its own configured client launch"):
            self.check([first, middle, last])

    def test_configured_fresh_predecessor_cannot_lend_its_stopped_client(self):
        first = self.case("first", 4242)
        first[0].write_text("client-config-file options.txt options.txt\nstart\nclient join\nstop\n",
                            encoding="utf-8")
        for step in first[1]["steps"]:
            step["line"] += 1
        self.persist(first[1])
        forged = self.case("forged", 4242, Path(first[1]["directory"]))
        with self.assertRaisesRegex(ValueError, "current preceding authenticated launch"):
            self.check([first, forged])
        fresh = self.case("fresh", 5555)
        self.assertEqual([r["status"] for r in self.check([first, fresh])], ["passed", "passed"])

    def test_persistent_option_singleton_cannot_lend_its_authenticated_origin(self):
        first = self.case("first", 4242)
        directive = 'client set_subtitles {"enabled":true}'
        first[0].write_text("start\nclient join\n" + directive + "\nstop\n", encoding="utf-8")
        first[1]["steps"][-1]["line"] = 4
        first[1]["steps"].insert(2, dict(line=3, step=directive, status="PASS"))
        self.persist(first[1])
        self.assertEqual(cohort.stock_warm_admission(first[0]), "single")
        forged = self.case("forged", 4242, Path(first[1]["directory"]))
        with self.assertRaisesRegex(ValueError, "current preceding authenticated launch"):
            self.check([first, forged])
        fresh = self.case("fresh", 5555)
        self.assertEqual([r["status"] for r in self.check([first, fresh])], ["passed", "passed"])

    def test_strict_stock_rejects_actual_owner_save_failures_even_with_completion(self):
        fresh = self.case("fresh", 4242)
        console = Path(fresh[1]["directory"]) / "server/console.log"
        original = console.read_text(encoding="utf-8")
        self.assertEqual(self.check([fresh])[0]["verified_package_boots"], 1)
        for message in ("Failed flushing chunk data:", "Failed flushing entity data:",
                        "Failed flushing due regions:", "Failed writing region file:"):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, "stock: save/flush failure"):
                console.write_text(original.replace("Completed save!", message + " I/O error\nCompleted save!"),
                                   encoding="utf-8")
                self.check([fresh])
        console.write_text(original, encoding="utf-8")
        self.assertEqual(self.check([fresh])[0]["verified_package_boots"], 1)

    def test_warm_origin_rejects_log_outside_trial(self):
        first = self.case("first", 4242)
        last = self.case("last", 4242, Path(first[1]["directory"]))
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "launcher.log").write_text("hi\n", encoding="utf-8")
        self.origin(last[1], 4242, outside)
        with self.assertRaisesRegex(ValueError, "outside this fresh run"):
            self.check([first, last])


if __name__ == "__main__":
    unittest.main()
