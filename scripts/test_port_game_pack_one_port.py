"""Synthetic one-port receipt controls, never a game or network test."""
import copy
import hashlib
import json
import os
import subprocess
import unittest

import check_game_pack_one_port as checker

# The ordinary Scripts sparse checkout omits tests/client. Bind the exact
# synthetic source to the tracked blob ID without fetching omitted content.
SCENE = '''# Subject: exact game-pack-capable host and Companion, Java edition 26.4.1.
# Pack the counter mod, then stage its two project-authored proof entries:
#   python scripts/stage-game-pack-witness.py target/mods/counter.mmc RUN/mods/counter.mmc
# Supply that staged counter as the only mod to the client harness. An ordinary counter
# uses a vanilla stand-in and does not make the host generate a resource pack.
# The explicit one-tunnel-pack directive checks the fixed loopback URL is unavailable.
# The client observes that exact offer after each reload; ordinary harness runs stay isolated.
# Use variant A and en_us in a fresh isolated client. Keep its cache across reconnect.
# Resolve the fixture-only translation on the real client on both joins.
# The server's per-connection counters, not this client fixture, prove zero new objects.
seed 4123
one-tunnel-pack
area -4 148 -4 4 154 4
properties gamemode=survival
gamerules deterministic
start
# A real accepted pack and its translated witness below provide the content check.
client join {"timeout_ms":150000}
client wait_resource_pack {"required":true,"fixture_dead_http_offer":true,"timeout_ms":150000}
client wait_chunks
cmd tellraw TestClient {"text":"Cold witness: ","extra":[{"translate":"jukebox_song.demo.one_port_witness"}]}
client wait_ticks {"ticks":10}
client assert_chat {"text":"Cold witness: One Port A"}
client assert_no_render_errors
live 90000
client disconnect
# Pumpkin #1940 may retain the player. The 15 s keepalive checks require
# more than 30 s of inactivity, so allow the third check at 45 s. At 15
# client ticks/s this wait takes 67 s, within the 90 s live window.
client wait_ticks {"ticks":1000,"timeout_ms":75000}
expect TestClient left the game
freeze
client reconnect {"timeout_ms":150000}
client wait_resource_pack {"required":true,"fixture_dead_http_offer":true,"timeout_ms":150000}
client wait_chunks
cmd tellraw TestClient {"text":"Warm witness: ","extra":[{"translate":"jukebox_song.demo.one_port_witness"}]}
client wait_ticks {"ticks":10}
client assert_chat {"text":"Warm witness: One Port A"}
client assert_no_render_errors
stop
'''
RUN = "run-synthetic-one-port"
ZIP = "a" * 40
VERSION = "b" * 64
PREFIX = "[12:30:11] [Render thread/INFO] (moddedmc-companion) "
GAME = 0x20001


def payload(size):
    # Independent arithmetic for the synthetic test vectors.
    return size + 12 * max(1, (size + 65535) // 65536)


def fixture():
    return [{"path": "pack.mcmeta", "sha256": "1" * 64, "size": 0},
            {"path": "assets/demo/lang/en_us.json", "sha256": "2" * 64, "size": 39},
            {"path": "assets/demo/models/a.json", "sha256": "3" * 64, "size": 65537},
            {"path": "assets/demo/models/b.json", "sha256": "3" * 64, "size": 65537}]


def metadata(assets, size=123456):
    manifest = json.dumps({"pack_version": VERSION, "assets": assets},
                          separators=(",", ":")).encode()
    archive = {"sha1": list(bytes.fromhex(ZIP)), "sha256": list(bytes.fromhex(VERSION)), "size": size}
    return manifest, hashlib.sha256(manifest).hexdigest(), archive, ZIP, size


def epoch(digest, flags=GAME, text="assets over the game connection"):
    return (PREFIX + f"moddedMC companion protocol 1, active capabilities {flags}\n"
            + PREFIX + f"Loaded verified moddedMC {text} {digest}\n")


def log(requests=4, size=123456, cold_id=17, warm_id=18):
    return ("12:30:00  INFO moddedmc: loaded counter 0.0.1 from mods/counter.mmc\n"
            "12:30:00  INFO moddedmc: loaded 1 mods in 1ms\n"
            f"12:30:00  INFO moddedmc: serving resource pack on port 29000 (SHA-1 {ZIP})\n"
            "12:30:01  INFO Started server; took 1s\n"
            f"12:30:02 DEBUG Configuration game pack loaded connection={cold_id} requests={requests} payload_bytes={size}\n"
            "12:30:03  INFO TestClient joined the game\n"
            "12:31:00  INFO TestClient left the game\n"
            f"12:31:01 DEBUG Configuration game pack loaded connection={warm_id} requests=0 payload_bytes=0\n"
            "12:31:02  INFO TestClient joined the game\n")


def report(scenario=SCENE):
    rows, ticks = [], iter([101, 150, 1250])
    for line, step in checker.steps_from(scenario):
        result = None
        if step == "client disconnect" or step.startswith(("client join ", "client reconnect ")):
            connected = step != "client disconnect"
            result = {"connected": connected, "username": "TestClient", "native_window_unfocused": True,
                      "dimension": "minecraft:overworld" if connected else None, "client_tick": next(ticks)}
        elif step.startswith("client wait_resource_pack"):
            result = {"loaded": True, "reload_completed": True, "fixture_dead_http_offer": True,
                      "pack_ids": [checker.DEAD_PACK_ID]}
        elif step.startswith("client wait_ticks "):
            result = {"elapsed_ticks": json.loads(step.removeprefix("client wait_ticks "))["ticks"]}
        elif step.startswith("client assert_chat "):
            result = {"message": json.loads(step.removeprefix("client assert_chat "))["text"]}
        elif step == "client wait_chunks":
            result = {"ready": True}
        elif step == "client assert_no_render_errors":
            result = {"errors": []}
        elif step == "expect TestClient left the game":
            result = {"line": "12:31:00  INFO TestClient left the game"}
        rows.append({"line": line, "step": step, "status": "PASS", "detail": None,
                     "result": result, "artifacts": []})
    return {"scenario": "tests/client/game-pack-one-port.txt", "directory": "/owned/" + RUN,
            "status": "PASS", "error": None, "artifacts": sorted(checker.ARTIFACTS), "steps": rows}


class OnePortReceiptTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if checker.SCENE.is_file():
            if checker.SCENE.read_text(encoding="utf-8") != SCENE:
                raise AssertionError("Synthetic stock text differs from actual one-port scene")
        else:
            scene = SCENE.encode("utf-8")
            blob = hashlib.sha1(b"blob " + str(len(scene)).encode("ascii") + b"\0" + scene).hexdigest()
            tracked = subprocess.run(["git", "rev-parse", "HEAD:tests/client/game-pack-one-port.txt"],
                                     cwd=checker.SCENE.parents[2], check=True, text=True, capture_output=True,
                                     env=dict(os.environ, GIT_NO_LAZY_FETCH="1"), timeout=5).stdout.strip()
            if tracked != blob:
                raise AssertionError("Synthetic stock text differs from tracked one-port scene")

    def test_matching_edited_one_port_scene_receipt_is_refused(self):
        self.assertEqual(checker.verify_report(report(), SCENE, RUN), [101, 150, 1250])
        for removed in ("client assert_no_render_errors\n", "client wait_chunks\n"):
            edited = SCENE.replace(removed, "", 1)
            self.assertNotEqual(edited, SCENE)
            with self.subTest(removed=removed), self.assertRaisesRegex(
                ValueError, "Changed/missing exact receipt scene provenance"
            ):
                checker.verify_report(report(edited), edited, RUN)

    def test_exact_full_fresh_object_counters_and_cached_reconnect(self):
        args = metadata(fixture())
        manifest, digest = args[:2]
        # Manifest + 3 unique objects. The repeated digest does not pay twice;
        # the 65537-byte asset uses two frames; even the empty object has one.
        actual = payload(len(manifest)) + 12 + (39 + 12) + (65537 + 24)
        zip_sha, cold, warm = checker.verify_log(log(4, actual))
        self.assertEqual(warm[1:], (0, 0))
        self.assertEqual(checker.verify_report(report(), SCENE, RUN), [101, 150, 1250])
        self.assertEqual(checker.verify_game_epochs(epoch(digest) * 2)[0], digest)
        self.assertEqual(zip_sha, ZIP)
        proof = checker.verify_manifest(*args, GAME, cold)
        self.assertEqual(proof["cold_mode"], "objects")
        self.assertEqual(proof["unique_asset_digests"], 3)
        self.assertEqual(proof["expected_cold_payload_bytes"], actual)
        self.assertEqual(proof["expected_cold_requests"], 4)
        # Slice capability by itself cannot select the large cold optimization.
        self.assertEqual(checker.verify_manifest(*args, GAME | 0x100000, cold)["cold_mode"], "objects")

    def test_exact_hashed_archive_slice_totals_not_whole_zip_fallback(self):
        assets = fixture() + [
            {"path": f"assets/demo/models/extra{i}.json",
             "sha256": hashlib.sha256(f"synthetic-{i}".encode()).hexdigest(), "size": 10000}
            for i in range(1024)
        ]
        size = 4 * 1024 * 1024 + 1
        args = metadata(assets, size)
        actual = payload(len(args[0])) + size + 12 * 65
        proof = checker.verify_manifest(*args, GAME | 0x100000, (7, 3, actual))
        self.assertEqual(proof["cold_mode"], "hashed-archive-slices")
        self.assertEqual(proof["expected_cold_payload_bytes"], actual)
        with self.assertRaises(ValueError):
            checker.verify_manifest(*args, GAME, (7, 3, actual))

    def test_changed_bad_epochs_and_fallback_refuse(self):
        digest = metadata(fixture())[1]
        good = epoch(digest)
        for bad in (
            good, good * 3, good + epoch("f" * 64),
            good + good.splitlines()[0] + "\n",
            epoch(digest, 1, "asset pack") * 2,
            good + epoch(digest, GAME | 0x100000),
            good * 2 + PREFIX + "Loaded verified moddedMC fallback ZIP " + ZIP,
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                checker.verify_game_epochs(bad)

    def test_report_must_bind_real_refused_offers_and_both_content_witnesses(self):
        for mutation in (
            lambda r: r["steps"].pop(),
            lambda r: r.update(status="BLOCKED"),
            lambda r: r["artifacts"].append("server/console-1.log"),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client wait_resource_pack"))["result"]
            .update(fixture_dead_http_offer=False),
            lambda r: next(s for s in reversed(r["steps"]) if s["step"].startswith("client wait_resource_pack"))["result"]
            .update(pack_ids=["00000000-0000-0000-0000-000000000000"]),
            lambda r: next(s for s in reversed(r["steps"]) if s["step"].startswith("client assert_chat"))["result"]
            .update(message="Cold witness: One Port A"),
            lambda r: next(s for s in r["steps"] if s["step"] == "client assert_no_render_errors")["result"]
            .update(errors=["reload failed"]),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client reconnect"))["result"]
            .update(client_tick=99),
            lambda r: next(s for s in r["steps"] if s["step"] == "expect TestClient left the game")["result"]
            .update(line=""),
        ):
            bad = copy.deepcopy(report())
            mutation(bad)
            with self.assertRaises(ValueError):
                checker.verify_report(bad, SCENE, RUN)

    def test_counters_must_be_native_distinct_ordered_and_exactly_zero_warm(self):
        good = log()
        for bad in (
            good.replace("connection=18", "connection=17"),
            good.replace("connection=18 requests=0", "connection=18 requests=1"),
            good.replace("connection=18 requests=0 payload_bytes=0", "connection=18 requests=0 payload_bytes=12"),
            good.replace("DEBUG Configuration", "INFO Configuration", 1),
            good.replace("12:30:02 DEBUG", "[bot] 12:30:02 DEBUG"),
            good.replace("12:31:00  INFO TestClient left the game\n", ""),
            good.replace("moddedmc: loaded 1 mods", "moddedmc: loaded 2 mods"),
            good.replace("counter 0.0.1", "another 0.0.1"),
            good + "12:31:03  INFO Other joined the game\n",
            good + "12:31:03 DEBUG Configuration game pack loaded connection=19 requests=0 payload_bytes=0\n",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                checker.verify_log(bad)

    def test_native_stop_failure_refuses_otherwise_complete_receipt(self):
        good = log()
        checker.verify_log(good)
        for marker in (
            "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
        ):
            with self.subTest(marker=marker), self.assertRaisesRegex(
                ValueError, "Native boot log reports save or flush failure"
            ):
                checker.verify_log(good + f"12:31:04 ERROR {marker}: synthetic stop failure\n")

    def test_manifest_hash_exact_size_identity_bound_and_full_totals(self):
        args = metadata(fixture())
        total = payload(len(args[0])) + 12 + (39 + 12) + (65537 + 24)
        for changed, cold in (
            (args, (17, 3, total)), (args, (17, 4, total - 1)),
            ((args[0] + b" ", *args[1:]), (17, 4, total)),
            ((*args[:2], dict(args[2], sha1=[0] * 20), *args[3:]), (17, 4, total)),
            ((*args[:2], dict(args[2], sha256=[0] * 32), *args[3:]), (17, 4, total)),
            ((*args[:4], args[4] + 1), (17, 4, total)),
        ):
            with self.assertRaises(ValueError):
                checker.verify_manifest(*changed, GAME, cold)
        for assets in (
            fixture() + [fixture()[0]],
            fixture() + [dict(fixture()[2], path="assets/demo/models/other.json", size=1)],
            [entry for entry in fixture() if entry["path"] != "assets/demo/lang/en_us.json"],
            [*fixture(), {"path": "assets/../outside", "size": 0, "sha256": "4" * 64}],
        ):
            with self.assertRaises(ValueError):
                checker.verify_manifest(*metadata(assets), GAME, (17, 4, total))


if __name__ == "__main__":
    unittest.main()
