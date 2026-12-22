"""The opt-in custom target report must not select from an ambiguous policy."""
import json
from pathlib import Path
import tempfile
import unittest

from port_custom_target_review import load_policy, review_target_selectors

PIN = "a" * 64
ID = "demo:fish"
OWNER = "demo/Fish"
CONSTRUCTOR = "demo/Nearest"
HEADER = json.dumps(PIN)
ENTITY = json.dumps({"owner": OWNER, "constructor": CONSTRUCTOR})


class ExactCustomTargetPolicy(unittest.TestCase):
    def parse(self, text):
        with tempfile.TemporaryDirectory() as folder:
            policy = Path(folder, "target-policy.json")
            policy.write_text(text, encoding="utf-8")
            return load_policy(policy)

    def test_duplicate_release_pin_or_species_table_is_not_a_policy(self):
        species = '{"' + ID + '":' + ENTITY + "}"
        for text in (
            '{"sha256":' + HEADER + ',"sha256":"' + "b" * 64 + '","species":' + species + "}",
            '{"sha256":' + HEADER + ',"species":' + species + ',"species":' + species + "}",
        ):
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, "duplicate key"):
                self.parse(text)

    def test_duplicate_species_or_constructor_is_not_a_reviewed_identity(self):
        for species in (
            '{"' + ID + '":' + ENTITY + ',"' + ID + '":' + ENTITY.replace(OWNER, "demo/Other") + "}",
            '{"' + ID + '":{"owner":"' + OWNER + '","constructor":"demo/Other","constructor":"'
            + CONSTRUCTOR + '"}}',
        ):
            with self.subTest(species=species), self.assertRaisesRegex(ValueError, "duplicate key"):
                self.parse('{"sha256":' + HEADER + ',"species":' + species + "}")

    def test_exact_policy_and_supported_selector_report_are_unchanged(self):
        digest, reviewed = self.parse(json.dumps({
            "sha256": PIN, "species": {ID: {"owner": OWNER, "constructor": CONSTRUCTOR}},
        }))
        self.assertEqual((PIN, {ID: (OWNER, CONSTRUCTOR)}), (digest, reviewed))
        report = {"entities": {"supported": {ID: {"class": OWNER}}}, "classes": {OWNER: [
            {"priority": 2, "selector": "targets", "constructor": CONSTRUCTOR,
             "review": "custom or unsupported goal"},
            {"priority": 2, "selector": "targets", "constructor": "demo/Other", "sdk": {}},
        ]}}
        self.assertEqual({ID: {"owner": OWNER, "sites": [{"constructor": CONSTRUCTOR, "priority": 2}],
                              "tied_priorities": [2], "unresolved_rows": 0,
                              "evidence": "custom selector declarations only"}},
                         review_target_selectors(report, reviewed))

    def test_checked_in_species_and_release_remain_exact(self):
        root = Path(__file__).resolve().parents[1]
        digest, species = load_policy(root / "tests/fixtures/port-import/alexs-mobs-custom-target-review.json")
        self.assertEqual("16bc5bcc19db9029c24f951346ec71098e6f5b0afef96e61894a2e9407aad37c", digest)
        self.assertEqual({"alexsmobs:hammerhead_shark", "alexsmobs:skelewag"}, set(species))


if __name__ == "__main__":
    unittest.main()
