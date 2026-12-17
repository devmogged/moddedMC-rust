"""Source codec evidence is not a license to rewrite a provider alias."""

import unittest
from types import SimpleNamespace

import port_loot_providers as providers
from port_loot_injections import LIST, location
from port_loot_providers import BUS, NEO, REGISTER

CODEC = "demo:add_table"
INJECT = "example:add_chest_loot"
OTHER = "example:slice"
SUBTABLE = "example:chests/additions"
TARGET = "minecraft:chests/simple_dungeon"
ENTRY = "demo/ExampleMod"
REGISTER_FIELD = ("demo/ModLootCodecs", "MODIFIERS", REGISTER)
SIGNATURE = f"({BUS})V"


def release(field):
    return SimpleNamespace(issues={}, data={
        LIST: ({"replace": False, "entries": [INJECT, OTHER]}, None),
        location(INJECT, "loot_modifiers"): ({
            "type": CODEC, field: SUBTABLE,
            "conditions": [{"condition": "neoforge:loot_table_id", "loot_table_id": TARGET}],
        }, None),
        location(OTHER, "loot_modifiers"): ({"type": "demo:slice", "slice": "example:pie"}, None),
    })


def entrypoint(branch):
    return {
        (ENTRY, "<type>", "java/lang/Object"): [("MOD", "demo")],
        (ENTRY, "<init>", SIGNATURE): [
            ("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
            ("GETSTATIC", "demo/ClientSettings", "ENABLED", "Z"), ("IFEQ", str(branch)),
            ("INVOKESTATIC", "demo/ClientSettings", "initialize", "()V"),
            ("GETSTATIC", *REGISTER_FIELD), ("LOAD", "1"), ("INVOKEVIRTUAL", NEO, "register", SIGNATURE),
            ("RETURN",),
        ],
    }


class LootProviderTest(unittest.TestCase):
    def test_exact_key_has_review_credit_but_no_automatic_promotion(self):
        good, others = providers.survey(release("table"), CODEC, "table", record_other=True)
        self.assertEqual(good, {INJECT: dict(status="required_field_matches_review_only",
                                           table=SUBTABLE, target=TARGET)})
        self.assertEqual(others, {OTHER: "demo:slice"})
        wrong, _ = providers.survey(release("lootTable"), CODEC, "table")
        self.assertEqual(wrong, {INJECT: dict(status="required_field_missing", fields=["lootTable"])})
        untrusted = release("table")
        untrusted.data[location(INJECT, "loot_modifiers")][0]["lootTable"] = "example:wrong"
        both, _ = providers.survey(untrusted, CODEC, "table")
        self.assertEqual(both, {INJECT: dict(status="unsupported_definition")})
        untrusted.issues[location(INJECT, "loot_modifiers")] = "duplicate field"
        with self.assertRaisesRegex(ValueError, "malformed"):
            providers.survey(untrusted, CODEC, "table")

    def test_mod_bus_attachment_cannot_be_client_conditional(self):
        self.assertEqual(providers.lifecycle(entrypoint(5), ENTRY, "demo", REGISTER_FIELD),
                         ["<init>", SIGNATURE])
        with self.assertRaisesRegex(ValueError, "every normal path"):
            providers.lifecycle(entrypoint(8), ENTRY, "demo", REGISTER_FIELD)
        with self.assertRaisesRegex(ValueError, "partial mod-bus attachment"):
            providers.lifecycle(entrypoint(6), ENTRY, "demo", REGISTER_FIELD)

    def test_declared_provider_range_does_not_accept_another_release(self):
        consumer = {"id": "example"}
        provider = {"id": "demo", "version": "1.3.4"}
        requirement = {"modId": "demo", "type": "required", "side": "BOTH", "versionRange": "[1.3.1,)"}
        metadata = {"dependencies": {"example": [requirement]}}
        self.assertEqual(providers.dependency(consumer, provider, metadata), "[1.3.1,)")
        with self.assertRaisesRegex(ValueError, "outside the declared range"):
            providers.dependency(consumer, {**provider, "version": "1.3.0"}, metadata)
        requirement["side"] = "CLIENT"
        with self.assertRaisesRegex(ValueError, "on both sides"):
            providers.dependency(consumer, provider, metadata)


if __name__ == "__main__":
    unittest.main()
