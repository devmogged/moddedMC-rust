"""Pure synthetic whole-ZIP receipt controls; no game, network or archive I/O."""

import copy
import json
import unittest

import check_game_pack_whole_zip_one_port as checker

# Held exact scene. The checker itself pins the Git blob (no CI lazy fetch
# of omitted sparse-checkout files or access to a historical executable).
SCENE = '''# Build the dedicated native witness with pack-mod.ps1 -Release -ManifestPath
# tests/fixtures/host-whole-zip/Cargo.toml and stage it using scripts/stage-whole-zip-witness.py.
# The generated 33 additional synthetic locale assets are 8 MiB each. The host must report
# catalog limits exceeded; the real offered ZIP stays inside the archive-only bounds.
# Use only the staged fixture, a fresh isolated English client, and a matching host/Companion.
# The explicit one-tunnel-pack directive ensures the offered HTTP endpoint does not respond.
# Keep the cache between joins; verify server per-session counters independently (exact slice count, then zero).
seed 4123
one-tunnel-pack
area -4 148 -4 4 154 4
properties gamemode=survival
gamerules deterministic
start
client join {"timeout_ms":150000}
client wait_resource_pack {"required":true,"fixture_dead_http_offer":true,"timeout_ms":150000}
client wait_chunks
cmd tellraw TestClient {"text":"Cold witness: ","extra":[{"translate":"advancements.whole_zip_probe.witness.title"}]}
client wait_ticks {"ticks":10}
client assert_chat {"text":"Cold witness: Whole ZIP OK"}
client assert_no_render_errors
live 90000
client disconnect
client wait_ticks {"ticks":1000,"timeout_ms":75000}
expect TestClient left the game
freeze
client reconnect {"timeout_ms":150000}
client wait_resource_pack {"required":true,"fixture_dead_http_offer":true,"timeout_ms":150000}
client wait_chunks
cmd tellraw TestClient {"text":"Warm witness: ","extra":[{"translate":"advancements.whole_zip_probe.witness.title"}]}
client wait_ticks {"ticks":10}
client assert_chat {"text":"Warm witness: Whole ZIP OK"}
client assert_no_render_errors
stop

'''
RUN = "run-synthetic-whole-zip"
ZIP = "a" * 40
DIGEST = "b" * 64
PREFIX = "[12:30:11] [Render thread/INFO] (moddedmc-companion) "
FLAGS = 0x220008
SLICE = 4 * 1024 * 1024
SIZE = SLICE + 65537
# Independent vectors: full 4 MiB slice uses 64 headers; partial 65537
# byte slice uses 2. These are engine frame payload bytes, not raw ZIP bytes.
PAYLOAD = SIZE + 12 * 66


def epoch(digest=DIGEST, flags=FLAGS):
    return (PREFIX + f"moddedMC companion protocol 1, active capabilities {flags}\n"
            + PREFIX + f"Loaded verified whole moddedMC resource ZIP over the game connection {digest}\n")


def log(size=SIZE, requests=2, payload=PAYLOAD):
    return ("12:30:00  INFO moddedmc: loaded host-whole-zip-fixture 0.0.1 from mods/fixture.mmc\n"
            "12:30:00  INFO moddedmc: loaded 1 mods in 1ms\n"
            "12:30:00  WARN moddedmc: asset catalog exceeds companion limits\n"
            f"12:30:00  INFO moddedmc: whole ZIP game transport available bytes={size}\n"
            f"12:30:00  INFO moddedmc: serving resource pack on port 29000 (SHA-1 {ZIP})\n"
            "12:30:01  INFO Started server; took 1s\n"
            f"12:30:02 DEBUG Configuration game pack loaded connection=17 requests={requests} payload_bytes={payload}\n"
            "12:30:03  INFO TestClient joined the game\n"
            "12:31:00  INFO TestClient left the game\n"
            "12:31:01 DEBUG Configuration game pack loaded connection=18 requests=0 payload_bytes=0\n"
            "12:31:02  INFO TestClient joined the game\n")


def archive(size=SIZE):
    return {"sha1": list(bytes.fromhex(ZIP)), "sha256": list(bytes.fromhex(DIGEST)), "size": size}


def report():
    rows, ticks = [], iter([101, 150, 1250])
    for line, step in checker.steps_from(SCENE):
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
    return {"scenario": "tests/client/game-pack-whole-zip-one-port.txt", "directory": "/owned/" + RUN,
            "status": "PASS", "error": None, "artifacts": sorted(checker.ARTIFACTS), "steps": rows}



class WholeZipOnePortReceiptTests(unittest.TestCase):
    def test_synthetic_full_two_epoch_receipt(self):
        self.assertEqual(checker.verify_report(report(), SCENE, RUN), [101, 150, 1250])
        digest, epochs = checker.verify_epochs(epoch() * 2)
        self.assertEqual(digest, DIGEST)
        self.assertEqual([e["transport"] for e in epochs], ["whole-zip-game"] * 2)
        zip_sha, offered, cold, warm = checker.verify_log(log())
        self.assertEqual(warm[1:], (0, 0))
        proof = checker.verify_archive(archive(), zip_sha, digest, offered, SIZE, cold)
        self.assertEqual(proof["server_zip_bytes"], SIZE)
        self.assertEqual(proof["expected_cold_requests"], 2)
        self.assertEqual(proof["expected_cold_payload_bytes"], PAYLOAD)

    def test_frame_slice_limits_and_raw_bytes_not_equivalent(self):
        for size, requests, frames in ((1, 1, 1), (65536, 1, 1), (65537, 1, 2),
                                       (SLICE, 1, 64), (SLICE + 1, 2, 65),
                                       (128 * 1024 * 1024, 32, 2048)):
            with self.subTest(size=size):
                proof = checker.verify_archive(archive(size), ZIP, DIGEST, size, size,
                                               (17, requests, size + 12 * frames))
                self.assertEqual(proof["expected_cold_payload_bytes"], size + 12 * frames)
                with self.assertRaises(ValueError):
                    checker.verify_archive(archive(size), ZIP, DIGEST, size, size, (17, requests, size))

    def test_scene_and_report_refuse_incomplete_matched_witness(self):
        checker.require_scene(SCENE)
        for scene in (SCENE.replace("one-tunnel-pack", "", 1), SCENE.replace("Whole ZIP OK", "wrong", 1), None):
            with self.assertRaises(ValueError):
                checker.verify_report(report(), scene, RUN)
        for change in (
            lambda r: r.update(scenario="tests/client/game-pack-one-port.txt"),
            lambda r: r.update(directory="/another"),
            lambda r: r.update(status="BLOCKED"),
            lambda r: r.update(error="late failure"),
            lambda r: r["artifacts"].remove("client/client-bundle.json"),
            lambda r: r["artifacts"].append("server/console-1.log"),
            lambda r: r["artifacts"].append("server/console.log"),
            lambda r: r["steps"].pop(),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client wait_resource_pack"))
            .update(result=None),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client wait_resource_pack"))["result"]
            .update(fixture_dead_http_offer=False),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client wait_resource_pack"))["result"]
            .update(loaded=1),
            lambda r: next(s for s in reversed(r["steps"]) if s["step"].startswith("client wait_resource_pack"))["result"]
            .update(reload_completed=False),
            lambda r: next(s for s in reversed(r["steps"]) if s["step"].startswith("client wait_resource_pack"))["result"]
            .update(pack_ids=["00000000-0000-0000-0000-000000000000"]),
            lambda r: next(s for s in reversed(r["steps"]) if s["step"].startswith("client assert_chat"))["result"]
            .update(message="Cold witness: Whole ZIP OK"),
            lambda r: next(s for s in r["steps"] if s["step"] == "client assert_no_render_errors")["result"]
            .update(errors=["reload failed"]),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client reconnect"))["result"]
            .update(client_tick=99),
            lambda r: next(s for s in r["steps"] if s["step"].startswith("client reconnect"))["result"]
            .update(username="AnotherClient"),
            lambda r: next(s for s in r["steps"] if s["step"] == "expect TestClient left the game")["result"]
            .update(line=""),
        ):
            bad = copy.deepcopy(report())
            change(bad)
            with self.assertRaises(ValueError):
                checker.verify_report(bad, SCENE, RUN)

    def test_exact_archive_only_epochs_reject_different_flags_digest_and_fallback(self):
        good = epoch()
        for bad in (
            good, good * 3, good + epoch("f" * 64),
            good + good.splitlines()[0] + "\n",
            good + epoch(flags=FLAGS | 2),
            epoch(flags=FLAGS & ~8) * 2,
            epoch(flags=FLAGS & ~0x20000) * 2,
            epoch(flags=FLAGS & ~0x200000) * 2,
            epoch(flags=FLAGS | 1) * 2,
            epoch(flags=FLAGS | 0x100000) * 2,
            epoch(flags=2**31) * 2,
            good + epoch("null"),
            good + epoch().replace(PREFIX, "[bot] "),
            good * 2 + PREFIX + "Loaded verified moddedMC fallback ZIP " + ZIP,
            good * 2 + PREFIX + "Loaded verified moddedMC asset pack " + DIGEST,
            good * 2 + PREFIX + "Loaded verified moddedMC assets over the game connection " + DIGEST,
            good * 2 + PREFIX + "Incremental resource pack download timed out, downloading ZIP",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                checker.verify_epochs(bad)

    def test_native_offer_boot_and_distinct_empty_warm_refuse_ambiguity(self):
        good = log()
        for bad in (
            good.replace("connection=18", "connection=17"),
            good.replace("connection=18 requests=0", "connection=18 requests=1"),
            good.replace("connection=18 requests=0 payload_bytes=0", "connection=18 requests=0 payload_bytes=12"),
            good.replace("DEBUG Configuration", "INFO Configuration", 1),
            good.replace("12:30:02 DEBUG", "[bot] 12:30:02 DEBUG"),
            good.replace("12:31:00  INFO TestClient left the game\n", ""),
            good.replace("moddedmc: loaded 1 mods", "moddedmc: loaded 2 mods"),
            good.replace("host-whole-zip-fixture", "other-fixture"),
            good.replace("asset catalog exceeds companion limits", "catalog complete"),
            good.replace("whole ZIP game transport available", "whole ZIP game transport not offered"),
            good.replace(f"bytes={SIZE}\n", "bytes=0\n"),
            good + "12:31:03  INFO Other joined the game\n",
            good + "12:31:03 DEBUG Configuration game pack loaded connection=19 requests=0 payload_bytes=0\n",
            good + "12:31:03  INFO Started server; took 1s\n",
            good + "12:31:03 INFO moddedmc: using local demo.jar resource assets\n",
            good + "12:31:03 WARN moddedmc: cannot read local asset JAR demo.jar\n",
            good + "12:31:03 WARN moddedmc: asset catalog exceeds companion limits\n",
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

    def test_archive_metadata_identity_types_size_and_counters_are_exact(self):
        expected = (17, 2, PAYLOAD)
        for meta, sha, digest, offered, size, cold in (
            (None, ZIP, DIGEST, SIZE, SIZE, expected),
            (dict(archive(), sha1=None), ZIP, DIGEST, SIZE, SIZE, expected),
            (dict(archive(), sha256=[False] * 32), ZIP, DIGEST, SIZE, SIZE, expected),
            (archive(), "f" * 40, DIGEST, SIZE, SIZE, expected),
            (archive(), ZIP, "f" * 64, SIZE, SIZE, expected),
            (archive(), ZIP, DIGEST, SIZE + 1, SIZE, expected),
            (archive(), ZIP, DIGEST, SIZE, SIZE + 1, expected),
            (dict(archive(), size=True), ZIP, DIGEST, 1, 1, (17, 1, 13)),
            (archive(1), ZIP, DIGEST, True, 1, (17, 1, 13)),
            (archive(1), ZIP, DIGEST, 1, True, (17, 1, 13)),
            (archive(0), ZIP, DIGEST, 0, 0, (17, 0, 0)),
            (archive(128 * 1024 * 1024 + 1), ZIP, DIGEST, 128 * 1024 * 1024 + 1,
             128 * 1024 * 1024 + 1, (17, 33, 0)),
            (archive(), ZIP, DIGEST, SIZE, SIZE, (17, 1, PAYLOAD)),
            (archive(), ZIP, DIGEST, SIZE, SIZE, (17, 2, PAYLOAD - 1)),
        ):
            with self.assertRaises(ValueError):
                checker.verify_archive(meta, sha, digest, offered, size, cold)


if __name__ == "__main__":
    unittest.main()
