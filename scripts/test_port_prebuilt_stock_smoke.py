"""Synthetic-only #3115 receipt validation; no JVM, server, or real artifacts."""
import copy
import errno
import hashlib
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import check_prebuilt_stock_smoke as checker

PINS = ("a" * 64, "b" * 40, "c" * 40)
MANIFEST = b'{"pack_version":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","assets":[{"path":"pack.mcmeta","sha256":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","size":7}]}'
DIGEST = hashlib.sha256(MANIFEST).hexdigest()
ZIP_SHA = "f" * 40
PREFIX = "[12:30:11] [Render thread/INFO] (moddedmc-companion) "
ALT_PREFIX = "[12:30:12] [Download worker/INFO]: "
RUN = "run-synthetic-only"

# Ordinary Scripts uses sparse checkout without tests/client. Keep this
# synthetic scene's exact tracked source bytes and independently check the
# current tree's blob identity without fetching or reading an omitted blob.
SPARSE_SMOKE = '''seed 12345
area -1 -64 -3 1 319 1
properties save-player-data=true
start
cmd setblock 0 149 0 minecraft:diamond_block
cmd setblock 0 149 -3 minecraft:stone
client join
client assert_model {"pos":[0,149,0],"expected":"minecraft:block/diamond_block"}
client camera {"pos":[0.5,150,-2.5],"yaw":0,"pitch":30}
client screenshot {"name":"diamond","hide_hud":true}
cmd item replace entity TestClient armor.chest with minecraft:leather_chestplate
client disconnect
restart
client reconnect
cmd data get entity TestClient equipment.chest.id
expect entity data: "minecraft:leather_chestplate"$
stop
'''


def bundle_receipts():
    bundle = dict(checker.RUNTIME, schema=1, origin="prebuilt-bundle",
                  bundle_sha256=PINS[0], companion_commit=PINS[1], testkit_commit=PINS[2],
                  companion_input_sha256="1" * 64, testkit_input_sha256="2" * 64,
                  companion_sha256="3" * 64, testkit_sha256="4" * 64,
                  companion_version="0.1.0", testkit_version="0.1.0")
    build = {"schema": 1, "origin": "prebuilt-bundle", "id": "moddedmc-companion",
             "cacheable_context": False, "checkout_commit": PINS[1], "input_sha256": "1" * 64,
             "jar_sha256": "3" * 64, "version": "0.1.0", "minecraft": "26.4.1"}
    return bundle, build, f"Verified prebuilt stock client bundle SHA-256 {PINS[0]}.\n"


def epoch(flags, transport, manifest=DIGEST):
    return (PREFIX + f"moddedMC companion protocol 1, active capabilities {flags}\n"
            + ALT_PREFIX + "Loaded verified moddedMC " + transport + " " + manifest + "\n")


def server_log(sha=ZIP_SHA, mods=1):
    return (f"12:30:10  INFO moddedmc: loaded {mods} mods in 2ms\n"
            f"12:30:10  INFO moddedmc: serving resource pack on port 28740 (SHA-1 {sha})\n"
            "12:30:10  INFO Started server; took 1s\n")


def synthetic_report(scenario):
    steps = []
    ticks = iter([100, 150, 200])
    for line, step in checker.steps_from(scenario):
        result, artifacts = None, []
        if step in ("client join", "client disconnect", "client reconnect"):
            connected = step != "client disconnect"
            result = {"connected": connected, "client_tick": next(ticks), "username": "TestClient",
                      "native_window_unfocused": True, "dimension": "minecraft:overworld" if connected else None}
        elif step.startswith("client assert_model "):
            result = {"block": "minecraft:diamond_block", "models": ["minecraft:block/diamond_block"],
                      "quads": 6, "missing": False}
        elif step.startswith("client screenshot "):
            result = {"path": "screenshots/diamond.png", "width": 1280, "height": 720, "hide_hud": True}
            artifacts = ["client/screenshots/diamond.png"]
        elif step == "cmd data get entity TestClient equipment.chest.id":
            result = {"output": ['TestClient has the following entity data: "minecraft:leather_chestplate"']}
        elif step.startswith("expect "):
            result = {"line": 'TestClient has the following entity data: "minecraft:leather_chestplate"'}
        steps.append({"line": line, "step": step, "status": "PASS", "detail": None,
                      "result": result, "artifacts": artifacts})
    return {"scenario": "/owned/checkout/tests/client/harness-smoke.txt", "directory": "/owned/" + RUN,
            "status": "PASS", "error": None, "steps": steps, "artifacts": sorted(checker.ARTIFACTS)}


class PrebuiltStockSmokeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scenario = SPARSE_SMOKE
        if checker.SMOKE.is_file():
            if checker.SMOKE.read_text(encoding="utf-8") != cls.scenario:
                raise AssertionError("Synthetic receipt scene no longer matches the stock smoke")
        else:
            scene = cls.scenario.encode("utf-8")
            blob = hashlib.sha1(b"blob " + str(len(scene)).encode("ascii") + b"\0" + scene).hexdigest()
            tracked = subprocess.run(
                ["git", "rev-parse", "HEAD:tests/client/harness-smoke.txt"],
                cwd=checker.SMOKE.parents[2], check=True, text=True, capture_output=True,
                env=dict(os.environ, GIT_NO_LAZY_FETCH="1"), timeout=5,
            ).stdout.strip()
            if tracked != blob:
                raise AssertionError("Sparse synthetic receipt scene differs from the tracked stock smoke")

    def test_exact_positive_synthetic_httpor_game_epochs(self):
        checker.verify_bundle(*bundle_receipts(), PINS)
        self.assertEqual(checker.verify_report(synthetic_report(self.scenario), self.scenario, RUN), [100,150,200])
        relative = synthetic_report(self.scenario)
        relative["scenario"] = "tests/client/harness-smoke.txt"  # normal CLI retains supplied path
        checker.verify_report(relative, self.scenario, RUN)
        relative["scenario"] = r"tests\client\harness-smoke.txt"
        checker.verify_report(relative, self.scenario, RUN)
        for flags, mode in ((1, "asset pack"), (0x20001, "assets over the game connection")):
            found, epochs = checker.verify_epochs(epoch(flags, mode) * 2)
            self.assertEqual(found, DIGEST)
            self.assertEqual(len(epochs), 2)
            self.assertEqual([e["verified_materializations"] for e in epochs], [1,1])
        proof = checker.verify_server([server_log(), server_log()], MANIFEST, DIGEST)
        self.assertEqual(proof["server_zip_sha1"], ZIP_SHA)
        self.assertEqual(proof["manifest_pack_version"], "d" * 64)

    def test_matching_edited_stock_scene_receipt_is_refused(self):
        self.assertEqual(checker.verify_report(synthetic_report(self.scenario), self.scenario, RUN), [100, 150, 200])
        for removed in (
            'client assert_model {"pos":[0,149,0],"expected":"minecraft:block/diamond_block"}\n',
            'client screenshot {"name":"diamond","hide_hud":true}\n',
            "cmd data get entity TestClient equipment.chest.id\n",
        ):
            edited = self.scenario.replace(removed, "", 1)
            self.assertNotEqual(edited, self.scenario)
            with self.subTest(removed=removed), self.assertRaisesRegex(
                ValueError, "Changed/missing exact receipt scene provenance"
            ):
                checker.verify_report(synthetic_report(edited), edited, RUN)

    def test_previous_runtime_is_rejected_even_when_both_receipts_agree(self):
        bundle, build, launcher = bundle_receipts()
        bundle.update(minecraft="26.3", loom="1.19.6", fabric_api="0.166.2+26.3")
        build["minecraft"] = "26.3"
        with self.assertRaisesRegex(ValueError, "Wrong stock runtime minecraft"):
            checker.verify_bundle(bundle, build, launcher, PINS)

    def test_receipt_origin_independent_pins_and_cross_jar(self):
        for index, changes in (
            (0, {"origin": "local-build"}), (0, {"bundle_sha256": "9" * 64}),
            (0, {"testkit_commit": "d" * 40}), (0, {"loader": "0.0.0"}),
            (1, {"origin": "cache"}), (1, {"jar_sha256": "9" * 64}),
            (1, {"checkout_commit": "d" * 40}), (1, {"cacheable_context": True}),
        ):
            with self.subTest(changes=changes):
                args = list(bundle_receipts())
                args[index].update(changes)
                with self.assertRaises(ValueError):
                    checker.verify_bundle(*args, PINS)
        bundle, build, launcher = bundle_receipts()
        for wrong in ("", launcher * 2, launcher.replace(PINS[0], "9" * 64)):
            with self.assertRaises(ValueError):
                checker.verify_bundle(bundle, build, wrong, PINS)

    def test_two_real_epoch_bindings_not_stale_or_fallback(self):
        good = epoch(1, "asset pack")
        negatives = (
            good, good * 3,
            good + good.splitlines()[0] + "\n",  # reconnect without verified manifest
            good.splitlines()[0] + "\n" + good.splitlines()[1] + "\n" * 2 + good.splitlines()[1],
            good + epoch(8, "asset pack"), good + epoch(0x20001, "asset pack"),
            good + epoch(1, "asset pack", "9" * 64),
            good * 2 + PREFIX + "Loaded verified moddedMC fallback ZIP " + ZIP_SHA,
            good * 2 + PREFIX + "Incremental resource pack download timed out, downloading ZIP",
            good + good.replace(ALT_PREFIX, "[12:30:12] [Render thread/INFO]: [CHAT] "),
            good + PREFIX + "moddedMC companion protocol 2, active capabilities 1\n" + good,
            good + good.replace(DIGEST, "not-a-sha"),
        )
        for bad in negatives:
            with self.subTest(bad=negatives.index(bad)), self.assertRaises(ValueError):
                checker.verify_epochs(bad)

    def test_actual_protocol_answer_capability_mask_and_archive_dependency(self):
        http = epoch(1, "asset pack")
        game = "assets over the game connection"
        # Valid older subset and the current archive-bearing negotiated mode.
        for flags in (0x20001, 0x120001, 0x1ffff7):
            found, epochs = checker.verify_epochs(http + epoch(flags, game))
            self.assertEqual(found, DIGEST)
            self.assertEqual(epochs[1]["flags"], flags)
            self.assertEqual(epochs[1]["transport"], "game")
        # These would be masked or refused by Protocol.answer and cannot
        # appear in the current Companion's active-capabilities message.
        for flags, transport in (
            (0x100001, "asset pack"),  # archive slices without game transport
            (0x200001, "asset pack"),  # unknown bit
            (0x320001, game),          # archive + game, but unknown bit
        ):
            for log in (http + epoch(flags, transport), epoch(flags, transport) + http):
                with self.subTest(flags=flags, log=log), self.assertRaisesRegex(
                    ValueError, "Impossible configuration answer"
                ):
                    checker.verify_epochs(log)

    def test_server_manifest_and_restarted_pack_binding(self):
        for logs, metadata, digest in (
            ([server_log(), server_log("9" * 40)], MANIFEST, DIGEST),
            ([server_log(), server_log(mods=0)], MANIFEST, DIGEST),
            ([server_log(), ""], MANIFEST, DIGEST),
            ([server_log(), server_log()], MANIFEST + b" ", DIGEST),
            ([server_log(), server_log()], b'{}', hashlib.sha256(b'{}').hexdigest()),
            ([server_log(), server_log()], MANIFEST, "9" * 64),
        ):
            with self.assertRaises(ValueError):
                checker.verify_server(logs, metadata, digest)

    def test_retained_native_boot_save_or_flush_failures_are_refused(self):
        ordinary = checker.verify_server([server_log(), server_log()], MANIFEST, DIGEST)
        self.assertEqual(ordinary["server_zip_sha1"], ZIP_SHA)
        for boot in (0, 1):
            for marker in ("Failed to save", "Failed to flush",
                           "Failed to write chunk", "Failed to write region"):
                with self.subTest(boot=boot, marker=marker):
                    logs = [server_log(), server_log()]
                    logs[boot] += f"12:30:11 ERROR {marker}: synthetic failure\n"
                    with self.assertRaisesRegex(ValueError, "Native boot log reports save or flush failure"):
                        checker.verify_server(logs, MANIFEST, DIGEST)

    def test_no_missing_rows_or_failed_actual_smoke_results(self):
        good = synthetic_report(self.scenario)
        for change in (
            lambda r: r["steps"].pop(),
            lambda r: r.update(status="BLOCKED"),
            lambda r: r["artifacts"].remove("client/client-bundle.json"),
            lambda r: r["artifacts"].append("server/console-2.log"),
            lambda r: r.update(directory="/owned/different"),
            lambda r: next(s for s in r["steps"] if s["step"] == "client disconnect")["result"].update(connected=True),
            lambda r: next(s for s in r["steps"] if s["step"] == "client reconnect")["result"].update(client_tick=99),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client assert_model"))["result"].update(missing=True),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client screenshot"))["artifacts"].clear(),
            lambda r: next(s for s in r["steps"] if s["step"].endswith("equipment.chest.id"))["result"].update(output=[]),
        ):
            bad = copy.deepcopy(good)
            change(bad)
            with self.assertRaises(ValueError):
                checker.verify_report(bad, self.scenario, RUN)

    def test_bounded_owned_regular_file_refuses_links(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "client").mkdir()
            path = root / "client" / "receipt.json"
            path.write_bytes(b"{}")
            self.assertEqual(checker.read_owned(root, "client/receipt.json", 2), b"{}")
            with self.assertRaises(ValueError):
                checker.read_owned(root, "client/receipt.json", 1)
            with self.assertRaises(ValueError):
                checker.read_owned(root, "../receipt.json", 100)
            alias = root / "client" / "alias.json"
            try:
                alias.symlink_to(path)
            except (OSError, NotImplementedError):
                return  # Windows may not grant symlink creation in ordinary tests.
            with self.assertRaises(ValueError):
                checker.read_owned(root, "client/alias.json", 100)


    def test_owned_regular_file_refuses_stable_hardlink(self):
        if not hasattr(os, "link"):
            self.skipTest("Hardlinks are unavailable on this platform")
        with tempfile.TemporaryDirectory() as tmp:
            parent = Path(tmp).resolve()
            root = parent / "run"
            (root / "client").mkdir(parents=True)
            sibling = parent / "synthetic-other-receipt.json"
            sibling.write_bytes(b"{}")
            alias = root / "client" / "receipt.json"
            try:
                os.link(sibling, alias)
            except NotImplementedError:
                self.skipTest("Hardlinks are unsupported")
            except OSError as error:
                unsupported = {getattr(errno, name, -1) for name in ("ENOSYS", "ENOTSUP", "EOPNOTSUPP")}
                if error.errno in unsupported or getattr(error, "winerror", None) in (1, 50):
                    self.skipTest("Hardlinks are unsupported on this filesystem")
                raise
            self.assertGreater(alias.lstat().st_nlink, 1)
            with self.assertRaisesRegex(ValueError, "Hardlinked retained artifact"):
                checker.read_owned(root, "client/receipt.json", 100)
            self.assertEqual(sibling.read_bytes(), b"{}")
            # A regular independent producer file remains admissible.
            alias.unlink()
            alias.write_bytes(b"{}")
            self.assertEqual(checker.read_owned(root, "client/receipt.json", 2), b"{}")


if __name__ == "__main__":
    unittest.main()
