import copy
import hashlib
import json
import stat
import tempfile
import unittest
from unittest.mock import patch
from pathlib import Path
from zipfile import ZipFile, ZipInfo

from port_advancement_archive_check import compare, equivalent, table


def example():
    return {
        "display": {"icon": {"item": "example:specimen"}, "hidden": False},
        "criteria": {"craft": {"trigger": "minecraft:recipe_crafted", "conditions": {"recipe_id": "example:sample_recipe"}}},
        "requirements": [["craft"]],
        "rewards": {"experience": 50},
    }


class ReleaseAdvancementComparison(unittest.TestCase):
    def test_modern_icon_and_equal_recipe_alias_are_the_only_normalized_changes(self):
        a = example()
        b = copy.deepcopy(a)
        b["display"]["icon"] = {"id": "saintsdragons:cindervane_binder"}
        b["criteria"]["craft"]["conditions"]["recipe"] = "example:binder"
        self.assertTrue(equivalent(a, b))
        self.assertTrue(equivalent(b, b))
        self.assertEqual(compare({"first": a}, {"first": b})["trigger_counts"], {"minecraft:recipe_crafted": 1})
        for path, change in [
            (("display", "hidden"), 0),
            (("display", "icon", "id"), "example:wrong"),
            (("criteria", "craft", "conditions", "recipe"), "example:wrong"),
            (("criteria", "craft", "trigger"), "minecraft:impossible"),
            (("requirements",), [["other"]]),
            (("rewards", "experience"), 0),
        ]:
            with self.subTest(path=path):
                mutated = copy.deepcopy(b)
                parent = mutated
                for key in path[:-1]:
                    parent = parent[key]
                parent[path[-1]] = change
                self.assertEqual(compare({"first": a}, {"first": mutated})["different"], ["first"])

    def test_preserve_exact_fractional_conditions_from_the_archive(self):
        with tempfile.TemporaryDirectory() as folder:
            values = []
            for i, number in enumerate(("1.00000000000000001", "1.00000000000000002", "1.000000000000000010")):
                path = Path(folder).resolve() / f"{i}.zip"
                with ZipFile(path, "w") as z:
                    z.writestr("data/example/advancement/a.json",
                               '{"criteria":{"k":{"trigger":"example:event","conditions":{"n":' + number + '}}}}')
                values.append(table(path, hashlib.sha256(path.read_bytes()).hexdigest(), "example"))
            self.assertEqual(compare(values[0], values[1])["different"], ["a"])
            self.assertEqual(compare(values[0], values[2])["matched"], 1)

    def test_missing_and_extras_stay_visible(self):
        good = example()
        report = compare({"old": good}, {"replacement": good})
        self.assertEqual((report["missing"], report["extra"], report["matched"]), (["old"], ["replacement"], 0))

    def test_archive_is_pinned_and_ambiguous_resources_are_rejected(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work).resolve() / "ref.jar"

            def archive(members):
                with ZipFile(path, "w") as out:
                    for name, data in members.items():
                        out.writestr("data/example/" + name + ".json", data)
                return hashlib.sha256(path.read_bytes()).hexdigest()

            data = json.dumps(example())
            digest = archive({"advancements/recipes/item": data})
            self.assertEqual(list(table(path, digest, "example")), ["recipes/item"])
            with self.assertRaisesRegex(ValueError, "SHA-256 differs"):
                table(path, "0" * 64, "example")
            with patch("port_advancement_archive_check.MAX_TOTAL_BYTES", 2 * len(data.encode()) - 1):
                both = archive({"advancements/a": data, "advancements/b": data})
                with self.assertRaisesRegex(ValueError, "archive limit"):
                    table(path, both, "example")
            for entries, message in [
                ({"advancement/one": data, "advancements/one": data}, "ambiguous"),
                ({"advancements/../one": data}, "invalid advancement"),
                ({"advancements/s": '{"criteria":{},"criteria":{}}'}, "duplicate JSON field"),
                ({"advancements/s": '{"criteria":{"x":{}}}'}, "invalid advancement criterion"),
                ({"advancements/s": "[]"}, "missing advancement criteria"),
                ({"advancements/s": '{"criteria":{"k":{"trigger":"test:r"}},"invalid":NaN}'}, "invalid JSON number"),
                ({"advancements/s": '{"criteria":{"k":{"trigger":"test:r"}},"invalid":1e9999}'}, "invalid JSON number"),
            ]:
                with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                    table(path, archive(entries), "example")


    def test_pin_precedes_selected_parse_and_complete_source_stamp_is_checked(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work).resolve() / "release.jar"
            with ZipFile(path, "w") as archive:
                archive.writestr("data/example/advancement/malformed.json", "not json")
            with self.assertRaisesRegex(ValueError, "SHA-256 differs"):
                table(path, "0" * 64, "example")
            with ZipFile(path, "w") as archive:
                archive.writestr("data/example/advancement/a.json", json.dumps(example()))
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            with patch("port_advancement_archive_check._release_stamp",
                       side_effect=[(1,), (1,), (2,)]):
                with self.assertRaisesRegex(ValueError, "changed during analysis"):
                    table(path, digest, "example")

    def test_selected_limits_and_nonregular_members_refuse_before_json(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work).resolve() / "release.jar"
            good = json.dumps(example())
            name = "data/example/advancement/a.json"
            with ZipFile(path, "w") as archive:
                archive.writestr(name, good)
                archive.writestr("assets/example/unselected.txt", "synthetic")
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            opened = []
            original_open = ZipFile.open

            def record(archive, member, *args, **kwargs):
                opened.append(member.filename if isinstance(member, ZipInfo) else member)
                return original_open(archive, member, *args, **kwargs)

            with patch.object(ZipFile, "open", record):
                self.assertEqual(list(table(path, digest, "example")), ["a"])
            self.assertEqual(opened, [name])
            for key, limit in (("MAX_ENTRIES", 1), ("MAX_TOTAL", len(good.encode())),
                               ("MAX_JSON_BYTES", len(good.encode()) - 1)):
                with self.subTest(limit=key), patch("port_advancement_archive_check." + key, limit):
                    with self.assertRaisesRegex(ValueError, "archive limit"):
                        table(path, digest, "example")
            info = ZipInfo(name)
            info.create_system = 3
            info.external_attr = (stat.S_IFLNK | 0o777) << 16
            with ZipFile(path, "w") as archive:
                archive.writestr(info, good)
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            with self.assertRaisesRegex(ValueError, "nonregular advancement"):
                table(path, digest, "example")
