"""The hint is evidence for review, not a native tag, whether a carrier matches or not."""

import struct
import unittest
import zipfile

import port_creature_type as subject
import test_port_entities as fixtures
from port_entity_age_geometry import method_access
from port_test_fixture import JavaFixture

FIELD = ("GETSTATIC", subject.KIND, "ARTHROPOD", f"L{subject.KIND};")
BODY = [("INSTANCE",), FIELD, ("ARETURN",)]


class CreatureTypeOperands(unittest.TestCase):
    def test_only_a_canonical_direct_getter_counts(self):
        for field in subject.FIELDS:
            self.assertEqual(subject.literal_kind([BODY[0], (*FIELD[:2], field, FIELD[3]), BODY[2]]),
                             field.lower())
        for code in ([("STATIC",), FIELD, BODY[2]], [*BODY, ("NOP",)], [BODY[0], BODY[2]],
                     [BODY[0], ("GETSTATIC", "demo/MobType", *FIELD[2:]), BODY[2]],
                     [BODY[0], ("GETSTATIC", subject.KIND, "ARTHROPOD", "Ljava/lang/Object;"), BODY[2]],
                     [BODY[0], ("GETSTATIC", subject.KIND, "OTHER", FIELD[3]), BODY[2]],
                     [BODY[0], ("GETSTATIC", "demo/Holder", "KIND", FIELD[3]), BODY[2]],
                     [BODY[0], ("LOAD", "0"), ("IFNE", "3"), *BODY[1:]]):
            self.assertIsNone(subject.literal_kind(code), code)

    def test_access_is_checked_for_this_exact_method_not_the_geometry_method(self):
        def header(flag, name=subject.METHOD):
            constants = b"".join(b"\x01" + struct.pack(">H", len(x)) + x
                                 for x in (name.encode(), subject.DESC.encode()))
            return (b"\xca\xfe\xba\xbe" + struct.pack(">HHH", 0, 65, 3) + constants + bytes(10)
                    + struct.pack(">HHHHH", 1, flag, 1, 2, 0) + bytes(2))
        self.assertEqual(method_access(header(1), subject.METHOD, subject.DESC), "public")
        for flag in (0, 2, 9, 0x1041, 0x0401):
            self.assertIsNone(method_access(header(flag), subject.METHOD, subject.DESC))
        self.assertIsNone(method_access(header(1, "other"), subject.METHOD, subject.DESC))


class CreatureTypeRelease(JavaFixture):
    def make_jar(self, expression="MobType.ARTHROPOD", *, shadow=None, bundled=None, wrong_owner=False):
        sources = dict(fixtures.SOURCES)
        sources[subject.KIND] = "public class MobType { public static final MobType ARTHROPOD = new MobType(); }"
        name = fixtures.ENTITY + "Mob"
        sources[name] = sources[name].replace("public class Mob {",
                                             "public class Mob { public MobType getMobType() {return null;}")
        source = sources["demo/Release"]
        sources["demo/Release"] = source.replace("class Finch extends Mob {", "class Finch extends Mob {"
                                                " public MobType getMobType() {return " + expression + ";}")
        self.compile_fixture(sources)
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                member = self.root / "net/minecraft/world/entity/Mob.class" if wrong_owner and path.name == "Finch.class" else path
                archive.write(member, "demo/" + path.name)
            if shadow:
                archive.write(self.root / (shadow + ".class"), "META-INF/versions/25/" + shadow + ".class")
            if bundled:
                archive.write(self.root / (bundled + ".class"), bundled + ".class")
        return jar

    def test_registered_ids_share_the_byte_verified_release_class(self):
        result = subject.scan(self.make_jar())
        records = result["declared_creature_types"]
        self.assertIn("demo:songbird", records)
        self.assertIn("demo:rare", records)
        self.assertNotIn("demo:fragile", records)  # no canonical attribute/factory qualification
        self.assertNotIn("demo:decoy", records)    # wrong registry, although class names could match
        for kind in ("demo:songbird", "demo:rare"):
            row = records[kind]
            self.assertEqual(row["source_kind"], "arthropod")
            self.assertEqual(row["method"], ("demo/Finch", subject.METHOD, subject.DESC))
            self.assertEqual(set(row["class_sources"]), {"demo/Finch", "demo/Release"})
            self.assertEqual(row["status"], "source_only")
            self.assertEqual(row["native_behavior"], "not_generated")

    def test_an_expected_filename_does_not_bind_unrelated_class_bytes(self):
        # This is a valid compiled class, at the correct release path, with the wrong internal name.
        # A reader can reject the archive outright or report the species as unknown, never verified.
        jar = self.make_jar(wrong_owner=True)
        try:
            records = subject.scan(jar)["declared_creature_types"]
        except ValueError as error:
            self.assertRegex(str(error), "class name|owner|class selection")
        else:
            self.assertNotIn("demo:songbird", records)
            self.assertNotIn("demo:rare", records)

    def test_conditional_or_replaced_definitions_are_not_behavior(self):
        for kwargs in (dict(expression="Release.enabled ? MobType.ARTHROPOD : null"),
                       dict(shadow="demo/Finch"), dict(shadow="demo/Release"),
                       dict(bundled=subject.KIND), dict(bundled=fixtures.NEO + "registries/DeferredHolder")):
            with self.subTest(kwargs=kwargs):
                self.assertFalse(subject.scan(self.make_jar(**kwargs))["declared_creature_types"])


if __name__ == "__main__":
    unittest.main()
