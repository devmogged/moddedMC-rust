"""Synthetic table and selected-archive boundaries; no original release required."""
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import port_villager_diet as diet

SUPPLIER = "Ljava/util/function/Supplier;"


def field(key):
    return ("GETSTATIC", "demo/Items", key.upper(), SUPPLIER)


def item(key):
    return [field(key), ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;"),
            ("CHECKCAST", diet.ITEM)]


def table(pickups, food):
    ops = [("STATIC",), ("INT", str(len(pickups))), ("ARRAY", diet.ITEM)]
    for i, key in enumerate(pickups):
        ops.extend([("DUP",), ("INT", str(i)), *item(key), ("AASTORE",)])
    ops.extend([("INVOKESTATIC", "com/google/common/collect/Sets", "newHashSet", "([Ljava/lang/Object;)Ljava/util/HashSet;"),
                ("STORE", "0"), ("LOAD", "0"), ("GETSTATIC", diet.VILLAGER, "WANTED_ITEMS", "Ljava/util/Set;"),
                ("INVOKEINTERFACE", "java/util/Set", "addAll", "(Ljava/util/Collection;)Z"), ("POP",), ("LOAD", "0"),
                ("INVOKESTATIC", "com/google/common/collect/ImmutableSet", "copyOf",
                 "(Ljava/util/Collection;)Lcom/google/common/collect/ImmutableSet;"),
                ("PUTSTATIC", diet.VILLAGER, "WANTED_ITEMS", "Ljava/util/Set;"),
                ("NEW", "java/util/HashMap"), ("DUP",), ("INVOKESPECIAL", "java/util/HashMap", "<init>", "()V"),
                ("STORE", "1")])
    for key, nutrition in food:
        ops.extend([("LOAD", "1"), *item(key), ("INT", str(nutrition)),
                    ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
                    ("INVOKEVIRTUAL", "java/util/HashMap", "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"),
                    ("POP",)])
    ops.extend([("LOAD", "1"), ("GETSTATIC", diet.VILLAGER, "FOOD_POINTS", "Ljava/util/Map;"),
                ("INVOKEVIRTUAL", "java/util/HashMap", "putAll", "(Ljava/util/Map;)V"),
                ("LOAD", "1"), ("INVOKESTATIC", "com/google/common/collect/ImmutableMap", "copyOf",
                                "(Ljava/util/Map;)Lcom/google/common/collect/ImmutableMap;"),
                ("PUTSTATIC", diet.VILLAGER, "FOOD_POINTS", "Ljava/util/Map;"), ("RETURN",)])
    return ops


class VillagerTableTests(unittest.TestCase):
    def test_multiple_literal_sizes_and_pickup_only(self):
        fields = {field(key): "demo:" + key for key in ("seed", "grain", "berry")}
        ops = table(["seed", "grain", "berry"], [("grain", 2), ("berry", 5)])
        self.assertEqual(diet.additions(ops, fields),
                         {"demo:seed": None, "demo:grain": {"nutrition": 2}, "demo:berry": {"nutrition": 5}})
        self.assertEqual(diet.additions(table(["seed"], []), fields), {"demo:seed": None})

    def test_incomplete_dynamic_duplicate_or_unresolved_tables_fail_closed(self):
        fields = {field(key): "demo:" + key for key in ("seed", "grain", "other")}
        good = table(["seed", "grain"], [("grain", 2)])
        cases = [
            (good[:-1], "setup changed"),
            (good + [("POP",)], "trailing"),
            (table(["seed", "seed"], []), "duplicate"),
            (table(["seed", "grain"], [("other", 1)]), "ambiguous"),
            (table(["seed", "grain"], [("grain", 2), ("grain", 1)]), "ambiguous"),
            (table(["seed", "grain"], [("grain", 0)]), "unsupported literal"),
            (table(["seed", "grain"], [("grain", 65)]), "unsupported literal"),
            ([good[0], ("INT", "257"), *good[2:]], "unsupported literal"),
            (table(["unresolved"], []), "unresolved"),
        ]
        for ops, reason in cases:
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                diet.additions(ops, fields)


class SelectedArchiveTests(unittest.TestCase):
    def make_jar(self, path, extras=()):
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr("demo/Setup.class", b"selected source class")
            archive.writestr("demo/Items.class", b"selected item class")
            archive.writestr("demo/Unrelated.class", b"unrelated source class")
            archive.writestr("assets/demo/synthetic.txt", b"unrelated fixture bytes")
            for name, value in extras:
                archive.writestr(name, value)
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def test_only_selected_class_payloads_are_opened(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "demo.jar"
            digest = self.make_jar(path)
            seen = []
            read = zipfile.ZipFile.read

            def record(archive, member, *args, **kwargs):
                seen.append(member.filename if isinstance(member, zipfile.ZipInfo) else member)
                return read(archive, member, *args, **kwargs)

            with patch.object(zipfile.ZipFile, "read", record):
                release, reg = diet.selected_classes(path, digest, ("demo/Setup", "demo/Items"))
            self.assertEqual(release.sha256, digest)
            self.assertEqual(seen, ["demo/Items.class", "demo/Setup.class"])
            self.assertIn(b"selected source class", reg.classes)
            self.assertNotIn(b"unrelated", reg.classes)

    def test_wrong_pin_or_versioned_selected_class_refuses_before_reads(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "demo.jar"
            digest = self.make_jar(path, [("META-INF/versions/25/demo/Setup.class", b"shadow")])
            with patch.object(zipfile, "ZipFile", side_effect=AssertionError("opened unpinned archive")):
                with self.assertRaisesRegex(ValueError, "pinned"):
                    diet.selected_classes(path, "0" * 64, ("demo/Setup",))
            with patch.object(zipfile.ZipFile, "read", side_effect=AssertionError("opened ambiguous class")):
                with self.assertRaisesRegex(ValueError, "versioned class"):
                    diet.selected_classes(path, digest, ("demo/Setup",))

    def test_same_open_release_changes_are_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "demo.jar"
            digest = self.make_jar(path)
            read = zipfile.ZipFile.read

            def mutate(archive, member, *args, **kwargs):
                raw = read(archive, member, *args, **kwargs)
                with path.open("ab") as changed:
                    changed.write(b"changed")
                return raw

            with patch.object(zipfile.ZipFile, "read", mutate), self.assertRaisesRegex(ValueError, "changed"):
                diet.selected_classes(path, digest, ("demo/Setup",))


if __name__ == "__main__":
    unittest.main()
