"""Synthetic and static-only cold skylight receipt controls."""
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/host-skylight-cold-receipt"
CHECK = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECK["verify"]
verify_pair = CHECK["verify_pair"]
InvalidFixture = CHECK["InvalidFixture"]
SCENES = {arm: ROOT / "tests/scenarios" / f"host-skylight-roof-{arm.lower()}-diagnostic.txt"
          for arm in ("CORNERS", "HALO")}
CENTER = (1050, 301, 1030)
EDGES = ((1042, 301, 1030), (1058, 301, 1030), (1050, 302, 1030), (1050, 303, 1030))
WITNESSES = ((1008, 302, 992), (1008, 302, 1056), (1088, 302, 992), (1088, 302, 1056))
HALO = [(x, 302, z) for x in range(1008, 1089, 16) for z in range(992, 1057, 16)]
FILL = "Successfully filled 289 block(s)"


def marker_pair(name):
    return f"12:00:00 INFO [Not Secure] [Server] {name}\n12:00:00 INFO [Server] {name}"


def synthetic_log(arm, *, first_missing=True, report_full=True):
    m = marker_pair

    def s(pos, sky, raw):
        return f"abi light sample {' '.join(map(str, pos))} sky=Some({sky}) raw=Some({raw})"

    def readiness(cycle, phase):
        name = f"SLD_C{cycle}_{phase}"
        missing = arm == "CORNERS" and cycle == 1 and phase == "PRE" and first_missing
        lines = [m(name + "_BEGIN")]
        if not missing and report_full:
            lines.append(m(name + "_FULL"))
        for index in range(1, 5):
            state = "UNLOADED" if missing and index == 4 else "LOADED"
            lines.append(m(f"{name}_W{index}_{state}"))
        return lines + [m(name + "_END")]

    lines = ["12:00:00 INFO Started server; took 1s", m(f"SLD_{arm}_READY")]
    for cycle in (1, 2):
        prefix = f"SLD_C{cycle}"
        # Intentionally different raw values are observations, not a parity verdict.
        center = 7 if arm == "CORNERS" and cycle == 1 else 6
        lines += [m(f"SLD_OPEN{cycle}_BEGIN"), FILL, s(CENTER, 14, 14),
                  s(CENTER, 15, 15), m(f"SLD_OPEN{cycle}_END")]
        lines += readiness(cycle, "PRE")
        lines += [m(prefix + "_CENTER_BEGIN"), FILL, s(CENTER, center, center),
                  m(prefix + "_CENTER_END")]
        lines += readiness(cycle, "POST")
        lines += [m(prefix + "_EDGES_BEGIN"),
                  *(s(pos, value, value) for pos, value in zip(EDGES, (14, 14, 0, 15))),
                  m(prefix + "_EDGES_END")]
    return "\n".join(lines + [m("SLD_DONE"), "[scenario] normal-stop exit-code=0"])


class ColdSkylightReceipt(unittest.TestCase):
    def test_discriminating_and_nondiscriminating_pair_reports_observations(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            corners, halo = root / "corners", root / "halo"
            corners.mkdir()
            halo.mkdir()
            (corners / "scenario.log").write_text(synthetic_log("CORNERS"), encoding="utf-8")
            (halo / "scenario.log").write_text(synthetic_log("HALO"), encoding="utf-8")
            result = verify_pair(corners, halo)
            self.assertEqual(result["outcome"], "native_observations")
            self.assertEqual(result["stock"], "not_run")
            self.assertEqual([c["center"]["sky"] for c in result["corners"]["cycles"]], [7, 6])
            self.assertEqual([c["center"]["sky"] for c in result["halo"]["cycles"]], [6, 6])
            self.assertFalse(result["corners"]["cycles"][0]["pre"]["witnesses"][3]["loaded"])
            for guard in (True, False):
                (corners / "scenario.log").write_text(
                    synthetic_log("CORNERS", first_missing=False, report_full=guard), encoding="utf-8")
                self.assertEqual(verify_pair(corners, halo)["outcome"], "non_discriminating")
            with self.assertRaises(InvalidFixture):
                verify_pair(corners, corners)
            (halo / "scenario.log").write_text(
                synthetic_log("HALO", report_full=False), encoding="utf-8")
            with self.assertRaisesRegex(InvalidFixture, "full-halo"):
                verify_pair(corners, halo)

    def test_invalid_readiness_and_sample_provenance(self):
        log = synthetic_log("CORNERS")
        bad = [
            log.replace(marker_pair("SLD_C1_PRE_W4_UNLOADED") + "\n", "", 1),
            log.replace(marker_pair("SLD_C1_PRE_W4_UNLOADED"),
                        marker_pair("SLD_C1_PRE_W4_LOADED") + "\n"
                        + marker_pair("SLD_C1_PRE_W4_UNLOADED"), 1),
            log.replace(marker_pair("SLD_C1_PRE_BEGIN"),
                        marker_pair("SLD_C1_PRE_BEGIN") + "\n" + marker_pair("SLD_C1_PRE_FULL"), 1),
            log.replace("sky=Some(7) raw=Some(7)", "sky=Some(16) raw=Some(7)", 1),
            log.replace("sky=Some(7) raw=Some(7)", "sky=None raw=Some(7)", 1),
            log.replace("abi light sample 1050 301 1030 sky=Some(7)",
                        "abi light sample 1051 301 1030 sky=Some(7)", 1),
            log.replace("abi light sample 1050 301 1030 sky=Some(7) raw=Some(7)",
                        "abi light sample 1050 301 1030 sky=Some(7) raw=Some(7)\n"
                        "abi light sample 1050 301 1030 sky=Some(7) raw=Some(7)", 1),
            log.replace(marker_pair("SLD_C1_CENTER_BEGIN") + "\n" + FILL,
                        marker_pair("SLD_C1_CENTER_BEGIN"), 1),
            log.replace(marker_pair("SLD_C1_POST_END"), marker_pair("SLD_C1_PRE_END"), 1),
            log.replace("normal-stop exit-code=0", "normal-stop exit-code=1"),
            log + "\nabi light sample 1050 301 1030 sky=Some(6) raw=Some(6)",
            log + "\n[bot] error: fixture unqualified",
        ]
        for value in bad:
            with self.subTest(value=value), self.assertRaises(InvalidFixture):
                verify(value, "CORNERS")

    def test_exact_announcement_pairs_are_not_duplicate_logical_markers(self):
        log = synthetic_log("CORNERS")
        marker = marker_pair("SLD_CORNERS_READY")
        unsigned, echo = marker.splitlines()
        verify(log, "CORNERS")
        # Other asynchronously captured bot output may be between genuine echoes.
        verify(log.replace(marker, unsigned + "\n[bot] chat: notice\n" + echo, 1), "CORNERS")
        for wrong in (unsigned, echo, echo + "\n" + unsigned,
                      unsigned + "\n" + echo.replace("CORNERS", "HALO"),
                      marker + "\n" + marker):
            with self.subTest(wrong=wrong), self.assertRaises(InvalidFixture):
                verify(log.replace(marker, wrong, 1), "CORNERS")

    def test_normal_exit_cannot_hide_current_native_storage_failure(self):
        stop = "[scenario] normal-stop exit-code=0"
        known = (
            "Failed to save", "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:",
            "Failed flushing due regions:", "Failed syncing idle regions:",
            "Failed writing Chunk to disk ", "Failed writing region file:",
        )
        self.assertEqual(CHECK["NATIVE_STOP_FAILURES"], known)
        for arm in ("CORNERS", "HALO"):
            log = synthetic_log(arm)
            for failure in known:
                for suffix in ("", " synthetic"):
                    with self.subTest(arm=arm, failure=failure, suffix=suffix), self.assertRaisesRegex(InvalidFixture, "storage"):
                        verify(log.replace(stop, f"12:00:01 ERROR {failure}{suffix}\n" + stop), arm)
            # Both real client-packet close warnings, unrelated noise and different
            # case are not those exact native storage failures.
            for warning in ("Failed to flush packet for client 1: closed",
                            "Failed to flush packets for client 1: closed",
                            "Failed flushing packets:", "failed to join map save task:"):
                verify(log.replace(stop, "12:00:01 WARN " + warning + "\n" + stop), arm)

    def test_exact_scene_geometry_arms_and_receipt_queries(self):
        def loaded(points):
            return " ".join("if loaded " + " ".join(map(str, point)) for point in points)

        originals = SCENES["CORNERS"].read_text(encoding="utf-8").splitlines()
        full = SCENES["HALO"].read_text(encoding="utf-8").splitlines()
        for arm, path in SCENES.items():
            lines = path.read_text(encoding="utf-8").splitlines()
            self.assertIn("# Historical #2576 seed -Seed 1795016550555834739", lines)
            self.assertIn("cmd tp tester 3000.5 300 3000.5", lines)
            self.assertEqual(lines.count("start"), 1)
            self.assertEqual(lines.count("stop"), 1)
            self.assertEqual(lines.count("cmd fill 1042 299 1022 1058 299 1038 minecraft:dirt"), 1)
            self.assertEqual(lines.count("cmd fill 1042 302 1022 1058 302 1038 minecraft:stone"), 2)
            self.assertEqual(lines.count("cmd fill 1042 302 1022 1058 302 1038 minecraft:air"), 1)
            self.assertEqual(sum(line.startswith("await-cmd 30 abi light sample") for line in lines), 2)
            for pos in (CENTER, *EDGES):
                cmd = "cmd execute in minecraft:overworld run abi_light_sample " + " ".join(map(str, pos))
                self.assertEqual(lines.count(cmd), 2)
            corner_guard = r"await-cmd 90 ^Test passed$ && execute " + loaded(
                ((1042, 302, 1022), (1042, 302, 1038), (1058, 302, 1022), (1058, 302, 1038)))
            self.assertIn(corner_guard, lines)
            for cycle in (1, 2):
                for phase in ("PRE", "POST"):
                    prefix = f"SLD_C{cycle}_{phase}"
                    guard = "cmd execute " + loaded(HALO) + f" run say {prefix}_FULL"
                    self.assertEqual(lines.count(guard), 1)
                    for i, pos in enumerate(WITNESSES, 1):
                        coords = " ".join(map(str, pos))
                        for condition, state in (("if", "LOADED"), ("unless", "UNLOADED")):
                            self.assertEqual(lines.count(
                                f"cmd execute {condition} loaded {coords} run say {prefix}_W{i}_{state}"), 1)
            self.assertEqual(CHECK["CENTER"], CENTER)
            self.assertEqual(CHECK["EDGES"], EDGES)
            self.assertEqual(CHECK["WITNESSES"], WITNESSES)

        # Exactly one force rectangle and the full-arm initial all-ready gate
        # differentiate the authored experiments; player, seed, reads and edits match.
        normalized = [line.replace("CORNERS", "HALO").replace(
            "cmd forceload add 1042 1022 1058 1038", "cmd forceload add 1008 992 1103 1071")
                      for line in originals]
        startup = r"await-cmd 90 ^Test passed$ && execute " + loaded(HALO)
        self.assertEqual(full.count(startup), 1)
        self.assertEqual([line for line in full if line != startup], normalized)


if __name__ == "__main__":
    unittest.main()
