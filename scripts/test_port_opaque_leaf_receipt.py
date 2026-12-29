"""Synthetic native two-boot pack receipt controls; no server or client launch."""
import contextlib
import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import check_opaque_leaf_catalog as checker


SHA1 = "a" * 40
OFFER = f"11:22:35  INFO moddedmc: serving resource pack on port 25769 (SHA-1 {SHA1})"
READY = "11:22:36 INFO Started server; took 0.3 seconds"
STOP = "[scenario] normal-stop exit-code=0"


class OpaqueLeafBootReceipt(unittest.TestCase):
    def test_exactly_two_normal_boots_each_offer_the_generated_pack(self):
        lines = [OFFER, READY, STOP, OFFER, READY, STOP]
        # Runner entries may have bare or prefixed INFO text, CRLF, and a BOM.
        self.assertEqual(checker.verify_boot_offers("\ufeff" + "\r\n".join(lines), SHA1), 2)
        bare = [line.removeprefix("11:22:35  INFO ").removeprefix("11:22:36 INFO ") for line in lines]
        self.assertEqual(checker.verify_boot_offers("\n".join(bare), SHA1), 2)
        self.assertEqual(checker.verify_boot_offers("\n".join([
            "[bot] chat: " + OFFER, *lines, "unrelated server output",
        ]), SHA1), 2)

    def test_incomplete_duplicate_or_misattributed_epochs_are_refused(self):
        cases = {
            "only one boot": [OFFER, READY, STOP],
            "one offer for two boots": [OFFER, READY, STOP, READY, STOP],
            "two offers in first boot": [OFFER, OFFER, READY, STOP, READY, STOP],
            "offer after readiness": [READY, OFFER, STOP, OFFER, READY, STOP],
            "wrong hash in second boot": [
                OFFER, READY, STOP, OFFER.replace(SHA1, "b" * 40), READY, STOP,
            ],
            "duplicate readiness": [OFFER, READY, READY, STOP, OFFER, READY, STOP],
            "failed first stop": [OFFER, READY, STOP.replace("=0", "=1"), OFFER, READY, STOP],
            "missing second stop": [OFFER, READY, STOP, OFFER, READY],
            "extra stop": [OFFER, READY, STOP, OFFER, READY, STOP, STOP],
            "third offer after final stop": [OFFER, READY, STOP, OFFER, READY, STOP, OFFER],
            "malformed native offer": [
                OFFER, READY, STOP, OFFER.replace(SHA1, "not-a-hash"), READY, STOP,
            ],
            "quoted offer only": ["[bot] chat: " + OFFER, READY, STOP, OFFER, READY, STOP],
            "third full boot": [OFFER, READY, STOP] * 3,
        }
        for label, lines in cases.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                checker.verify_boot_offers("\n".join(lines), SHA1)

    def test_actual_proof_checks_both_boots_of_the_same_synthetic_zip(self):
        with tempfile.TemporaryDirectory() as temp:
            run = Path(temp)
            cache = run / "cache" / "moddedmc"
            cache.mkdir(parents=True)
            mapping = run / "world" / "moddedmc"
            mapping.mkdir(parents=True)
            (mapping / "carriers.json").write_text(
                json.dumps({checker.STONE + "|0|0": 42, checker.DIRT + "|0|0": 43}),
                encoding="utf-8",
            )
            variants = {
                "distance=1,persistent=false,waterlogged=false": {"model": checker.STONE},
                "distance=2,persistent=false,waterlogged=false": {"model": checker.DIRT},
                "distance=7,persistent=false,waterlogged=false": {"model": "minecraft:block/oak_leaves"},
                "distance=1,persistent=false,waterlogged=true": {"model": "minecraft:block/oak_leaves"},
            }
            buffer = io.BytesIO()
            with zipfile.ZipFile(buffer, "w") as archive:
                archive.writestr(checker.CATALOG, "[42]")
                archive.writestr(
                    "assets/minecraft/blockstates/oak_leaves.json",
                    json.dumps({"variants": variants}),
                )
            raw = buffer.getvalue()
            digest = hashlib.sha1(raw).hexdigest()
            (cache / f"resource-pack-{digest}.zip").write_bytes(raw)
            offer = OFFER.replace(SHA1, digest)
            log = run / "scenario.log"
            log.write_text("\n".join([offer, READY, STOP] * 2), encoding="utf-8")
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                checker.proof(run)
            receipt = json.loads(output.getvalue())
            self.assertEqual(receipt["server_advertisements"], 2)
            self.assertEqual(receipt["pack_sha1"], digest)

            # Pack bytes and allocator mapping remain identical. A missing
            # cold offer cannot be substituted by the intact first boot.
            log.write_text("\n".join([offer, READY, STOP, READY, STOP]), encoding="utf-8")
            with self.assertRaises(ValueError):
                checker.proof(run)


if __name__ == "__main__":
    unittest.main()
