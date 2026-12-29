"""Numeric version shadows must not authorize base-only native spawn rules."""

import unittest
from types import SimpleNamespace

import port_entities as entities
import port_placements as placements
import port_spawns
from port_classfile import IndexedReleaseHashes


def fixture():
    loader = entities.NEO
    holder = entities.HOLDERS[loader]
    owner = "demo/Release"
    registry = "Lnet/minecraft/resources/ResourceKey;"
    place = placements.ENTITY + "SpawnPlacementType"
    event = placements.NEO
    operation = event + "$Operation"
    signature = next(value for value in placements.SIGNATURES if "MobSpawnType;" in value)
    register = (f"(L{placements.TYPE};L{place};L{placements.HEIGHT};"
                f"L{placements.PREDICATE};L{operation};)V")
    registry_field = (owner, "TYPES", f"L{loader};")
    init = [("STATIC",),
            ("GETSTATIC", "net/minecraft/core/registries/Registries", "ENTITY_TYPE", registry),
            ("STRING", "demo"),
            ("INVOKESTATIC", loader, "create", f"({registry}{entities.STRING})L{loader};"),
            ("PUTSTATIC", *registry_field)]
    methods = {(owner, "<clinit>", "()V"): init, (owner, "<register>", "TYPES"): []}
    subjects = {}
    hashes = {("class", owner + ".class"): "registry"}
    for name, suffix in (("first", "A"), ("second", "B")):
        field = (owner, name.upper(), f"L{holder};")
        init.extend([("GETSTATIC", *registry_field), ("STRING", name),
                     ("LAMBDA", "get", f"()L{entities.JAVA_SUPPLIER};", "STATIC",
                      owner, "make" + suffix, f"()L{placements.TYPE};"),
                     ("INVOKEVIRTUAL", loader, "register",
                      f"({entities.STRING}L{entities.JAVA_SUPPLIER};)L{holder};"),
                     ("PUTSTATIC", *field)])
        methods[owner, "<holder>", field[1]] = []
        event_owner = "demo/Event" + suffix
        predicate = ("demo/Predicate" + suffix, "allow", signature)
        methods[event_owner, "register", f"(L{event};)V"] = [
            ("STATIC",), ("LOAD", "0"), ("GETSTATIC", *field),
            ("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"), ("CHECKCAST", placements.TYPE),
            ("GETSTATIC", place + "s", "ON_GROUND", f"L{place};"),
            ("GETSTATIC", placements.HEIGHT, "MOTION_BLOCKING_NO_LEAVES", f"L{placements.HEIGHT};"),
            ("LAMBDA", "test", f"()L{placements.PREDICATE};", "STATIC", *predicate),
            ("GETSTATIC", operation, "REPLACE", f"L{operation};"),
            ("INVOKEVIRTUAL", event, "register", register), ("RETURN",),
        ]
        methods[predicate] = [("STATIC",), *(("LOAD", str(i)) for i in range(5)),
                              ("INVOKESTATIC", placements.MONSTER, "checkMonsterSpawnRules", signature),
                              ("IRETURN",)]
        subjects["demo:" + name] = dict(options=[], category=entities.CATEGORY + ".MONSTER")
        hashes["class", event_owner + ".class"] = "event" + suffix
        hashes["class", predicate[0] + ".class"] = "predicate" + suffix
    init.append(("RETURN",))
    return methods, subjects, hashes


class PlacementShadowTests(unittest.TestCase):
    def test_registration_and_predicate_version_shadow_admission(self):
        methods, subjects, hashes = fixture()
        self.assertEqual({kind for kind, _, _ in entities.declarations(methods)}, set(subjects))
        def analyze(shadow=None):
            members = IndexedReleaseHashes(hashes)
            if shadow:
                members["class", shadow] = "override"
            return placements.analyze(SimpleNamespace(hashes=members), methods, subjects)

        normal = analyze()
        self.assertFalse(normal["unresolved"])
        self.assertEqual(set(normal["suggestions"]), set(subjects))
        rules = {mob: {"from_release": True} for mob in subjects}
        self.assertEqual(port_spawns.resolve(rules, normal), normal["suggestions"])
        for shadow in ("META-INF/versions/21/other/EventA.class",
                       "META-INF/versions/non_numeric/demo/PredicateA.class"):
            with self.subTest(shadow=shadow):
                self.assertEqual(analyze(shadow), normal)

        event = analyze("META-INF/versions/21/demo/EventA.class")
        self.assertIn("version-specific spawn event", event["unresolved"][0]["reason"])
        self.assertEqual(event["suggestions"], {})
        old_row = normal["placements"]["demo:first"][0]
        raw = {key: value for key, value in old_row.items() if key != "rule"}
        self.assertEqual(event["placements"]["demo:first"][0],
                         dict(raw, review="version-specific spawn event"))
        self.assertEqual(event["placements"]["demo:second"], normal["placements"]["demo:second"])
        with self.assertRaisesRegex(ValueError, "unresolved event"):
            port_spawns.resolve(rules, event)

        predicate = analyze("META-INF/versions/21/demo/PredicateA.class")
        self.assertFalse(predicate["unresolved"])
        self.assertEqual(predicate["suggestions"], {"demo:second": normal["suggestions"]["demo:second"]})
        self.assertEqual(predicate["placements"]["demo:first"][0],
                         dict(raw, review="version-specific spawn predicate"))
        self.assertEqual(predicate["placements"]["demo:second"], normal["placements"]["demo:second"])
        with self.assertRaisesRegex(ValueError, "version-specific spawn predicate"):
            port_spawns.resolve({"demo:first": {"from_release": True}}, predicate)
        self.assertEqual(port_spawns.resolve({"demo:second": {"from_release": True}}, predicate),
                         predicate["suggestions"])
